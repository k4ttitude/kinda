//! Files on the SD card, as the UI sees them. The firmware implements
//! `Storage` on the SD card, the emulator on a folder of the host, and the
//! tests in memory. Paths are absolute from the card's root, with `/`
//! separators: `/Dune/Dune.epub`, `/.kinda/state.json`.

use alloc::{string::String, vec::Vec};

/// Why a file operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    /// No card, or the card can't be read.
    NoCard,
    /// The file or a folder on its path doesn't exist.
    NotFound,
    /// The file is larger than Kinda reads into memory.
    TooBig,
    /// The card or filesystem gave an error.
    Io,
}

/// The largest file `Storage::read` loads whole, half the PSRAM heap. Formats
/// set lower limits of their own (a TXT stays in memory while open).
pub const MAX_READ: u64 = 8 << 20;

/// File access the UI needs.
pub trait Storage {
    /// Every `.epub` and `.txt` file on the card, skipping folders whose name
    /// starts with a dot, sorted by path; at most `library::MAX_BOOKS`, the
    /// first the walk finds.
    fn books(&mut self) -> Result<Vec<String>, StorageError>;

    /// Every `.ttf` and `.otf` file in `/.kinda/fonts/` and the folders right
    /// under it, sorted by path. No folder is `NotFound`'s business: a card
    /// without fonts gives an empty list.
    fn fonts(&mut self) -> Result<Vec<String>, StorageError>;

    /// The files right in folder `dir` (not below it) that `keep` accepts,
    /// sorted by path. A missing folder gives an empty list. The walk stops
    /// after `max` files: on a full folder, which ones is the filesystem's
    /// order, not the sort's.
    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError>;

    /// The names of the folders right in folder `dir`, sorted, at most `max`,
    /// without those that start with a dot. A missing folder gives an empty
    /// list. Storage that doesn't say otherwise has no folders.
    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        let (_, _) = (dir, max);
        Ok(Vec::new())
    }

    /// Deletes the file at `path`. A missing file is fine.
    fn remove(&mut self, path: &str) -> Result<(), StorageError>;

    /// The size of the file at `path` in bytes.
    fn size(&mut self, path: &str) -> Result<u64, StorageError>;

    /// Reads from `offset` into `buf`; returns how many bytes it read, which
    /// is less than `buf.len()` only at the end of the file.
    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError>;

    /// Replaces the file at `path` with `data`, creating it and its folders
    /// as needed. A power cut during the write may leave the old or the new
    /// content, never a mix, where the filesystem allows.
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError>;

    /// Writes `data` at `at`, the end of the file so far; 0 starts the file
    /// anew. For files too large for memory: write one aside, then `rename`
    /// it. Storage that doesn't say otherwise can't, so one around another
    /// has to pass it on.
    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        let (_, _, _) = (path, at, data);
        Err(StorageError::Io)
    }

    /// Moves a file, with everything written to it, to `to`, where none may
    /// be yet. Makes the folders `to` needs.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        let (_, _) = (from, to);
        Err(StorageError::Io)
    }

    /// Before power-off: finish every write and leave the card clean
    /// (unmounted). Later calls may fail with `NoCard`.
    fn close(&mut self) {}

    /// The whole file at `path`.
    fn read(&mut self, path: &str) -> Result<Vec<u8>, StorageError> {
        let size = self.size(path)?;
        if size > MAX_READ {
            return Err(StorageError::TooBig);
        }
        // Card files are untrusted: a failed allocation must not abort.
        let mut data = Vec::new();
        data.try_reserve_exact(size as usize).map_err(|_| StorageError::TooBig)?;
        data.resize(size as usize, 0);
        // A driver may return less than asked before the end; keep reading.
        let mut n = 0;
        while n < data.len() {
            match self.read_at(path, n as u64, &mut data[n..])? {
                0 => break,
                m => n += m,
            }
        }
        data.truncate(n);
        Ok(data)
    }
}

/// Whether the FAT driver takes the last name in `path`: 255 bytes at most,
/// and no character past U+FFFF. It finds out only once a file it renames has
/// lost its old name, and then the file's space is lost too.
pub fn fits_fat(path: &str) -> bool {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    name.len() <= 255 && name.chars().all(|c| c <= '\u{FFFF}')
}

/// Whether `path` names a book Kinda can open, by its extension. The files
/// that come with a dictionary aren't books.
pub fn is_book(path: &str) -> bool {
    let in_folder = |root: &str| path.split_at_checked(root.len()).is_some_and(|(start, rest)| start.eq_ignore_ascii_case(root) && rest.starts_with('/'));
    if crate::dict::ROOTS.into_iter().any(in_folder) {
        return false;
    }
    let Some((_, ext)) = path.rsplit_once('.') else { return false };
    ext.eq_ignore_ascii_case("epub") || ext.eq_ignore_ascii_case("txt")
}

/// Whether `path` names a font file Kinda can load, by its extension.
pub fn is_font(path: &str) -> bool {
    let Some((_, ext)) = path.rsplit_once('.') else { return false };
    ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf")
}

/// The file name of `path` without folders and extension, for showing a
/// book whose title isn't known.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Storage without a card, for a device whose card failed to mount.
pub struct NoCard;

