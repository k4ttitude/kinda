//! `.dict.dz`: gzip whose data restarts every `chunk` bytes, with the packed
//! size of each piece in the gzip header, so a definition can be unpacked
//! without what comes before it. The format: `man dictzip`.

use alloc::{boxed::Box, vec, vec::Vec};

use miniz_oxide::inflate::{
    TINFLStatus,
    core::{
        DecompressorOxide, decompress,
        inflate_flags::{TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF},
    },
};

use super::Error;
use crate::storage::Storage;

const EXTRA: u8 = 1 << 2;
const NAME: u8 = 1 << 3;
const COMMENT: u8 = 1 << 4;
const HEADER_CRC: u8 = 1 << 1;
/// The gzip header up to the flags, time and system, then the extra field's
/// size.
const FIXED: usize = 12;
/// The longest file name and comment in the header.
const MAX_NAMES: usize = 4 << 10;
/// The smallest piece accepted: dictzip makes them 58 KB, and a file with
/// tiny ones would take a card read for every few bytes.
const MIN_CHUNK: u16 = 512;

/// Where each piece of a `.dict.dz` file is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DictZip {
    /// Unpacked bytes per piece.
    chunk: u32,
    /// Where each piece starts in the file, and where the last one ends. At
    /// most 32,764: the extra field takes 64 KB.
    starts: Vec<u32>,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..)?.first_chunk().map(|&b| u16::from_le_bytes(b))
}

impl DictZip {
    /// Reads the header of the file at `path`.
    pub(super) fn open(storage: &mut impl Storage, path: &str) -> Result<Self, Error> {
        let len = storage.size(path)?;
        let mut head = [0; FIXED];
        let read = storage.read_at(path, 0, &mut head)?;
        let extra_len = usize::from(u16_at(&head, 10).unwrap_or(0));
        let [0x1F, 0x8B, 8, flags, ..] = head else { return Err(Error::Damaged) };
        if read < FIXED || flags & EXTRA == 0 {
            return Err(Error::Damaged);
        }
        // Fits: under 64 KB, and the names.
        let mut rest = vec![0; extra_len + MAX_NAMES];
        let read = storage.read_at(path, FIXED as u64, &mut rest)?;
        rest.truncate(read);
        let (extra, names) = rest.split_at_checked(extra_len).ok_or(Error::Damaged)?;
        let mut skip = 0;
        for flag in [NAME, COMMENT] {
            if flags & flag != 0 {
                let name = names.get(skip..).unwrap_or_default();
                skip += name.iter().position(|&b| b == 0).ok_or(Error::Damaged)? + 1;
            }
        }
        if flags & HEADER_CRC != 0 {
            skip += 2;
        }
        let data = u32::try_from(FIXED + extra_len + skip).map_err(|_| Error::Damaged)?;
        Self::pieces(extra, data, len).ok_or(Error::Damaged)
    }

    /// The pieces listed in the gzip header's `extra` field, the first one at
    /// `data` in a file of `len` bytes.
    fn pieces(mut extra: &[u8], data: u32, len: u64) -> Option<Self> {
        let field = loop {
            let (head, rest) = extra.split_at_checked(4)?;
            let (field, rest) = rest.split_at_checked(usize::from(u16_at(head, 2)?))?;
            if head.starts_with(b"RA") {
                break field;
            }
            extra = rest;
        };
        let (version, chunk, count) = (u16_at(field, 0)?, u16_at(field, 2)?, usize::from(u16_at(field, 4)?));
        let sizes = field.get(6..6 + 2 * count)?;
        if version != 1 || chunk < MIN_CHUNK {
            return None;
        }
        let mut at = data;
        let mut starts = Vec::with_capacity(count + 1);
        starts.push(at);
        for &size in sizes.as_chunks::<2>().0 {
            at = at.checked_add(u32::from(u16::from_le_bytes(size)))?;
            starts.push(at);
        }
        (u64::from(at) <= len).then_some(Self { chunk: u32::from(chunk), starts })
    }

