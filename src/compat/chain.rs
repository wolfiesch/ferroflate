//! Level 9's three-byte hash chain. Lookahead shares the 32 KiB window with history.

use crate::common::{extend_match, WINDOW};
use alloc::vec::Vec;

const MASK: usize = WINDOW - 1;

#[derive(Default)]
pub(super) struct Chain {
    data: Vec<u8>,
    heads: Vec<u16>,
    previous: Vec<u16>,
    hash: usize,
    // Links carry one more bit than a ring index. Zero ends a chain, even at
    // positions that are multiples of 65536.
    end: u16,
    retained: usize,
}

impl Chain {
    pub(super) fn reset(&mut self) {
        self.data.resize(WINDOW, 0);
        self.previous.resize(WINDOW, 0);
        self.end = 0;
        self.clear_history();
    }

    /// A full flush ends the chains but does not restart position numbering.
    pub(super) fn clear_history(&mut self) {
        // Each new triple overwrites its link before a search can visit it.
        self.heads.clear();
        self.heads.resize(WINDOW, 0);
        self.hash = 0;
        self.retained = 0;
    }

    pub(super) fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.data[usize::from(self.end) & MASK] = byte;
            self.end = self.end.wrapping_add(1);
            self.retained = (self.retained + 1).min(WINDOW);
            // Shifting five bits into a 15-bit hash drops the fourth-last byte.
            self.hash = ((self.hash << 5) ^ usize::from(byte)) & MASK;
            if self.retained >= 3 {
                let start = self.end.wrapping_sub(3);
                self.previous[usize::from(start) & MASK] =
                    core::mem::replace(&mut self.heads[self.hash], start);
            }
        }
    }

    pub(super) fn byte(&self, back: usize) -> u8 {
        self.data[usize::from(self.end).wrapping_sub(back) & MASK]
    }

    pub(super) fn copy(&self, out: &mut Vec<u8>, back: usize, len: usize) {
        let start = usize::from(self.end).wrapping_sub(back) & MASK;
        let first = len.min(WINDOW - start);
        out.reserve(len);
        out.extend_from_slice(&self.data[start..start + first]);
        out.extend_from_slice(&self.data[..len - first]);
    }

    /// Return only a strict improvement, keeping the nearest match on ties.
    pub(super) fn find(&self, ahead: usize, mut best: usize) -> (usize, usize) {
        if ahead <= best {
            return (0, 0);
        }
        let at = self.end.wrapping_sub(ahead as u16);
        let pos = usize::from(at) & MASK;
        let history = self.retained - ahead;
        let mut candidate = pos;
        let mut distance = 0;

        // Level 9 budgets 768 links, or 192 when trying to beat a long match.
        // Each group ends as soon as the two-byte improvement test succeeds,
        // even if a mismatch earlier in the string then rules the link out.
        let groups = if best < 32 { 256 } else { 64 };
        'search: for _ in 0..groups {
            for _ in 0..3 {
                let link = self.previous[candidate];
                let back = usize::from(at.wrapping_sub(link));
                if link == 0 || back == 0 || back > history {
                    break 'search;
                }
                candidate = usize::from(link) & MASK;
                if self.data[(candidate + best) & MASK] != self.data[(pos + best) & MASK]
                    || self.data[(candidate + best - 1) & MASK]
                        != self.data[(pos + best - 1) & MASK]
                {
                    continue;
                }
                let len = self.match_len(pos, candidate, ahead);
                if len > best {
                    best = len;
                    distance = back;
                    if best == ahead {
                        break 'search;
                    }
                }
                break;
            }
        }

        // The historical parser rejects the winning match, not individual
        // candidates: a rejected winner must not expose a shorter alternative.
        if distance == 0 || distance == pos || (best == 3 && distance >= 8192) {
            (0, 0)
        } else {
            (best, distance)
        }
    }

    fn match_len(&self, a: usize, b: usize, limit: usize) -> usize {
        if a.max(b) + limit <= WINDOW {
            return extend_match(&self.data, a, b, 0, limit);
        }
        let mut len = 0;
        while len < limit && self.data[(a + len) & MASK] == self.data[(b + len) & MASK] {
            len += 1;
        }
        len
    }
}
