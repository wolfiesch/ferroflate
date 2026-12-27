#![no_main]
//! Write data through the adapters, to sinks that are slow, fail and lie. zlib must read back what
//! was written after each flush and at the end, and failures must not change the file.
use ferroflate::write::{DeflateEncoder, GzEncoder, ResetError, ZlibEncoder};
use ferroflate_fuzz::{
    rough::Rough,
    wire::{data, decoder, inflate, Choices, End, Format},
};
use flate2::Decompress;
use libfuzzer_sys::fuzz_target;
use std::io::{self, ErrorKind, Write};

type Sink = Rough<Vec<u8>>;

trait Encoder<W>: Write + Sized {
    fn start(sink: W, level: u8) -> Self;
    fn sink(&self) -> &W;
    fn end(&mut self) -> io::Result<()>;
    fn restart(&mut self, next: W) -> Result<W, ResetError<W>>;
    fn into_sink(self) -> io::Result<W>;
}

macro_rules! encoders {
    ($($name:ident)*) => {$(
        impl<W: Write> Encoder<W> for $name<W> {
            fn start(sink: W, level: u8) -> Self {
                Self::new(sink, level)
            }

            fn sink(&self) -> &W {
                self.get_ref()
            }

            fn end(&mut self) -> io::Result<()> {
                self.try_finish()
            }

            fn restart(&mut self, next: W) -> Result<W, ResetError<W>> {
                self.reset(next)
            }

            fn into_sink(self) -> io::Result<W> {
                self.finish()
            }
        }
    )*};
}

encoders!(DeflateEncoder GzEncoder ZlibEncoder);

/// Whether `error` comes from the sink. Such an error must not stop the encoder for good.
fn check<E: Encoder<Sink>>(encoder: &E, error: &io::Error) {
    assert!(encoder.sink().caused(error), "{error:?}");
    // The encoder itself tries again.
    assert!(error.kind() != ErrorKind::Interrupted || encoder.sink().flushing);
}

/// Repeat a call until it succeeds.
fn persist<E: Encoder<Sink>, T>(encoder: &mut E, call: fn(&mut E) -> io::Result<T>) -> T {
    let (mut sent, mut idle) = (encoder.sink().inner.len(), 0);
    loop {
        match call(encoder) {
            Ok(result) => return result,
            Err(error) => check(encoder, &error),
        }
        if encoder.sink().inner.len() > sent {
            (sent, idle) = (encoder.sink().inner.len(), 0);
        }
        idle += 1;
        assert!(idle < encoder.sink().patience(), "no progress");
    }
}

/// Reads what arrives in the sink.
struct Reader {
    zlib: Decompress,
    out: Vec<u8>,
}

impl Reader {
    fn check(&mut self, file: &[u8], data: &[u8]) -> End {
        let read = self.zlib.total_in() as usize;
        let end = inflate(&mut self.zlib, &file[read..], &mut self.out);
        assert!(
            self.out == data,
            "{} of {} bytes",
            self.out.len(),
            data.len()
        );
        assert_eq!(self.zlib.total_in(), file.len() as u64);
        end
    }
}

#[derive(Clone, Copy)]
enum Op {
    /// Offer some bytes, of which the encoder takes some.
    Write(usize, usize),
    Flush,
}

struct Plan {
    format: Format,
    level: u8,
    sizes: [usize; 4],
    flushes: u8,
    /// Give up on calls that fail, and go on with others.
    fickle: bool,
    reset: bool,
}

