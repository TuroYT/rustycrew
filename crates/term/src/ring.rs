//! A byte ring addressed by the count of all bytes ever pushed.

use std::collections::VecDeque;

/// Longest UTF-8 sequence minus its first byte.
const MAX_CONTINUATION: usize = 3;

pub(crate) struct Ring {
    bytes: VecDeque<u8>,
    capacity: usize,
    /// Every byte ever pushed, including those already evicted.
    total: u64,
}

impl Ring {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            capacity,
            total: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn total(&self) -> u64 {
        self.total
    }

    /// Returns the offset of the first byte of `data`.
    pub(crate) fn push(&mut self, data: &[u8]) -> u64 {
        let offset = self.total;
        self.total += data.len() as u64;
        let kept = &data[data.len().saturating_sub(self.capacity)..];
        let overflow = (self.bytes.len() + kept.len()).saturating_sub(self.capacity);
        self.bytes.drain(..overflow.min(self.bytes.len()));
        self.bytes.extend(kept);
        offset
    }

    /// The retained bytes and the offset of the first one. When eviction cut a multi-byte
    /// character in two, the orphaned tail bytes are left out so the text starts on a
    /// character boundary.
    pub(crate) fn snapshot(&self) -> (u64, Vec<u8>) {
        let first = self.total - self.bytes.len() as u64;
        let (head, tail) = self.bytes.as_slices();
        let mut all = Vec::with_capacity(self.bytes.len());
        all.extend_from_slice(head);
        all.extend_from_slice(tail);
        if first == 0 {
            return (0, all);
        }
        let skip = all
            .iter()
            .take(MAX_CONTINUATION)
            .take_while(|byte| **byte & 0xC0 == 0x80)
            .count();
        all.drain(..skip);
        (first + skip as u64, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_ring_starts_at_zero() {
        let ring = Ring::new(4);
        assert_eq!(ring.snapshot(), (0, vec![]));
        assert_eq!(ring.total(), 0);
    }

    #[test]
    fn keeps_everything_under_capacity() {
        let mut ring = Ring::new(4);
        assert_eq!(ring.push(b"ab"), 0);
        assert_eq!(ring.push(b"cd"), 2);
        assert_eq!(ring.snapshot(), (0, b"abcd".to_vec()));
    }

    #[test]
    fn one_byte_over_evicts_one_byte() {
        let mut ring = Ring::new(4);
        ring.push(b"abcd");
        assert_eq!(ring.push(b"e"), 4);
        assert_eq!(ring.snapshot(), (1, b"bcde".to_vec()));
    }

    #[test]
    fn a_chunk_larger_than_the_ring_keeps_its_tail() {
        let mut ring = Ring::new(4);
        ring.push(b"xy");
        assert_eq!(ring.push(b"0123456789"), 2);
        assert_eq!(ring.snapshot(), (8, b"6789".to_vec()));
        assert_eq!(ring.total(), 12);
    }

    #[test]
    fn a_chunk_exactly_the_ring_size_replaces_it() {
        let mut ring = Ring::new(4);
        ring.push(b"ab");
        ring.push(b"cdef");
        assert_eq!(ring.snapshot(), (2, b"cdef".to_vec()));
    }

    #[test]
    fn empty_push_changes_nothing() {
        let mut ring = Ring::new(4);
        ring.push(b"abc");
        assert_eq!(ring.push(b""), 3);
        assert_eq!(ring.snapshot(), (0, b"abc".to_vec()));
    }

    #[test]
    fn eviction_in_the_middle_of_a_character_starts_after_it() {
        // "é" is the two bytes 0xC3 0xA9.
        let mut ring = Ring::new(4);
        ring.push("aébc".as_bytes()); // 5 bytes: only 'a' is evicted, "é" stays whole
        let (offset, bytes) = ring.snapshot();
        assert_eq!(bytes, "ébc".as_bytes());
        assert_eq!(offset, 1);

        let mut ring = Ring::new(4);
        ring.push("aébc".as_bytes());
        ring.push(b"d"); // evicts 'a' and 0xC3, leaving the orphan 0xA9
        let (offset, bytes) = ring.snapshot();
        assert_eq!(bytes, b"bcd");
        assert_eq!(offset, 3);
        assert_eq!(offset + bytes.len() as u64, ring.total());
    }

    #[test]
    fn a_four_byte_character_cut_after_its_first_byte_loses_three_orphans() {
        let mut ring = Ring::new(5);
        ring.push("😀xy".as_bytes()); // 4 + 2 bytes, evicts the first byte of the emoji
        let (offset, bytes) = ring.snapshot();
        assert_eq!(bytes, b"xy");
        assert_eq!(offset, 4);
    }

    #[test]
    fn intact_characters_at_the_cut_are_kept() {
        let mut ring = Ring::new(4);
        ring.push(b"ab");
        ring.push("éé".as_bytes());
        assert_eq!(ring.snapshot(), (2, "éé".as_bytes().to_vec()));
    }

    #[test]
    fn a_never_evicted_ring_does_not_skip_leading_continuation_bytes() {
        let mut ring = Ring::new(8);
        ring.push(&[0xA9, b'a']);
        assert_eq!(ring.snapshot(), (0, vec![0xA9, b'a']));
    }
}
