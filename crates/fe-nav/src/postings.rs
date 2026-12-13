//! [`PostingList`]: one word's postings in [`crate::CodeIndex`], as
//! delta-encoded varints.

/// A word's postings, `(chunk id, weighted frequency)` in increasing chunk
/// order, packed into one byte vector.
///
/// Each posting is the gap from the previous chunk id (the first is the id
/// itself), then the frequency, both as LEB128 varints: a common word's
/// gaps are mostly 1, so most postings take two bytes, against eight as a
/// `(u32, u16)`.
#[derive(Debug, Default)]
pub(crate) struct PostingList {
    bytes: Vec<u8>,
    /// The last posting's chunk id; 0 when empty.
    last: u32,
    len: u32,
}

/// A chunk id [`PostingList::renumber`] drops.
pub(crate) const DROPPED: u32 = u32::MAX;

impl PostingList {
    pub(crate) const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            last: 0,
            len: 0,
        }
    }

    /// Adds a posting, whose chunk id must be greater than every one held.
    pub(crate) fn push(&mut self, chunk: u32, frequency: u16) {
        debug_assert!(
            self.len == 0 || chunk > self.last,
            "posting {chunk} after {}",
            self.last
        );
        let gap = if self.len == 0 {
            chunk
        } else {
            chunk - self.last
        };
        write(&mut self.bytes, gap);
        write(&mut self.bytes, u32::from(frequency));
        self.last = chunk;
        self.len += 1;
    }

    /// The postings, in increasing chunk order.
    pub(crate) fn iter(&self) -> Iter<'_> {
        Iter {
            rest: &self.bytes,
            chunk: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len as usize
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Keeps the postings whose chunk id `keep` passes.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(u32) -> bool) {
        self.rewrite(|chunk| if keep(chunk) { chunk } else { DROPPED });
    }

    /// Gives each posting's chunk the id `renumbered` holds at its old one,
    /// dropping those it gives [`DROPPED`]. The new ids must keep the
    /// postings' order.
    pub(crate) fn renumber(&mut self, renumbered: &[u32]) {
        self.rewrite(|chunk| renumbered[chunk as usize]);
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.bytes.shrink_to_fit();
    }

    /// The bytes the list holds on the heap, by capacity.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.bytes.capacity()
    }

    /// The bytes its postings take, encoded: at most
    /// [`PostingList::heap_bytes`].
    pub(crate) fn encoded_bytes(&self) -> usize {
        self.bytes.len()
    }

    /// Maps each chunk id through `new_id` ([`DROPPED`] drops it),
    /// re-encoding in place.
    ///
    /// The write cursor never passes the read one: the ids kept stay in
    /// order and come no further apart, so a kept posting's new gap is at
    /// most the old gaps since the last one kept, summed, and a varint of a
    /// sum is no longer than the varints of its parts together.
    fn rewrite(&mut self, mut new_id: impl FnMut(u32) -> u32) {
        let (mut read, mut written) = (0, 0);
        let (mut old, mut last, mut len) = (0u32, 0u32, 0u32);
        let mut buf = [0u8; 10];
        while read < self.bytes.len() {
            old += read_varint(&self.bytes, &mut read);
            let frequency = read_varint(&self.bytes, &mut read);
            let chunk = new_id(old);
            if chunk == DROPPED {
                continue;
            }
            debug_assert!(len == 0 || chunk > last, "posting {chunk} after {last}");
            let gap = if len == 0 { chunk } else { chunk - last };
            let mut n = put(&mut buf, gap);
            n += put(&mut buf[n..], frequency);
            debug_assert!(written + n <= read);
            self.bytes[written..written + n].copy_from_slice(&buf[..n]);
            written += n;
            last = chunk;
            len += 1;
        }
        self.bytes.truncate(written);
        self.last = last;
        self.len = len;
    }
}

/// The postings of a [`PostingList`], decoded.
#[derive(Clone)]
pub(crate) struct Iter<'a> {
    /// The postings not yet decoded.
    rest: &'a [u8],
    /// The last posting's chunk id.
    chunk: u32,
}

