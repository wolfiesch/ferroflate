use ferroflate::Deflater;

#[test]
fn level_6_finds_a_longer_match_after_an_interrupted_period() {
    // A single damaged byte cuts the next match one byte short of a full period.
    // An older copy can still supply the entire match.
    const PERIOD: usize = 15;
    let mut state = 0x7239_108e_u32 ^ PERIOD as u32;
    let mut draw = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let unit: [u8; PERIOD] = std::array::from_fn(|_| draw() as u8);
    let data: Vec<u8> = (0..400_000)
        .map(|i| {
            if draw() % 700 == 0 {
                draw() as u8
            } else {
                unit[i % PERIOD]
            }
        })
        .collect();

    let mut blood = Vec::new();
    Deflater::matching_blood().deflate(&data, 6, &mut blood);
    let normal = ferroflate::deflate(&data, 6);
    for (mode, stream) in [("Blood", &blood), ("default", &normal)] {
        let decoded = miniz_oxide::inflate::decompress_to_vec(stream).unwrap();
        assert!(decoded == data, "{mode} level 6 decoded to different bytes");
    }

    // On this binary input both modes used the same search before the extra probe.
    assert_eq!(blood.len(), 3_394);
    assert!(
        normal.len() < blood.len(),
        "default level 6 wrote {} bytes",
        normal.len()
    );
}
