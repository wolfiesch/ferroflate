//! Levels 4 to 6: two hash chains, lazy matches.

use alloc::vec::Vec;

use crate::common::{
    extend_to_limit, load_u64, match8, BitWriter, Leading, ENC_STRETCH, ENC_TAIL, MAX_MATCH,
    SYM_STRIDE, WINDOW,
};
use crate::links::{links_depth, Links};
use crate::tokens::{Counts, TokStream};
use crate::{sized, zeroed, Scratch};

/// Literals are cheap in ASCII text, so three-byte matches rarely pay there.
fn is_binary(data: &[u8]) -> bool {
    // Summing each chunk in a `u8` keeps the vector lanes one byte wide.
    let high = |chunk: &[u8]| usize::from(chunk.iter().map(|b| b >> 7).sum::<u8>());
    data.chunks(128).map(high).sum::<usize>() >= data.len() / 16
}

pub(crate) fn deflate(
    w: &mut BitWriter,
    out: &mut Vec<u8>,
    data: &[u8],
    level: u8,
    scratch: &mut Scratch,
) {
    let (base_depth, apart, marks) = match level {
        4 => (1, 2_048, 36),
        5 => (2, 1_024, 68),
        _ => (3, 1_024, 68),
    };
    let n = data.len();
    let marks = (n / apart + 4).min(marks);
    let size = n.min(2 * WINDOW);
    let (mut links, len) = Links::new(size, scratch.blood, false);
    // Separate buffers, and no spare tokens, keep each one within 32 KiB for inputs up to 4 KiB.
    // macOS can take far longer to allocate anything larger. Longer inputs share one buffer:
    // glibc returns two halves to the system each time they are freed, and must fault them back in.
    let (long_links, short_links) = if len <= 16 * 1024 {
        (
            zeroed(&mut scratch.links, len),
            zeroed(&mut scratch.short_links, len),
        )
    } else {
        zeroed(&mut scratch.links, 2 * len).split_at_mut(len)
    };
    // Each token covers at least one byte.
    let cap = n.min(63 * ENC_STRETCH);
    let slab = sized(&mut scratch.slab, cap + marks * SYM_STRIDE);
    slab[cap..cap + SYM_STRIDE].fill(0);
    let mut at = scratch.prefix;
    let mut ts = TokStream::new(at, 0, cap, cap, apart, marks);
    // Short streams finish before the first adaptation, eight stretches in.
    let mut counts = None;
    if at == 0 {
        ts.literal(slab, data[0]);
        at = 1;
    }
    let mut linked = 0;
    let mut turn = 0usize;
    // Small inputs end before the first check of the literal costs, so guess from the bytes.
    let mut dear = scratch.blood || is_binary(&data[at..n.min(at + 1_024)]);
    while n - at > ENC_TAIL {
        let stop = (at + ENC_STRETCH).min(n - ENC_TAIL);
        ts.reserve(slab, w, out, data, at, stop - at);
        turn += 1;
        if turn & 15 == 8 {
            let counts = counts.get_or_insert_with(|| Counts::new(data));
            counts.learn(&ts.seen);
            let now = counts.are_dear(dear);
            if now != dear {
                linked = at.saturating_sub(WINDOW);
                dear = now;
            }
        }
        let (least, key) = if dear { (3, 5) } else { (4, 7) };
        let ahead = (stop + MAX_MATCH).min(n - 8);
        links.add(
            [&mut *long_links, &mut *short_links],
            data,
            linked,
            ahead,
            [key, least],
        );
        linked = ahead;
        let earlier = links.earlier(long_links);
        let search = Search {
            try_period: level == 6 && !scratch.blood,
            least: least as usize,
            overlap: (key - 2) as usize,
            depth: links_depth(earlier, links.mask, at, stop, base_depth),
        };
        let chains = [earlier, links.earlier(short_links)];
        at = match links.mask + 1 {
            4_096 => search.stretch::<4_096, false>(chains, data, at, stop, slab, &mut ts),
            16_384 => search.stretch::<16_384, false>(chains, data, at, stop, slab, &mut ts),
            32_768 => search.stretch::<32_768, false>(chains, data, at, stop, slab, &mut ts),
            // The cursor only moves forward. Once a full window precedes it, every
            // wrapped offset is valid for the rest of this stretch.
            _ if at >= WINDOW => {
                search.stretch::<65_536, true>(chains, data, at, stop, slab, &mut ts)
            }
            _ => search.stretch::<65_536, false>(chains, data, at, stop, slab, &mut ts),
        };
    }
    ts.reserve(slab, w, out, data, at, n - at);
    ts.literals(slab, &data[at..]);
    ts.finish(slab, w, out, data);
}

/// Offset from the start of the preceding window. Equal positions mean offset
/// zero, a full window back. Before the window fills, clamp the distance to `at`.
#[inline(always)]
fn window_offset(from: usize, prev: usize) -> usize {
    prev.wrapping_sub(from) & (WINDOW - 1)
}

#[inline(always)]
fn link_dist(from: usize, prev: usize, at: usize) -> usize {
    (WINDOW - window_offset(from, prev)).min(at)
}

/// The preceding window and the eight bytes at the cursor, before the encoder tail.
#[inline(always)]
fn probe_window(data: &[u8], at: usize) -> &[u8; WINDOW + 8] {
    data[at - WINDOW..].leading().unwrap()
}

#[derive(Clone, Copy)]
struct Match {
    len: usize,
    dist: usize,
}

