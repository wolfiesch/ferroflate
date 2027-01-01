//! Compact `u16` hash chains for levels 4 to 10.

use crate::common::{extend_match, hash_factor, load_u64, Leading, LINK_PART};

/// Positions linked between checks for a run of one byte.
const RUN_CHECK: usize = 64;

/// The layout of one or more chain tables, each its own `u16` slice. Heads hold the low 16 bits of the
/// latest position per hash. `earlier` holds the previous position for each place, with
/// `LINK_PART` spare entries so every aligned part is contiguous.
#[derive(Clone, Copy)]
pub(crate) struct Links {
    pub(crate) head_len: usize,
    pub(crate) earlier_len: usize,
    /// Mask from a position to its place in `earlier`.
    pub(crate) mask: usize,
    /// First position not linked yet.
    pub(crate) next: usize,
}

impl Links {
    /// Lays out a table for `n` input bytes. Returns it with its total length.
    /// `blood` keeps Blood's wider heads, which cost small inputs more to clear than they save.
    /// `narrow` halves the heads of inputs up to 256 KiB, so that two tables stay in cache.
    pub(crate) fn new(n: usize, blood: bool, narrow: bool) -> (Self, usize) {
        // Do not allocate more position slots than the input can address.
        // Keep whole rows for the planner.
        let (head_len, places) = match n {
            0..=2_048 => (4_096, LINK_PART),
            2_049..=4_096 => (if blood { 16_384 } else { 4_096 }, LINK_PART),
            4_097..=16_384 => (if blood { 32_768 } else { 16_384 }, 16_384),
            16_385..=32_768 => (if blood { 65_536 } else { 32_768 }, 32_768),
            32_769..=262_144 => (if narrow && !blood { 32_768 } else { 65_536 }, 65_536),
            _ => (131_072, 65_536),
        };
        let earlier_len = places + LINK_PART;
        let links = Self {
            head_len,
            earlier_len,
            mask: places - 1,
            next: 0,
        };
        (links, head_len + earlier_len)
    }

    pub(crate) fn earlier<'s>(&self, slab: &'s [u16]) -> &'s [u16] {
        &slab[self.head_len..self.head_len + self.earlier_len]
    }

    /// Links positions `from..to` in each table by a hash of their first `keys` bytes, reading the
    /// input once. Eight bytes must follow each position; otherwise nothing changes.
    pub(crate) fn add<const CHAINS: usize>(
        &mut self,
        tables: [&mut [u16]; CHAINS],
        data: &[u8],
        from: usize,
        to: usize,
        keys: [u32; CHAINS],
    ) {
        if to <= from || to + 8 > data.len() {
            return;
        }
        let (mask, factors) = (self.mask, keys.map(hash_factor));
        match self.head_len {
            4_096 => add_rows::<4_096, CHAINS, 0>(tables, mask, data, from, to, factors),
            16_384 => add_rows::<16_384, CHAINS, 0>(tables, mask, data, from, to, factors),
            32_768 => add_rows::<32_768, CHAINS, 0>(tables, mask, data, from, to, factors),
            65_536 => add_rows::<65_536, CHAINS, 0>(tables, mask, data, from, to, factors),
            _ => add_rows::<131_072, CHAINS, 0>(tables, mask, data, from, to, factors),
        }
        self.next = to;
    }

    /// `add` for the key pairs of levels 4 to 6: one multiply serves both tables.
    pub(crate) fn add_lazy(
        &mut self,
        tables: [&mut [u16]; 2],
        data: &[u8],
        from: usize,
        to: usize,
        keys: [u32; 2],
    ) {
        if to <= from || to + 8 > data.len() {
            return;
        }
        let factors = keys.map(hash_factor);
        match (self.head_len, keys) {
            (4_096, [5, 3]) => add_rows::<4_096, 2, 5>(tables, self.mask, data, from, to, factors),
            (4_096, [7, 4]) => add_rows::<4_096, 2, 7>(tables, self.mask, data, from, to, factors),
            (16_384, [5, 3]) => {
                add_rows::<16_384, 2, 5>(tables, self.mask, data, from, to, factors)
            }
            (16_384, [7, 4]) => {
                add_rows::<16_384, 2, 7>(tables, self.mask, data, from, to, factors)
            }
            (32_768, [5, 3]) => {
                add_rows::<32_768, 2, 5>(tables, self.mask, data, from, to, factors)
            }
            (32_768, [7, 4]) => {
                add_rows::<32_768, 2, 7>(tables, self.mask, data, from, to, factors)
            }
            (65_536, [5, 3]) => {
                add_rows::<65_536, 2, 5>(tables, self.mask, data, from, to, factors)
            }
            (65_536, [7, 4]) => {
                add_rows::<65_536, 2, 7>(tables, self.mask, data, from, to, factors)
            }
            _ => return self.add(tables, data, from, to, keys),
        }
        self.next = to;
    }
}

