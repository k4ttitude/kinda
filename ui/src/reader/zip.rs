//! Reading files out of a zip archive (an EPUB is one), through `Storage`
//! so only the central directory and the entries asked for are read.
//! Stored and deflated entries; no zip64, encryption or multi-disk archives,
//! which EPUBs don't use.

use alloc::{boxed::Box, string::String, vec, vec::Vec};

use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF},
};

use crate::storage::{MAX_READ, Storage, StorageError};

/// Why an archive or entry couldn't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZipError {
    Storage(StorageError),
    /// Not a zip file, or a damaged one.
    Corrupt,
    /// A compression method other than stored or deflate.
    Unsupported,
    NotFound,
}

impl From<StorageError> for ZipError {
    fn from(e: StorageError) -> Self {
        ZipError::Storage(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    method: u16,
    compressed: u32,
    pub size: u32,
    /// Checksum of the unpacked data. Not checked on reading: it tells a
    /// changed file from the same one.
    crc: u32,
    /// Offset of the entry's local header.
    header: u32,
}

/// An archive's directory.
#[derive(Debug)]
pub struct Zip {
    path: String,
    /// Sorted by name.
    entries: Vec<Entry>,
}

const EOCD_SIG: u32 = 0x0605_4B50;
const CENTRAL_SIG: u32 = 0x0201_4B50;
const LOCAL_SIG: u32 = 0x0403_4B50;
/// The end record is 22 bytes plus a comment of at most 64 KiB.
const EOCD_MAX: u64 = 22 + 0xFFFF;

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl Zip {
    /// Whether the file has the same entries at the same places as when it
    /// was opened. A file that's no archive any more isn't the same.
    pub fn is_unchanged(&self, storage: &mut impl Storage) -> Result<bool, StorageError> {
        match Self::open(storage, &self.path) {
            Ok(now) => Ok(now.entries == self.entries),
            Err(ZipError::Storage(e)) => Err(e),
            Err(ZipError::Corrupt | ZipError::Unsupported | ZipError::NotFound) => Ok(false),
        }
    }

    /// Reads the central directory of the archive at `path`.
    pub fn open(storage: &mut impl Storage, path: &str) -> Result<Self, ZipError> {
        let size = storage.size(path)?;
        if size < 22 {
            return Err(ZipError::Corrupt);
        }
        // Most archives have no comment: try the last 22 bytes first.
        let mut tail_len = 22.min(size);
        let (tail, at) = loop {
            let mut tail = vec![0; tail_len as usize];
            storage.read_at(path, size - tail_len, &mut tail)?;
            let found = (0..=tail.len() - 22).rev().find(|&i| u32_at(&tail, i) == EOCD_SIG);
            match found {
                Some(i) => break (tail, i),
                None if tail_len < EOCD_MAX.min(size) => tail_len = EOCD_MAX.min(size),
                None => return Err(ZipError::Corrupt),
            }
        };
        let count = usize::from(u16_at(&tail, at + 10));
        let dir_size = u32_at(&tail, at + 12) as usize;
        let dir_offset = u64::from(u32_at(&tail, at + 16));
        if dir_offset + dir_size as u64 > size || dir_size as u64 > MAX_READ {
            return Err(ZipError::Corrupt);
        }
        let mut dir = vec![0; dir_size];
        storage.read_at(path, dir_offset, &mut dir)?;

        // The header's count is untrusted: each entry takes at least 46 bytes.
        let mut entries = Vec::with_capacity(count.min(dir_size / 46));
        let mut i = 0;
        while i + 46 <= dir.len() && u32_at(&dir, i) == CENTRAL_SIG {
            let name_len = usize::from(u16_at(&dir, i + 28));
            let extra_len = usize::from(u16_at(&dir, i + 30));
            let comment_len = usize::from(u16_at(&dir, i + 32));
            let name_end = i + 46 + name_len;
            if name_end > dir.len() {
                return Err(ZipError::Corrupt);
            }
            // Windows tools may write "\\" separators or a leading "/".
            let raw = String::from_utf8_lossy(&dir[i + 46..name_end]);
            let name = String::from(raw.replace('\\', "/").trim_start_matches('/'));
            entries.push(Entry {
                name,
                method: u16_at(&dir, i + 10),
                crc: u32_at(&dir, i + 16),
                compressed: u32_at(&dir, i + 20),
                size: u32_at(&dir, i + 24),
                header: u32_at(&dir, i + 42),
            });
            i = name_end + extra_len + comment_len;
        }
        entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { path: String::from(path), entries })
    }

    /// The entry named `name`; failing an exact match, one that differs
    /// only in letter case (books made on Windows often do).
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        match self.entries.binary_search_by(|e| e.name.as_str().cmp(name)) {
            Ok(i) => Some(&self.entries[i]),
            Err(_) => self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)),
        }
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The uncompressed content of entry `name`.
    pub fn read(&self, storage: &mut impl Storage, name: &str) -> Result<Vec<u8>, ZipError> {
        self.read_max(storage, name, MAX_READ)
    }

    /// The uncompressed content of entry `name`, if it and its compressed
    /// form take at most `max` bytes; else `TooBig`, before reading.
    pub fn read_max(&self, storage: &mut impl Storage, name: &str, max: u64) -> Result<Vec<u8>, ZipError> {
        let entry = self.entry(name).ok_or(ZipError::NotFound)?;
        let max = max.min(MAX_READ);
        if u64::from(entry.size) > max || u64::from(entry.compressed) > max {
            return Err(ZipError::Storage(StorageError::TooBig));
        }
        // One read for the local header and the data: the local name and
        // extra field usually match the central directory's, so read with
        // room for them and read again only if they're longer. On FAT each
        // read finds the file by path.
        let name_room = entry.name.len() + 64;
        let mut buf = vec![0; 30 + name_room + entry.compressed as usize];
        let n = storage.read_at(&self.path, u64::from(entry.header), &mut buf)?;
        if n < 30 || u32_at(&buf, 0) != LOCAL_SIG {
            return Err(ZipError::Corrupt);
        }
        let skip = 30 + usize::from(u16_at(&buf, 26)) + usize::from(u16_at(&buf, 28));
        let end = skip + entry.compressed as usize;
        let data = if end <= n {
            buf.truncate(end);
            buf.drain(..skip);
            buf
        } else {
            let mut data = vec![0; entry.compressed as usize];
            if storage.read_at(&self.path, u64::from(entry.header) + skip as u64, &mut data)? != data.len() {
                return Err(ZipError::Corrupt);
            }
            data
        };
        match entry.method {
            0 => Ok(data),
            8 => inflate(&data, entry.size as usize),
            _ => Err(ZipError::Unsupported),
        }
    }
}