impl Match {
    #[inline(always)]
    fn beats(self, other: Self, skipped: usize) -> bool {
        self.len >= other.len
            && 4 * self.len + self.dist.leading_zeros() as usize
                > 4 * other.len + other.dist.leading_zeros() as usize + 2 * skipped
    }
}

/// Most probes have room for a full match. Bound both slices once, leaving
/// only the tail of the input to the variable-length search.
#[inline(always)]
fn extend(data: &[u8], at: usize, earlier: usize, start: usize) -> usize {
    if data.len() - at < MAX_MATCH {
        return extend_to_limit(data, at, earlier, start);
    }
    let left = data[at..].leading::<MAX_MATCH>().unwrap();
    let right = data[earlier..].leading::<MAX_MATCH>().unwrap();
    let mut len = start;
    while len <= MAX_MATCH - 8 {
        let diff = load_u64(left, len) ^ load_u64(right, len);
        if diff != 0 {
            return len + (diff.trailing_zeros() >> 3) as usize;
        }
        len += 8;
    }
    // Overlap bytes already matched to cover the remainder with one word.
    let diff = load_u64(left, MAX_MATCH - 8) ^ load_u64(right, MAX_MATCH - 8);
    MAX_MATCH - 8 + (diff.trailing_zeros() >> 3) as usize
}

struct Search {
    try_period: bool,
    least: usize,
    overlap: usize,
    depth: usize,
}

impl Search {
    fn stretch<const N: usize, const FULL: bool>(
        &self,
        chains: [&[u16]; 2],
        data: &[u8],
        mut at: usize,
        stop: usize,
        slab: &mut [u32],
        ts: &mut TokStream,
    ) -> usize {
        let [long, short] = chains.map(|chain| chain.leading::<N>().unwrap());
        let probe = |at: usize| {
            let slot = at & (N - 1);
            let distance = |link: u16| {
                let prev = usize::from(link);
                if N == 4_096 {
                    // No wrap or key change before the first model update.
                    at - prev
                } else if N <= WINDOW {
                    // Relinking with new keys can leave a head at or ahead of
                    // the probe. With no wrap, link_dist maps it to byte zero.
                    at - if prev < at { prev } else { 0 }
                } else {
                    link_dist(at, prev, at)
                }
            };
            let (near, far, nl, fl) = if FULL {
                let bytes = probe_window(data, at);
                let near = window_offset(at, usize::from(short[slot]));
                let far = window_offset(at, usize::from(long[slot]));
                let nl = match8(bytes, WINDOW, near);
                let fl = match8(bytes, WINDOW, far);
                (WINDOW - near, WINDOW - far, nl, fl)
            } else {
                let near = distance(short[slot]);
                let far = distance(long[slot]);
                let nl = match8(data, at, at - near);
                let fl = match8(data, at, at - far);
                (near, far, nl, fl)
            };
            if fl > nl {
                Match { len: fl, dist: far }
            } else {
                Match {
                    len: nl,
                    dist: near,
                }
            }
        };
        while at < stop {
            let mut best = probe(at);
            if best.len < self.least {
                ts.literal(slab, data[at]);
                at += 1;
                continue;
            }
            while best.len < 8 && at + 1 < stop {
                let next = probe(at + 1);
                if !next.beats(best, 1) {
                    break;
                }
                ts.literal(slab, data[at]);
                at += 1;
                best = next;
            }
            if best.len == 8 {
                best.len = extend(data, at, at - best.dist, 8);
                // Just after one damaged byte the previous copy ends one byte
                // short of a period. Try a whole match before the damage.
                if N > 16_384 && self.try_period && best.len + 1 == best.dist && best.dist <= 128 {
                    let dist = (MAX_MATCH / best.dist + 1) * best.dist;
                    if dist <= at && match8(data, at, at - dist) == 8 {
                        let len = extend(data, at, at - dist, 8);
                        let candidate = Match { len, dist };
                        if candidate.beats(best, 0) {
                            best = candidate;
                        }
                    }
                }
                // Walk links near the end of the match to find a longer occurrence
                // that starts here or after skipping up to two initial literals.
                let mut from = at + best.len - self.overlap;
                let mut place = from;
                let mut nearest = 0;
                for _ in 0..self.depth {
                    if best.len == MAX_MATCH || at + 2 >= stop {
                        break;
                    }
                    place = usize::from(long[place & (N - 1)]);
                    let (dist, diff) = if FULL {
                        let bytes = probe_window(data, at);
                        let offset = window_offset(from, place);
                        (
                            WINDOW - offset,
                            load_u64(bytes, offset) ^ load_u64(bytes, WINDOW),
                        )
                    } else {
                        let dist = if N == 4_096 {
                            // No wrap or key change, even at the end of a match.
                            (from - place).min(at)
                        } else {
                            link_dist(from, place, at)
                        };
                        (dist, load_u64(data, at - dist) ^ load_u64(data, at))
                    };
                    if dist <= nearest {
                        break;
                    }
                    nearest = dist;
                    if diff >= 65_536 {
                        continue;
                    }
                    let skip = usize::from(diff != 0) + usize::from(diff > 255);
                    let start = at + skip;
                    let len = extend(data, start, start - dist, 8 - skip);
                    let candidate = Match { len, dist };
                    if candidate.beats(best, skip) {
                        for &byte in &data[at..start] {
                            ts.literal(slab, byte);
                        }
                        at = start;
                        best = candidate;
                        from = at + len - self.overlap;
                        place = from;
                        nearest = 0;
                    }
                }
            }
            ts.push_match(slab, best.dist, best.len);
            at += best.len;
        }
        at
    }
}
