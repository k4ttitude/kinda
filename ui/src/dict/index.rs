//! Finding a word in a StarDict `.idx` or `.syn` file without loading it.
//!
//! Both files are sorted lists of `word\0` and a few bytes. Kinda reads one
//! through once and keeps every `stride`-th entry's first bytes and place
//! (`Table`), at most `MAX_SAMPLES` of them. A lookup searches those in
//! memory, then reads the file from the entry before the word.

use alloc::{string::String, vec::Vec};
use core::cmp::Ordering;

use super::Error;
use crate::storage::Storage;

/// The most samples a table keeps: 128 KB of memory, whatever the size of the
/// dictionary. A table that fills up drops every second one.
pub(super) const MAX_SAMPLES: usize = 8192;
/// Entries from one sample to the next, in a dictionary small enough.
const FIRST_STRIDE: u32 = 32;
/// The longest word Kinda accepts. StarDict's limit is 256 bytes; some
/// dictionaries have longer ones.
const MAX_WORD: usize = 1024;
/// What a lookup reads at a time: a stride is mostly under 1 KB.
const LOOKUP_CHUNK: usize = 4 << 10;
/// The most a lookup reads past its sample. Many entries can start with the
/// same `KEY` bytes.
const MAX_SCAN: u64 = 256 << 10;
/// Bytes of a word a sample keeps.
const KEY: usize = 12;
/// A saved sample: its key, and its place in the file.
const SAMPLE_BYTES: usize = KEY + 4;
/// A saved table's order, stride, count, file size and number of samples.
const HEAD_BYTES: usize = 20;
/// One entry in this many may be out of order: such a word may not be found,
/// but one misplaced word is no reason to refuse a dictionary.
const MISPLACED: u32 = 64;

/// How a file is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Order {
    /// As StarDict says: ASCII letters without their case.
    Fold,
    /// By plain bytes, as some tools write it.
    Bytes,
}

impl Order {
    pub(super) fn cmp(self, a: &[u8], b: &[u8]) -> Ordering {
        match self {
            Order::Fold => a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase)),
            Order::Bytes => a.cmp(b),
        }
    }
}

/// The first bytes of `word`, padded with zeros, which sort before any letter.
fn key(word: &[u8]) -> [u8; KEY] {
    let mut key = [0; KEY];
    key.iter_mut().zip(word).for_each(|(k, &b)| *k = b);
    key
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    key: [u8; KEY],
    /// Where the entry starts in the file.
    at: u32,
}

/// One entry of a file.
#[derive(Debug)]
pub(super) struct Item<'a> {
    pub at: u64,
    pub word: &'a [u8],
    /// The bytes after the word: a place in the `.dict` file, or an entry's
    /// number in the `.idx` file.
    pub tail: &'a [u8],
}

/// Reads a file entry by entry.
#[derive(Debug)]
pub(super) struct Scan {
    path: String,
    /// Where `buf` starts in the file.
    at: u64,
    buf: Vec<u8>,
    pos: usize,
    tail: usize,
    chunk: usize,
    ended: bool,
}

impl Scan {
    /// From byte `at` of `path`, whose entries have `tail` bytes after the
    /// word, reading `chunk` bytes at a time.
    pub(super) fn new(path: &str, at: u64, tail: usize, chunk: usize) -> Self {
        Self { path: String::from(path), at, buf: Vec::new(), pos: 0, tail, chunk, ended: false }
    }

    /// Where the next entry starts.
    pub(super) fn place(&self) -> u64 {
        // `pos` is at most the buffer's size.
        self.at + self.pos as u64
    }

    /// The next entry, `None` at the end of the file.
    pub(super) fn next(&mut self, storage: &mut impl Storage) -> Result<Option<Item<'_>>, Error> {
        loop {
            let rest = self.buf.get(self.pos..).unwrap_or_default();
            let word = rest.iter().position(|&b| b == 0);
            if word.unwrap_or(rest.len()) > MAX_WORD {
                return Err(Error::Damaged);
            }
            if let Some(len) = word.filter(|len| len + 1 + self.tail <= rest.len()) {
                let (from, at) = (self.pos, self.place());
                self.pos += len + 1 + self.tail;
                let (word, tail) = self.buf.get(from..self.pos).and_then(|e| e.split_at_checked(len)).ok_or(Error::Damaged)?;
                return Ok(Some(Item { at, word, tail: tail.get(1..).unwrap_or_default() }));
            }
            if self.ended {
                // Bytes left over: the file was cut.
                return if rest.is_empty() { Ok(None) } else { Err(Error::Damaged) };
            }
            self.at = self.place();
            self.buf.drain(..self.pos);
            self.pos = 0;
            let kept = self.buf.len();
            self.buf.resize(kept + self.chunk, 0);
            let read = storage.read_at(&self.path, self.at + kept as u64, self.buf.get_mut(kept..).unwrap_or_default())?;
            self.ended = read < self.chunk;
            self.buf.truncate(kept + read);
        }
    }
}