impl Iterator for Iter<'_> {
    type Item = (u32, u16);

    #[inline]
    fn next(&mut self) -> Option<(u32, u16)> {
        // Most postings are a one-byte gap and a one-byte frequency.
        match *self.rest {
            [gap, frequency, ref rest @ ..] if (gap | frequency) < 0x80 => {
                self.rest = rest;
                self.chunk += u32::from(gap);
                Some((self.chunk, u16::from(frequency)))
            }
            [] => None,
            _ => Some(self.next_long()),
        }
    }
}

impl Iter<'_> {
    /// Skips to the first posting whose chunk id is at least `target`, and
    /// gives it, past it; `None` once there's none.
    ///
    /// Where four postings in a row have one-byte gaps and frequencies, as
    /// most of a common word's do, it skips them together when they all
    /// end before `target`, summing their gaps with one multiply.
    pub(crate) fn seek(&mut self, target: u32) -> Option<(u32, u16)> {
        const HIGH_BITS: u64 = 0x8080_8080_8080_8080;
        const GAPS: u64 = 0x00ff_00ff_00ff_00ff;
        loop {
            while let Some((word, tail)) = self.rest.split_first_chunk::<8>() {
                let word = u64::from_le_bytes(*word);
                if word & HIGH_BITS != 0 {
                    break;
                }
                // The four gaps, summed in the top 16 bits.
                let gaps = ((word & GAPS).wrapping_mul(0x0001_0001_0001_0001) >> 48) as u32;
                if u64::from(self.chunk) + u64::from(gaps) >= u64::from(target) {
                    break;
                }
                self.chunk += gaps;
                self.rest = tail;
            }
            let (chunk, frequency) = self.next()?;
            if chunk >= target {
                return Some((chunk, frequency));
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn next_long(&mut self) -> (u32, u16) {
        let mut at = 0;
        self.chunk += read_varint(self.rest, &mut at);
        let frequency = read_varint(self.rest, &mut at);
        self.rest = &self.rest[at..];
        (self.chunk, frequency as u16)
    }
}

/// Appends `value` as a LEB128 varint.
fn write(bytes: &mut Vec<u8>, value: u32) {
    let mut buf = [0u8; 5];
    let n = put(&mut buf, value);
    bytes.extend_from_slice(&buf[..n]);
}

/// Writes `value` as a LEB128 varint at the start of `buf`, returning its
/// length.
fn put(buf: &mut [u8], mut value: u32) -> usize {
    let mut n = 0;
    while value >= 0x80 {
        buf[n] = (value as u8) | 0x80;
        value >>= 7;
        n += 1;
    }
    buf[n] = value as u8;
    n + 1
}

/// Reads the LEB128 varint at `*at`, moving `*at` past it.
fn read_varint(bytes: &[u8], at: &mut usize) -> u32 {
    let byte = bytes[*at];
    *at += 1;
    if byte < 0x80 {
        return u32::from(byte);
    }
    let mut value = u32::from(byte & 0x7f);
    let mut shift = 7;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value |= u32::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return value;
        }
        shift += 7;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(postings: &[(u32, u16)]) -> PostingList {
        let mut list = PostingList::new();
        for &(chunk, frequency) in postings {
            list.push(chunk, frequency);
        }
        list
    }

    fn postings(list: &PostingList) -> Vec<(u32, u16)> {
        list.iter().collect()
    }

    #[test]
    fn round_trips_ids_and_frequencies() {
        // Gaps of 1, 127 (the largest one-byte varint), 128 (the smallest
        // two-byte one), then a jump to the largest id a chunk can have.
        let want = [
            (0, 1),
            (1, u16::MAX),
            (128, 1),
            (256, u16::MAX),
            (u32::MAX - 1, 1),
        ];
        let list = list(&want);
        assert_eq!(postings(&list), want);
        assert_eq!(list.len(), want.len());
        // Each posting's gap, then its frequency: a frequency of 1 takes one
        // byte and u16::MAX three; gaps of 0, 1 and 127 take one byte, 128
        // two, and u32::MAX - 1 - 256 five.
        let bytes = (1 + 1) + (1 + 3) + (1 + 1) + (2 + 3) + (5 + 1);
        assert_eq!(list.bytes.len(), bytes);
        assert!(list.heap_bytes() >= bytes);

        // The first id is held as itself.
        let single = self::list(&[(u32::MAX - 1, 7)]);
        assert_eq!(postings(&single), [(u32::MAX - 1, 7)]);
        assert_eq!(single.bytes.len(), 5 + 1);

        let mut shrunk = self::list(&want);
        shrunk.shrink_to_fit();
        assert_eq!(shrunk.heap_bytes(), bytes);
        assert_eq!(postings(&shrunk), want);

        // Runs of one-byte postings, decoded four at a time, broken by
        // longer ones at every alignment.
        let mut chunk = 0;
        let runs: Vec<(u32, u16)> = (0..300u32)
            .map(|n| {
                chunk += if n % 11 == 3 { 128 + n } else { 1 + n % 3 };
                (
                    chunk,
                    if n % 13 == 5 {
                        300
                    } else {
                        (n % 127 + 1) as u16
                    },
                )
            })
            .collect();
        assert_eq!(postings(&self::list(&runs)), runs);
        // Seeking finds the first posting at or past each target, whether
        // it skips four at a time or one.
        let list = self::list(&runs);
        let mut postings = list.iter();
        for (n, &(chunk, frequency)) in runs.iter().enumerate().skip(1).step_by(7) {
            // The posting itself, or just past the one before it.
            let target = if n % 2 == 0 { chunk } else { runs[n - 1].0 + 1 };
            assert_eq!(postings.seek(target), Some((chunk, frequency)), "{n}");
        }
        assert_eq!(postings.seek(u32::MAX), None);
        assert_eq!(postings.next(), None);

        let empty = PostingList::new();
        assert!(empty.is_empty());
        assert_eq!(empty.iter().next(), None);
        assert_eq!(empty.heap_bytes(), 0);
    }

    #[test]
    fn retain_keeps_order_and_gaps() {
        let all: Vec<(u32, u16)> = (0..400u32)
            .map(|chunk| (chunk * 3 + 5, (chunk % 7 + 1) as u16 * 1000))
            .collect();
        let mut list = list(&all);
        list.retain(|chunk| chunk % 2 == 0 && chunk != 5 + 3 * 398);
        let want: Vec<(u32, u16)> = (all.iter().copied())
            .filter(|&(chunk, _)| chunk % 2 == 0 && chunk != 5 + 3 * 398)
            .collect();
        assert_eq!(postings(&list), want);
        assert_eq!(list.len(), want.len());

        // Pushing goes on from the last posting kept, not the last pushed.
        let last = want.last().unwrap().0;
        list.push(last + 1, 9);
        let mut more = want.clone();
        more.push((last + 1, 9));
        assert_eq!(postings(&list), more);

        // Dropping the first keeps the next one's id whole.
        let mut list = self::list(&[(3, 1), (200, 2), (201, 3)]);
        list.retain(|chunk| chunk != 3);
        assert_eq!(postings(&list), [(200, 2), (201, 3)]);

        // Dropping everything leaves an empty list that starts over.
        list.retain(|_| false);
        assert!(list.is_empty());
        assert_eq!(list.bytes.len(), 0);
        list.push(0, 4);
        assert_eq!(postings(&list), [(0, 4)]);
    }

    #[test]
    fn renumber_drops_and_shifts() {
        let mut list = list(&[(0, 1), (2, 2), (130, 3), (131, 4), (1000, 5)]);
        // Chunks 1, 2 and 131 are freed; the rest close up in order.
        let mut renumbered = vec![DROPPED; 1001];
        let mut next = 0;
        for (chunk, new_id) in renumbered.iter_mut().enumerate() {
            if ![1, 2, 131].contains(&chunk) {
                *new_id = next;
                next += 1;
            }
        }
        list.renumber(&renumbered);
        assert_eq!(postings(&list), [(0, 1), (128, 3), (997, 5)]);
        assert_eq!(list.len(), 3);
        // Gaps of 0, 128 and 869, after 0, 2, 128, 1 and 869.
        assert_eq!(list.bytes.len(), (1 + 1) + (2 + 1) + (2 + 1));

        list.push(998, 6);
        assert_eq!(postings(&list), [(0, 1), (128, 3), (997, 5), (998, 6)]);
    }
}