/// Raw deflate into a buffer of the known size. The decompressor's state
/// (about 11 KB) lives on the heap, not the task's stack.
#[expect(clippy::wildcard_enum_match_arm, reason = "miniz_oxide's enum: anything but a full Done is corrupt")]
fn inflate(data: &[u8], size: usize) -> Result<Vec<u8>, ZipError> {
    let mut out = vec![0; size];
    let mut state = Box::<DecompressorOxide>::default();
    let (status, _, written) = decompress(&mut state, data, &mut out, 0, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    match status {
        TINFLStatus::Done if written == size => Ok(out),
        _ => Err(ZipError::Corrupt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    /// A zip with a stored "a.txt" ("hello") and a deflated "b.txt"
    /// ("hello hello hello hello"), made with Python's zipfile.
    pub const SAMPLE: &[u8] = include_bytes!("testdata/sample.zip");

    #[test]
    fn reads_stored_and_deflated_entries() {
        let mut s = MemStorage::with(&[("/s.zip", SAMPLE)]);
        let zip = Zip::open(&mut s, "/s.zip").unwrap();
        assert_eq!(zip.entries().len(), 2);
        assert_eq!(zip.read(&mut s, "a.txt").unwrap(), b"hello");
        assert_eq!(zip.read(&mut s, "b.txt").unwrap(), b"hello hello hello hello");
        assert_eq!(zip.read(&mut s, "c.txt"), Err(ZipError::NotFound));
        assert_eq!(zip.read(&mut s, "B.TXT").unwrap(), b"hello hello hello hello", "case-insensitive fallback");
    }

    #[test]
    fn rejects_non_zips() {
        let mut s = MemStorage::with(&[("/x.zip", b"not a zip file at all, just text that is long enough")]);
        assert_eq!(Zip::open(&mut s, "/x.zip").err(), Some(ZipError::Corrupt));
        let mut s = MemStorage::with(&[("/y.zip", b"tiny")]);
        assert_eq!(Zip::open(&mut s, "/y.zip").err(), Some(ZipError::Corrupt));
    }
}