/// `HEADS` is a power of two, so masking an index with `HEADS - 1` removes its bounds check.
fn add_rows<const HEADS: usize, const CHAINS: usize, const KEY: u32>(
    tables: [&mut [u16]; CHAINS],
    mask: usize,
    data: &[u8],
    from: usize,
    to: usize,
    factors: [u64; CHAINS],
) {
    let mut tables = tables.map(|table| table.split_leading_mut::<HEADS>().unwrap());
    let shift = 64 - HEADS.trailing_zeros();
    let mut at = from;
    while at < to {
        let count = (to - at).min(LINK_PART - (at & (LINK_PART - 1)));
        let bytes = &data[at..at + count + 7];
        let mut done = 0;
        while done < count {
            let word = load_u64(bytes, done);
            if word == word.rotate_left(8) {
                // Every position in a run of one byte shares a hash, so each links to the
                // one before it. Linking them one by one would wait on the same head.
                let same = extend_match(bytes, done + 1, done, 7, bytes.len() - done - 1);
                let run = same - 6;
                let position = (at + done) as u16;
                for ((heads, earlier), factor) in tables.iter_mut().zip(factors) {
                    let hash = word.wrapping_mul(factor) >> shift;
                    let head = &mut heads[hash as usize & (HEADS - 1)];
                    let place = (at & mask) + done;
                    let (first, others) = earlier[place..place + run].split_first_mut().unwrap();
                    *first = *head;
                    for (link, back) in others.iter_mut().zip(0u16..) {
                        *link = position.wrapping_add(back);
                    }
                    *head = position.wrapping_add(run as u16 - 1);
                }
                done += run;
            }
            let stop = count.min(done + RUN_CHECK);
            let place = (at & mask) + done;
            let position = (at + done) as u16;
            let mut tables = tables.iter_mut();
            // The spare entries after the last part make every stretch whole.
            let mut chains: [_; CHAINS] = core::array::from_fn(|_| {
                let (heads, earlier) = tables.next().unwrap();
                (heads, earlier[place..].leading_mut::<RUN_CHECK>().unwrap())
            });
            let input = &bytes[done..stop + 7];
            if KEY == 0 {
                for (k, word) in (0..RUN_CHECK).zip(input.windows(8)) {
                    let word = load_u64(word, 0);
                    for ((heads, links), factor) in chains.iter_mut().zip(factors) {
                        let hash = word.wrapping_mul(factor) >> shift;
                        let head = &mut heads[hash as usize & (HEADS - 1)];
                        links[k] = *head;
                        *head = position.wrapping_add(k as u16);
                    }
                }
            } else {
                let [(lh, ll), (sh, sl)] = &mut chains[..] else {
                    unreachable!()
                };
                let mut insert = |word: u64, k: usize| {
                    let product = word.wrapping_mul(hash_factor(8));
                    let short = if KEY == 7 { 4 } else { 3 };
                    let a = product >> (8 * KEY - HEADS.trailing_zeros());
                    let b = product >> (8 * short - HEADS.trailing_zeros());
                    let pos = position.wrapping_add(k as u16);
                    // Head replacements must stay in input order, even within one group.
                    let long = core::mem::replace(&mut lh[a as usize & (HEADS - 1)], pos);
                    let short = core::mem::replace(&mut sh[b as usize & (HEADS - 1)], pos);
                    (long, short)
                };
                for (g, window) in (0..RUN_CHECK / 4).zip(input.windows(11).step_by(4)) {
                    let k = g * 4;
                    // AArch64 gains from storing four links at once. On Zen 5, storing each link
                    // right away is faster than holding all eight until the group ends.
                    if cfg!(target_arch = "aarch64") {
                        let a = insert(load_u64(window, 0), k);
                        let b = insert(load_u64(window, 1), k + 1);
                        let c = insert(load_u64(window, 2), k + 2);
                        let d = insert(load_u64(window, 3), k + 3);
                        let store = |dst: &mut [u16; RUN_CHECK], a: u16, b: u16, c: u16, d: u16| {
                            let packed = u64::from(a.to_le())
                                | (u64::from(b.to_le()) << 16)
                                | (u64::from(c.to_le()) << 32)
                                | (u64::from(d.to_le()) << 48);
                            bytemuck::cast_slice_mut::<u16, u8>(&mut dst[k..k + 4])
                                .copy_from_slice(&packed.to_le_bytes());
                        };
                        store(ll, a.0, b.0, c.0, d.0);
                        store(sl, a.1, b.1, c.1, d.1);
                    } else {
                        (ll[k], sl[k]) = insert(load_u64(window, 0), k);
                        (ll[k + 1], sl[k + 1]) = insert(load_u64(window, 1), k + 1);
                        (ll[k + 2], sl[k + 2]) = insert(load_u64(window, 2), k + 2);
                        (ll[k + 3], sl[k + 3]) = insert(load_u64(window, 3), k + 3);
                    }
                }
                let grouped = (stop - done) & !3;
                for (k, word) in (grouped..RUN_CHECK).zip(input[grouped..].windows(8)) {
                    (ll[k], sl[k]) = insert(load_u64(word, 0), k);
                }
            }
            done = stop;
        }
        at += count;
    }
}

/// Samples every 61st position in `from..to`. When every sampled link is within 128 bytes the
/// input is highly repetitive, and walking 64 links finds much longer matches.
pub(crate) fn links_depth(
    earlier: &[u16],
    mask: usize,
    from: usize,
    to: usize,
    usual: usize,
) -> usize {
    let mut at = to;
    while at > from + 61 {
        at -= 61;
        if (at as u16).wrapping_sub(earlier[at & mask]) > 128 {
            return usual;
        }
    }
    64
}