    /// `len` unpacked bytes from `offset`. The caller limits `len`.
    pub(super) fn read(&self, storage: &mut impl Storage, path: &str, offset: u64, len: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(len);
        let chunk = u64::from(self.chunk);
        // Under 64 KB, both.
        let mut unpacked = vec![0; self.chunk as usize];
        let mut state = Box::<DecompressorOxide>::default();
        while out.len() < len {
            let at = offset.saturating_add(out.len() as u64);
            let piece = usize::try_from(at / chunk).map_err(|_| Error::Damaged)?;
            let (Some(&start), Some(&end)) = (self.starts.get(piece), self.starts.get(piece + 1)) else { return Err(Error::Damaged) };
            // `starts` never goes down, and a piece is under 64 KB.
            let mut packed = vec![0; (end - start) as usize];
            if storage.read_at(path, u64::from(start), &mut packed)? < packed.len() {
                return Err(Error::Damaged);
            }
            state.init();
            // A piece ends without ending the stream, so there is always
            // "more input"; the last one is done.
            let (status, _, n) = decompress(&mut state, &packed, &mut unpacked, 0, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | TINFL_FLAG_HAS_MORE_INPUT);
            if !matches!(status, TINFLStatus::Done | TINFLStatus::NeedsMoreInput | TINFLStatus::HasMoreOutput) {
                return Err(Error::Damaged);
            }
            // Fits: below `chunk`.
            let from = (at % chunk) as usize;
            let got = unpacked.get(from..n).filter(|got| !got.is_empty()).ok_or(Error::Damaged)?;
            out.extend(got.iter().take(len - out.len()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    /// 5,000 numbered lines in pieces of 1,000 bytes (`testdata/make.py`).
    const LINES: &[u8] = include_bytes!("testdata/lines.dict.dz");

    fn lines() -> Vec<u8> {
        (0..5000).flat_map(|i| alloc::format!("line {i:04}\n").into_bytes()).collect()
    }

    #[test]
    fn reads_any_part() {
        let mut s = MemStorage::with(&[("/d", LINES)]);
        let zip = DictZip::open(&mut s, "/d").unwrap();
        let all = lines();
        for (from, len) in [(0, 10), (995, 10), (999, 1), (1000, 1000), (3000, 5000), (all.len() - 5, 5), (0, 0)] {
            assert_eq!(zip.read(&mut s, "/d", from as u64, len).unwrap(), all[from..from + len], "{from} {len}");
        }
        assert_eq!(zip.read(&mut s, "/d", all.len() as u64 - 5, 6), Err(Error::Damaged), "past the end");
        assert_eq!(zip.read(&mut s, "/d", u64::MAX - 9, 5), Err(Error::Damaged));
    }

    #[test]
    fn cut_and_damaged_files_are_errors() {
        // The last 8 bytes are gzip's checksum: without them all data is there.
        for cut in (0..LINES.len() - 8).step_by(7) {
            let mut s = MemStorage::with(&[("/d", &LINES[..cut])]);
            assert_eq!(DictZip::open(&mut s, "/d"), Err(Error::Damaged), "cut at {cut}");
        }
        let mut seed = 1u32;
        for _ in 0..3000 {
            let mut data = LINES.to_vec();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let i = seed as usize % if seed & 1 == 0 { 200 } else { data.len() };
                data[i] = (seed >> 13) as u8;
            }
            let mut s = MemStorage::with(&[("/d", &data)]);
            if let Ok(zip) = DictZip::open(&mut s, "/d") {
                // Any answer but a panic.
                assert!(zip.read(&mut s, "/d", 1500, 3000).map_or(true, |d| d.len() == 3000));
            }
        }
        // Pieces of one byte: the size is at 18, after the gzip header, the
        // field's name and size, and the version.
        let mut tiny = LINES.to_vec();
        tiny[18..20].copy_from_slice(&1u16.to_le_bytes());
        let mut s = MemStorage::with(&[("/d", &tiny)]);
        assert_eq!(DictZip::open(&mut s, "/d"), Err(Error::Damaged));
        // Plain gzip has no list of pieces.
        let mut s = MemStorage::with(&[("/d", &[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0])]);
        assert_eq!(DictZip::open(&mut s, "/d"), Err(Error::Damaged));
    }
}