/// Takes a table's samples as a file is read through.
#[derive(Debug)]
pub(super) struct Sampler {
    stride: u32,
    count: u32,
    samples: Vec<Sample>,
    last: Vec<u8>,
    /// Entries that come before the one ahead of them, in either order.
    misplaced: [u32; 2],
}

impl Sampler {
    pub(super) fn new() -> Self {
        Self { stride: FIRST_STRIDE, count: 0, samples: Vec::new(), last: Vec::new(), misplaced: [0; 2] }
    }

    pub(super) fn push(&mut self, item: &Item<'_>) -> Result<(), Error> {
        let at = u32::try_from(item.at).map_err(|_| Error::Damaged)?;
        for (count, order) in self.misplaced.iter_mut().zip([Order::Fold, Order::Bytes]) {
            *count += u32::from(order.cmp(&self.last, item.word) == Ordering::Greater);
        }
        self.last.clear();
        self.last.extend_from_slice(item.word);
        if self.count.is_multiple_of(self.stride) {
            if self.samples.len() == MAX_SAMPLES {
                let mut odd = true;
                self.samples.retain(|_| {
                    odd = !odd;
                    !odd
                });
                self.stride *= 2;
            }
            // Dropping samples may have put this entry between two strides.
            if self.count.is_multiple_of(self.stride) {
                self.samples.push(Sample { key: key(item.word), at });
            }
        }
        // Fits: every entry takes over 4 bytes of a file under 4 GB.
        self.count += 1;
        Ok(())
    }

    /// The table of a file of `len` bytes. An error if the file isn't sorted.
    pub(super) fn finish(self, len: u32) -> Result<Table, Error> {
        let [fold, bytes] = self.misplaced;
        let (order, misplaced) = if fold <= bytes { (Order::Fold, fold) } else { (Order::Bytes, bytes) };
        if misplaced > self.count / MISPLACED {
            return Err(Error::Damaged);
        }
        Ok(Table { order, stride: self.stride, count: self.count, len, samples: self.samples })
    }
}

/// Where words are in a sorted file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Table {
    pub(super) order: Order,
    stride: u32,
    pub(super) count: u32,
    /// The file's size.
    len: u32,
    samples: Vec<Sample>,
}

impl Table {
    /// The last sample before every entry that starts with `word`'s first
    /// bytes.
    fn before(&self, word: &[u8]) -> Option<&Sample> {
        let key = key(word);
        let after = self.samples.partition_point(|s| self.order.cmp(&s.key, &key) == Ordering::Less);
        self.samples.get(after.saturating_sub(1))
    }

    /// Reads the file from `sample`. `Stale` if another entry is there now.
    fn open(sample: &Sample, storage: &mut impl Storage, path: &str, tail: usize, chunk: usize) -> Result<Scan, Error> {
        let mut scan = Scan::new(path, u64::from(sample.at), tail, chunk);
        match scan.next(storage) {
            Ok(Some(first)) if key(first.word) == sample.key => {}
            Ok(_) | Err(Error::Damaged | Error::Stale) => return Err(Error::Stale),
            Err(e @ Error::Storage(_)) => return Err(e),
        }
        // The first entry again: what was read stays in the buffer.
        scan.pos = 0;
        Ok(scan)
    }