impl Storage for NoCard {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        Err(StorageError::NoCard)
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        Err(StorageError::NoCard)
    }

    fn files(&mut self, _: &str, _: fn(&str) -> bool, _: usize) -> Result<Vec<String>, StorageError> {
        Err(StorageError::NoCard)
    }

    fn folders(&mut self, _: &str, _: usize) -> Result<Vec<String>, StorageError> {
        Err(StorageError::NoCard)
    }

    fn remove(&mut self, _: &str) -> Result<(), StorageError> {
        Err(StorageError::NoCard)
    }

    fn size(&mut self, _: &str) -> Result<u64, StorageError> {
        Err(StorageError::NoCard)
    }

    fn read_at(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, StorageError> {
        Err(StorageError::NoCard)
    }

    fn write(&mut self, _: &str, _: &[u8]) -> Result<(), StorageError> {
        Err(StorageError::NoCard)
    }

    fn append(&mut self, _: &str, _: u64, _: &[u8]) -> Result<(), StorageError> {
        Err(StorageError::NoCard)
    }

    fn rename(&mut self, _: &str, _: &str) -> Result<(), StorageError> {
        Err(StorageError::NoCard)
    }
}

/// Files in memory, for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemStorage {
    pub files: alloc::collections::BTreeMap<String, Vec<u8>>,
    /// Every write fails and changes nothing, as on a full card.
    pub fail_writes: bool,
    /// Every call says there's no card.
    pub out: bool,
}

#[cfg(test)]
impl MemStorage {
    pub fn with(files: &[(&str, &[u8])]) -> Self {
        Self { files: files.iter().map(|(p, d)| (String::from(*p), d.to_vec())).collect(), ..Self::default() }
    }

    /// The slot without a card.
    pub fn no_card() -> Self {
        Self { out: true, ..Self::default() }
    }

    fn card(&self) -> Result<(), StorageError> {
        if self.out { Err(StorageError::NoCard) } else { Ok(()) }
    }
}

#[cfg(test)]
impl Storage for MemStorage {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        self.card()?;
        Ok(self.files.keys().filter(|p| is_book(p) && !p.contains("/.")).cloned().collect())
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        self.card()?;
        let dir = alloc::format!("{dir}/");
        Ok(self.files.keys().filter(|p| p.strip_prefix(&dir).is_some_and(|rest| !rest.contains('/')) && keep(p)).take(max).cloned().collect())
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        self.card()?;
        let dir = alloc::format!("{dir}/");
        let mut names: Vec<String> =
            self.files.keys().filter_map(|p| Some(String::from(p.strip_prefix(&dir)?.split_once('/')?.0))).filter(|n| !n.starts_with('.')).collect();
        names.dedup();
        names.truncate(max);
        Ok(names)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.card()?;
        self.files.remove(path);
        Ok(())
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        self.card()?;
        let dir = alloc::format!("{}/", crate::fonts::FONT_DIR);
        Ok(self
            .files
            .keys()
            .filter(|p| is_font(p) && p.strip_prefix(&dir).is_some_and(|rest| rest.matches('/').count() <= 1))
            .cloned()
            .collect())
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        self.card()?;
        self.files.get(path).map(|d| d.len() as u64).ok_or(StorageError::NotFound)
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        self.card()?;
        let data = self.files.get(path).ok_or(StorageError::NotFound)?;
        let start = (offset as usize).min(data.len());
        let n = buf.len().min(data.len() - start);
        buf[..n].copy_from_slice(&data[start..start + n]);
        Ok(n)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.card()?;
        if self.fail_writes {
            return Err(StorageError::Io);
        }
        self.files.insert(String::from(path), data.to_vec());
        Ok(())
    }

    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        self.card()?;
        if self.fail_writes {
            return Err(StorageError::Io);
        }
        let file = self.files.entry(String::from(path)).or_default();
        if at == 0 {
            file.clear();
        }
        assert_eq!(file.len() as u64, at, "{path}");
        file.extend_from_slice(data);
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        self.card()?;
        if self.files.contains_key(to) || !fits_fat(to) {
            return Err(StorageError::Io);
        }
        let data = self.files.remove(from).ok_or(StorageError::NotFound)?;
        self.files.insert(String::from(to), data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_by_extension() {
        assert!(is_book("/a/Dune.EPUB"));
        assert!(is_book("/notes.txt"));
        assert!(!is_book("/cover.jpg"));
        assert!(!is_book("/README"));
        assert!(!is_book("/dictionaries/English/readme.txt") && !is_book("/Dictionaries/a.TXT"), "a dictionary's notes");
        assert!(is_book("/dictionaries.txt") && is_book("/books/dictionaries/a.epub") && is_book("/dictionaries of old/a.txt"));
        assert!(is_font("/.kinda/fonts/A.TTF"));
        assert!(is_font("/x.otf"));
        assert!(!is_font("/x.woff2"));
        assert_eq!(stem("/Dune/Dune Messiah.epub"), "Dune Messiah");
        assert_eq!(stem("plain"), "plain");
    }

    #[test]
    fn read_returns_the_whole_file() {
        let mut s = MemStorage::with(&[("/a.txt", b"hello")]);
        assert_eq!(s.read("/a.txt").unwrap(), b"hello");
        assert_eq!(s.read("/b.txt"), Err(StorageError::NotFound));
    }
}
