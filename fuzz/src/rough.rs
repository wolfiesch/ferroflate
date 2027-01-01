//! A source or sink that moves a few bytes at a time, fails and lies.
use crate::wire::Choices;
use std::{
    fmt,
    io::{self, ErrorKind, Read, Write},
};

#[derive(Clone, Copy, Debug)]
enum Step {
    Move(usize),
    Fail(ErrorKind),
    /// Take no bytes. A source moves some instead, as this would be its end.
    Zero,
    /// Claim more bytes than there is room for, without moving any.
    Lie,
}

/// The error of a [`Step::Fail`], with the number of the call.
#[derive(Debug)]
struct Planned(usize);

impl fmt::Display for Planned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "planned failure of call {}", self.0)
    }
}

impl std::error::Error for Planned {}

pub struct Rough<T> {
    pub inner: T,
    /// Input that was handed back, to read before `inner`.
    pub kept: Vec<u8>,
    pub calls: usize,
    pub flushes: usize,
    /// The last call was a flush.
    pub flushing: bool,
    /// Repeated forever. The last one moves bytes.
    steps: [Step; 6],
    at: usize,
    /// How often to repeat each step that moves nothing, and how often the current one still is.
    burst: usize,
    left: usize,
    last: Step,
    /// The last call that took no bytes or lied.
    zero: usize,
    lie: usize,
}

impl<T> Rough<T> {
    pub fn new(inner: T, c: &mut Choices, total: usize) -> Self {
        let slow = usize::from(total > 1 << 15) * 4_096;
        let mut steps = [(); 6].map(|()| match c.byte() % 16 {
            0 => Step::Move(1),
            1 => Step::Fail(ErrorKind::Interrupted),
            2 => Step::Fail(ErrorKind::WouldBlock),
            3 => Step::Move(7),
            4 => Step::Fail(ErrorKind::ConnectionReset),
            5 => Step::Zero,
            6 => Step::Lie,
            7 => Step::Fail(ErrorKind::UnexpectedEof),
            8 => Step::Move(65_535),
            9 => Step::Move(65_536),
            10 => Step::Fail(ErrorKind::InvalidData),
            11 => Step::Fail(ErrorKind::WriteZero),
            _ => Step::Move(300 + usize::from(c.byte()) * 20),
        });
        steps[5] = match steps[5] {
            Step::Move(n) => Step::Move(n.max(slow)),
            _ => Step::Move(usize::MAX),
        };
        let burst = c.pick(&[1, 2, 1, 50]);
        Self {
            inner,
            kept: Vec::new(),
            calls: 0,
            flushes: 0,
            flushing: false,
            steps,
            at: 0,
            burst,
            left: burst,
            last: steps[5],
            zero: 0,
            lie: 0,
        }
    }

    fn step(&mut self) -> io::Result<Step> {
        let step = self.steps[self.at];
        self.last = step;
        self.calls += 1;
        self.left -= 1;
        if self.left == 0 || matches!(step, Step::Move(_)) {
            self.at = (self.at + 1) % self.steps.len();
            self.left = self.burst;
        }
        match step {
            Step::Fail(kind) => return Err(io::Error::new(kind, Planned(self.calls))),
            Step::Zero => self.zero = self.calls,
            Step::Lie => self.lie = self.calls,
            Step::Move(_) => {}
        }
        Ok(step)
    }

    /// More calls than can go by without moving any bytes, if three of four have no room for any.
    pub fn patience(&self) -> usize {
        8 * self.steps.len() * self.burst
    }

    /// Whether `error` comes from the last call and has not been changed on the way.
    pub fn caused(&self, error: &io::Error) -> bool {
        match error.get_ref().and_then(|error| error.downcast_ref()) {
            Some(&Planned(call)) => {
                call == self.calls && matches!(self.last, Step::Fail(kind) if kind == error.kind())
            }
            None => match error.kind() {
                ErrorKind::Other => self.lie == self.calls && self.calls > 0,
                ErrorKind::WriteZero => self.zero == self.calls && self.calls > 0,
                _ => false,
            },
        }
    }
}

impl Read for Rough<&[u8]> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let most = match self.step()? {
            Step::Move(n) => n,
            Step::Lie => return Ok(output.len() + 1),
            _ => 1,
        };
        let room = output.len().min(most);
        if self.kept.is_empty() {
            return self.inner.read(&mut output[..room]);
        }
        let n = room.min(self.kept.len());
        output[..n].copy_from_slice(&self.kept[..n]);
        self.kept.drain(..n);
        Ok(n)
    }
}

impl Write for Rough<Vec<u8>> {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.flushing = false;
        let most = match self.step()? {
            Step::Move(n) => n,
            Step::Lie => return Ok(input.len() + 1),
            _ => return Ok(0),
        };
        self.inner.write(&input[..input.len().min(most)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushing = true;
        self.step()?;
        self.flushes += 1;
        Ok(())
    }
}