    /// Calls `found` with every entry that is `word`, ignoring the case of
    /// ASCII letters if the file is sorted that way.
    pub(super) fn find(&self, storage: &mut impl Storage, path: &str, tail: usize, word: &[u8], mut found: impl FnMut(&Item<'_>)) -> Result<(), Error> {
        let Some(sample) = self.before(word) else { return Ok(()) };
        let mut scan = Self::open(sample, storage, path, tail, LOOKUP_CHUNK)?;
        let end = u64::from(sample.at) + MAX_SCAN;
        while let Some(item) = scan.next(storage)? {
            // Whatever the order says: a damaged list may repeat one word.
            if item.at >= end {
                break;
            }
            match self.order.cmp(item.word, word) {
                Ordering::Less => {}
                Ordering::Equal => found(&item),
                Ordering::Greater => break,
            }
        }
        Ok(())
    }

    /// Calls `found` with entry number `n`.
    pub(super) fn nth(&self, storage: &mut impl Storage, path: &str, tail: usize, n: u32, mut found: impl FnMut(&Item<'_>)) -> Result<(), Error> {
        let sample = usize::try_from(n / self.stride).ok().and_then(|i| self.samples.get(i));
        // A number past the end: a damaged .syn file.
        let Some(sample) = sample.filter(|_| n < self.count) else { return Err(Error::Damaged) };
        let mut scan = Self::open(sample, storage, path, tail, LOOKUP_CHUNK)?;
        for _ in 0..n % self.stride {
            scan.next(storage)?;
        }
        if let Some(item) = scan.next(storage)? {
            found(&item);
        }
        Ok(())
    }

    /// Calls `near` with the entries around `word` that start with its first
    /// letter, `reach` bytes of the file to each side at most.
    pub(super) fn around(&self, storage: &mut impl Storage, path: &str, tail: usize, word: &str, reach: u32, mut near: impl FnMut(&[u8])) -> Result<(), Error> {
        let letter = word.chars().next().map_or(0, char::len_utf8);
        let letter = word.as_bytes().get(..letter).unwrap_or_default();
        let (Some(first), Some(here)) = (self.before(letter), self.before(word.as_bytes())) else { return Ok(()) };
        let from = here.at.saturating_sub(reach);
        let Some(start) = self.samples.iter().find(|s| s.at >= from.max(first.at)) else { return Ok(()) };
        let mut scan = Self::open(start, storage, path, tail, 8 * LOOKUP_CHUNK)?;
        let end = u64::from(here.at) + u64::from(reach);
        while let Some(item) = scan.next(storage)? {
            let start = item.word.get(..letter.len()).unwrap_or(item.word);
            match self.order.cmp(start, letter) {
                Ordering::Less => {}
                Ordering::Equal if item.at < end => near(item.word),
                Ordering::Equal | Ordering::Greater => break,
            }
        }
        Ok(())
    }

    /// Appends the table to `out`, for the card.
    pub(super) fn save(&self, out: &mut Vec<u8>) {
        let order = match self.order {
            Order::Fold => 0,
            Order::Bytes => 1,
        };
        // Fits: at most `MAX_SAMPLES`.
        for n in [order, self.stride, self.count, self.len, self.samples.len() as u32] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for s in &self.samples {
            out.extend_from_slice(&s.key);
            out.extend_from_slice(&s.at.to_le_bytes());
        }
    }

    /// Reads a saved table of a file of `len` bytes from the start of `data`,
    /// and gives back the rest. `None` if it isn't one.
    pub(super) fn load(data: &[u8], len: u32) -> Option<(Self, &[u8])> {
        let (head, rest) = data.split_at_checked(HEAD_BYTES)?;
        let mut numbers = head.as_chunks::<4>().0.iter().map(|&b| u32::from_le_bytes(b));
        let order = match numbers.next()? {
            0 => Order::Fold,
            1 => Order::Bytes,
            _ => return None,
        };
        let (stride, count, saved_len, n) = (numbers.next()?, numbers.next()?, numbers.next()?, usize::try_from(numbers.next()?).ok()?);
        if saved_len != len || stride == 0 || n > MAX_SAMPLES || u32::try_from(n).ok()? != count.div_ceil(stride) {
            return None;
        }
        let (samples, rest) = rest.split_at_checked(n * SAMPLE_BYTES)?;
        let samples = samples
            .as_chunks::<SAMPLE_BYTES>()
            .0
            .iter()
            .map(|b| {
                let (word, at) = b.split_first_chunk::<KEY>()?;
                Some(Sample { key: *word, at: u32::from_le_bytes(*at.first_chunk()?) })
            })
            .collect::<Option<Vec<_>>>()?;
        Some((Self { order, stride, count, len, samples }, rest))
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;
    use crate::storage::MemStorage;

    fn file(words: &[&str]) -> Vec<u8> {
        words.iter().zip(0u32..).flat_map(|(w, i)| [w.as_bytes(), &[0], &i.to_be_bytes()].concat()).collect()
    }

    fn table(data: &[u8]) -> Result<Table, Error> {
        let mut s = MemStorage::with(&[("/i", data)]);
        let (mut scan, mut sampler) = (Scan::new("/i", 0, 4, 100), Sampler::new());
        while let Some(item) = scan.next(&mut s)? {
            sampler.push(&item)?;
        }
        sampler.finish(u32::try_from(data.len()).unwrap())
    }

    fn found(data: &[u8], table: &Table, word: &str) -> Vec<u32> {
        let mut s = MemStorage::with(&[("/i", data)]);
        let mut out = Vec::new();
        table.find(&mut s, "/i", 4, word.as_bytes(), |i| out.push(u32::from_be_bytes(i.tail.try_into().unwrap()))).unwrap();
        out
    }

    #[test]
    fn finds_every_word_of_a_big_list_and_no_other() {
        // Long common starts, so a key can't tell the words apart.
        let words: Vec<String> = (0..60_000).map(|i| format!("internationale{i:06}")).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let data = file(&words);
        let t = table(&data).unwrap();
        assert!(t.samples.len() <= MAX_SAMPLES);
        assert_eq!((t.count, t.stride), (60_000, 32));
        // Only the scan limit ends the search here: the first ones are found.
        for i in [0, 1, 31, 32, 33, 9_999] {
            assert_eq!(found(&data, &t, words[i]), [u32::try_from(i).unwrap()]);
        }
        assert_eq!(found(&data, &t, "internationale"), Vec::<u32>::new());
        let mut s = MemStorage::with(&[("/i", &data)]);
        for n in [0, 31, 32, 59_999] {
            let mut word = Vec::new();
            t.nth(&mut s, "/i", 4, n, |i| word = i.word.to_vec()).unwrap();
            assert_eq!(word, words[n as usize].as_bytes());
        }
        assert_eq!(t.nth(&mut s, "/i", 4, 60_000, |_| {}), Err(Error::Damaged));
    }

    #[test]
    fn a_full_table_doubles_its_stride() {
        let words: Vec<String> = (0..300_000).map(|i| format!("{i:06}")).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let data = file(&words);
        let t = table(&data).unwrap();
        assert_eq!(t.stride, 64);
        assert_eq!(t.samples.len(), 300_000usize.div_ceil(64));
        for i in (0..300_000).step_by(7_919) {
            assert_eq!(found(&data, &t, words[i]), [u32::try_from(i).unwrap()], "{i}");
        }
        let mut saved = Vec::new();
        t.save(&mut saved);
        saved.push(9);
        assert_eq!(Table::load(&saved, t.len), Some((t.clone(), &[9][..])));
        assert_eq!(Table::load(&saved, t.len + 1), None, "another file");
    }

    #[test]
    fn both_orders_work_and_a_mess_is_refused() {
        let folded = file(&["Apple", "apple", "Banana", "cherry"]);
        let t = table(&folded).unwrap();
        assert_eq!((t.order, found(&folded, &t, "APPLE")), (Order::Fold, [0, 1].into()));
        let bytes = file(&["Banana", "Zoo", "apple", "cherry"]);
        let t = table(&bytes).unwrap();
        assert_eq!((t.order, found(&bytes, &t, "apple"), found(&bytes, &t, "Apple")), (Order::Bytes, [2].into(), [].into()));
        assert_eq!(table(&file(&["z", "b", "y", "a", "x", "c"])), Err(Error::Damaged));
        assert_eq!(table(&[]).unwrap().count, 0);
        assert_eq!(found(&[], &table(&[]).unwrap(), "a"), Vec::<u32>::new());
    }

    #[test]
    fn a_word_repeated_without_end_is_read_only_so_far() {
        let words = alloc::vec!["truth"; 100_000];
        let data = file(&words);
        let found = found(&data, &table(&data).unwrap(), "truth").len();
        assert!(found > 0 && found as u64 <= MAX_SCAN.div_ceil(10), "{found} entries of 10 bytes");
    }

    #[test]
    fn cut_and_endless_files_are_errors() {
        let data = file(&["apple", "banana"]);
        for cut in 1..data.len() {
            if cut != 10 {
                assert_eq!(table(&data[..cut]), Err(Error::Damaged), "cut at {cut}");
            }
        }
        assert_eq!(table(&alloc::vec![b'a'; 1 << 20]), Err(Error::Damaged), "no end of the word");
    }

    #[test]
    fn a_file_that_changed_is_noticed() {
        let old = file(&["apple", "banana", "cherry"]);
        let t = table(&old).unwrap();
        for new in [&file(&["plum", "quince", "sloe"])[..], &[], &[b'x'; 50]] {
            let mut s = MemStorage::with(&[("/i", new)]);
            assert_eq!(t.find(&mut s, "/i", 4, b"banana", |_| {}), Err(Error::Stale));
        }
    }
}
