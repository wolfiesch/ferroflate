//! DEFLATE block spelling for the miniz-compatible parser.

use alloc::vec::Vec;

use crate::common::{BitWriter, Histogram, SYM_DIST};
use crate::huff::{
    canonical_codes, huffman_lengths_into, Spelling, CL_EXTRA, CL_ORDER, FIXED_SPELLING,
};

/// Both builders merge in frequency then symbol order, prefer leaves on ties and
/// repair overlong codes by splitting the deepest available shorter code. Only
/// the native planner adds dummy leaves to empty and singleton alphabets.
fn lengths<const N: usize, const SLOTS: usize>(counts: &[u32], limit: usize) -> [u8; N] {
    let counts = &counts[..N];
    let mut lens = [0; N];
    if let Some(first) = counts.iter().position(|&n| n != 0) {
        if counts[first + 1..].iter().all(|&n| n == 0) {
            lens[first] = 1;
        } else {
            huffman_lengths_into::<SLOTS>(counts, limit, &mut lens);
        }
    }
    lens
}

fn header(w: &mut BitWriter, out: &mut Vec<u8>, lit: &[u8], dist: &[u8]) {
    // EOB is always present. A block with no matches describes one unused distance code.
    let hlit = lit.iter().rposition(|&n| n != 0).unwrap() + 1;
    let hdist = dist.iter().rposition(|&n| n != 0).unwrap_or(0) + 1;
    let mut runs = [(0, 0); 286 + 30];
    let mut used = 0;
    let mut counts = [0; 19];
    let mut push = |symbol: u8, extra: usize| {
        runs[used] = (symbol, extra as u8);
        used += 1;
        counts[usize::from(symbol)] += 1;
    };

    let mut sizes = lit[..hlit].iter().chain(&dist[..hdist]).copied().peekable();
    while let Some(len) = sizes.next() {
        let mut remaining = 1;
        while sizes.next_if_eq(&len).is_some() {
            remaining += 1;
        }
        // A nonzero run needs just one explicit length, even when several
        // consecutive repeat codes follow it across the alphabet boundary.
        if len != 0 {
            push(len, 0);
            remaining -= 1;
        }
        while remaining >= 3 {
            let (symbol, base, max) = match (len, remaining) {
                (0, 11..) => (18, 11, 138),
                (0, _) => (17, 3, 10),
                _ => (16, 3, 6),
            };
            let take = remaining.min(max);
            push(symbol, take - base);
            remaining -= take;
        }
        for _ in 0..remaining {
            push(len, 0);
        }
    }

    let cl = lengths::<19, 32>(&counts, 7);
    let hclen = CL_ORDER.iter().rposition(|&s| cl[s] != 0).unwrap().max(3) + 1;
    w.put(out, (hlit - 257) as u64, 5);
    w.put(out, (hdist - 1) as u64, 5);
    w.put(out, (hclen - 4) as u64, 4);
    for &s in &CL_ORDER[..hclen] {
        w.put(out, u64::from(cl[s]), 3);
    }
    let codes = canonical_codes(&cl);
    for &(symbol, extra) in &runs[..used] {
        let s = usize::from(symbol);
        let value = codes[s] | (u32::from(extra) << cl[s]);
        w.put(out, u64::from(value), u64::from(cl[s] + CL_EXTRA[s]));
    }
}

fn payload(w: &mut BitWriter, out: &mut Vec<u8>, tokens: &[u32], spelling: &Spelling) {
    for &token in tokens {
        let (value, bits) = spelling.spell(token);
        w.put(out, value, bits);
    }
}

/// BFINAL is already in the writer. Leave the following block or padding to the caller.
pub(super) fn emit(
    w: &mut BitWriter,
    out: &mut Vec<u8>,
    tokens: &[u32],
    counts: &Histogram,
    fixed: bool,
) {
    if fixed {
        w.put(out, 1, 2);
        payload(w, out, tokens, &FIXED_SPELLING);
        w.put(out, 0, 7);
        return;
    }

    w.put(out, 2, 2);
    let lit = lengths::<286, 512>(counts, 15);
    let dist = lengths::<30, 32>(&counts[SYM_DIST..], 15);
    header(w, out, &lit, &dist);
    let codes = canonical_codes(&lit);
    let spelling = Spelling::new(&codes, &lit, &canonical_codes(&dist), &dist);
    payload(w, out, tokens, &spelling);
    w.put(out, u64::from(codes[256]), u64::from(lit[256]));
}
