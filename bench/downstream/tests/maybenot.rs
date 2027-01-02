//! maybenot 2.2.2 stores a machine as "02", then base64 of a level 9 zlib stream.
//! Its `noop_machine` test compares that string with miniz_oxide's. DEFLATE allows
//! many encodings of the same bytes, so other engines may fail that test. Machines
//! must still load whichever engine wrote them.
//!
//! `Machine::name` is the start of the SHA-256 of that string, so a machine's name also
//! depends on the engine. Verify the optional historical writer against v2 names.

use base64::{Engine, prelude::BASE64_STANDARD};
use enum_map::enum_map;
use maybenot::{Machine, state::State};
use std::io::Read;

const MINIZ: &str = "02eNpjYEAHjOgCAAA0AAI=";
const FERROFLATE: &str = "02eNpjwACM6AIAADQAAg==";

fn payload(machine: &str) -> Vec<u8> {
    let zlib = BASE64_STANDARD.decode(&machine[2..]).unwrap();
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(&zlib[..])
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[test]
fn machines_load_whichever_engine_wrote_them() {
    let state = State::new(enum_map! { _ => vec![] });
    let machine = Machine::new(0, 0.0, 0, 0.0, vec![state]).unwrap();
    let ours = machine.serialize();
    println!("maybenot serialize={ours} name={}", machine.name());
    #[cfg(feature = "ferroflate-miniz-zlib9")]
    {
        assert_eq!(ours, MINIZ);
        assert_eq!(machine.name(), "3e99bf655613b2dba361dee14e3e0ddf");
    }

    let expected = payload(MINIZ);
    assert_eq!(expected.len(), 35);
    for text in [MINIZ, FERROFLATE, &ours] {
        assert_eq!(payload(text), expected, "{text}");
        let loaded: Machine = text.parse().unwrap();
        assert_eq!(format!("{loaded:?}"), format!("{machine:?}"), "{text}");
        // Saving again gives this engine's own string, whatever was loaded.
        assert_eq!(loaded.name(), machine.name(), "{text}");
    }
}

#[cfg(feature = "ferroflate-miniz-zlib9")]
#[test]
fn historical_names_survive_reserialization() {
    use maybenot::{event::Event, state::Trans};

    // Generated with upstream flate2 1.1.2 + miniz_oxide 0.8.9. Include a
    // varint boundary and a machine larger than the writer's output buffer.
    for (n, expected) in [
        (1, "df2892c45314e82b1ceaa454503809a0"),
        (251, "8c6791f91765042e57deefdc4247abd7"),
        (4096, "5469f3a7c5a65062ebceb091ad00483c"),
    ] {
        let states = (0..n)
            .map(|i| {
                State::new(enum_map! {
                    Event::PaddingSent => vec![Trans((i + 1) % n, 1.0)],
                    Event::CounterZero => vec![Trans((i * 137 + 17) % n, 1.0)],
                    _ => vec![],
                })
            })
            .collect();
        let machine = Machine::new(1000, 0.75, 5, 0.25, states).unwrap();
        assert_eq!(machine.name(), expected, "{n} states");
        let text = machine.serialize();
        let loaded: Machine = text.parse().unwrap();
        assert_eq!(loaded.serialize(), text);
    }
}

#[cfg(feature = "ferroflate-miniz-zlib9")]
#[test]
fn historical_writer_drains_and_resets() {
    use flate2::{Compress, Compression, FlushCompress::Finish, Status};

    let input = payload(MINIZ);
    let expected = BASE64_STANDARD.decode(&MINIZ[2..]).unwrap();
    let mut writer = Compress::new(Compression::best(), true);
    for room in [1, 7, 64] {
        assert_eq!(
            writer.compress(&input, &mut [], Finish).unwrap(),
            Status::BufError
        );
        assert_eq!((writer.total_in(), writer.total_out()), (0, 0));
        let mut output = Vec::new();
        loop {
            let mut buf = [0; 64];
            let start = writer.total_in() as usize;
            let status = writer
                .compress(&input[start..], &mut buf[..room], Finish)
                .unwrap();
            let end = writer.total_out() as usize;
            assert!(end <= expected.len());
            let written = end - output.len();
            output.extend_from_slice(&buf[..written]);
            if status == Status::StreamEnd {
                break;
            }
            assert!(writer.total_in() as usize > start || written > 0);
        }
        assert_eq!(writer.total_in() as usize, input.len());
        assert_eq!(output, expected);
        writer.reset();
    }
}
