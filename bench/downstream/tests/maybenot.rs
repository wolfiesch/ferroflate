//! maybenot 2.2.2 stores a machine as "02", then base64 of a level 9 zlib stream.
//! Its `noop_machine` test compares that string with miniz_oxide's. DEFLATE allows
//! many encodings of the same bytes, so other engines may fail that test. Machines
//! must still load whichever engine wrote them.
//!
//! `Machine::name` is the start of the SHA-256 of that string, so a machine's name also
//! depends on the engine. Loading a machine that miniz_oxide wrote does not keep its name.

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