fn run<E: Encoder<Sink>, P: Encoder<Vec<u8>>>(plan: &Plan, sink: Sink, data: &[u8]) {
    let mut encoder = E::start(sink, plan.level);
    let mut reader = Reader {
        zlib: decoder(plan.format),
        out: Vec::new(),
    };
    let (mut written, mut ops) = (0, Vec::new());
    let (mut sent, mut idle) = (0, 0);
    for turn in 0.. {
        if written == data.len() && turn > 3 {
            break;
        }
        let rest = &data[written..];
        let part = &rest[..rest.len().min(plan.sizes[turn % 4])];
        let calls = encoder.sink().calls;
        match encoder.write(part) {
            Ok(n) if part.is_empty() => assert_eq!((n, encoder.sink().calls), (0, calls)),
            Ok(n) => {
                assert!(0 < n && n <= part.len());
                ops.push(Op::Write(part.len(), n));
                written += n;
                idle = 0;
            }
            Err(error) => check(&encoder, &error),
        }
        if encoder.sink().inner.len() > sent {
            (sent, idle) = (encoder.sink().inner.len(), 0);
        }
        idle += 1;
        assert!(idle < encoder.sink().patience(), "no progress");
        // Not in step with the sizes.
        if plan.flushes >> (turn % 3 * 2 + turn / 4 % 2) & 1 == 0 {
            continue;
        }
        let flushes = encoder.sink().flushes;
        if plan.fickle {
            if let Err(error) = encoder.flush() {
                check(&encoder, &error);
                continue;
            }
        } else {
            persist(&mut encoder, E::flush);
            ops.push(Op::Flush);
        }
        assert_eq!(encoder.sink().flushes, flushes + 1);
        reader.check(&encoder.sink().inner, &data[..written]);
    }

    let file = if plan.reset {
        // Retry finishing through reset itself. The next sink never fails.
        let old = persist(&mut encoder, |encoder| {
            let next = Rough::new(Vec::new(), &mut Choices::new(&[9; 13]), 0);
            encoder.restart(next).map_err(|failure| {
                assert_eq!(failure.sink.calls, 0);
                failure.error
            })
        });
        let tail = &data[data.len().saturating_sub(16_384)..];
        encoder.write_all(tail).unwrap();
        let next = encoder.into_sink().unwrap();
        let mut fresh = P::start(Vec::new(), plan.level);
        fresh.write_all(tail).unwrap();
        assert!(next.inner == fresh.into_sink().unwrap());
        old.inner
    } else {
        persist(&mut encoder, E::end);
        let (len, calls) = (encoder.sink().inner.len(), encoder.sink().calls);
        // The end stays the end.
        encoder.end().unwrap();
        assert_eq!(encoder.write(&[]).unwrap(), 0);
        let error = encoder.write(b"more").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(encoder.sink().calls, calls);
        persist(&mut encoder, E::flush);
        let file = encoder.into_sink().unwrap().inner;
        assert_eq!(file.len(), len);
        file
    };
    assert_eq!(reader.check(&file, data), End::Done);

    if !plan.fickle {
        // The same calls without failures.
        let mut encoder = P::start(Vec::new(), plan.level);
        let mut rest = data;
        for op in ops {
            match op {
                Op::Write(len, n) => {
                    assert_eq!(encoder.write(&rest[..len]).unwrap(), n);
                    rest = &rest[n..];
                }
                Op::Flush => encoder.flush().unwrap(),
            }
        }
        assert!(
            encoder.into_sink().unwrap() == file,
            "failures change the file"
        );
    }
}

fuzz_target!(|input: &[u8]| {
    let mut c = Choices::new(input);
    let (flags, flushes) = (c.byte(), c.byte());
    let level = (c.byte() % 11 + 6) % 11;
    let format = c.pick(&[Format::Gzip, Format::Zlib, Format::Raw]);
    let mut sizes = c.sizes();
    if flags & 2 != 0 {
        // Enough to encode input in place, without buffering it.
        sizes[usize::from(flags >> 2 & 3)] = usize::MAX;
    }
    let script = [(); 13].map(|()| c.byte());
    let data = data(&mut c);
    // Keep the number of turns, and so of flushes, low.
    sizes[3] = sizes[3].max(data.len() / 64 + 1);
    let plan = Plan {
        format,
        // The best levels take long, and other targets have them.
        level: if data.len() > 150_000 {
            level % 4
        } else {
            level
        },
        sizes,
        flushes,
        fickle: flags & 1 != 0,
        reset: flags & 16 != 0,
    };
    let sink = Rough::new(Vec::new(), &mut Choices::new(&script), data.len());
    match format {
        Format::Raw => run::<DeflateEncoder<_>, DeflateEncoder<_>>(&plan, sink, &data),
        Format::Zlib => run::<ZlibEncoder<_>, ZlibEncoder<_>>(&plan, sink, &data),
        Format::Gzip => run::<GzEncoder<_>, GzEncoder<_>>(&plan, sink, &data),
    }
});
