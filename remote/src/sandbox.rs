//! Test copies of Kinda's own files, so a test changes nothing of the
//! user's: writes to `/.kinda/` go to `/.kinda-test/`, and reads look there
//! first. A test so starts from the user's settings, fonts and covers, and
//! `/.kinda/` is never written.

use alloc::{format, string::String, vec::Vec};

use core::ops::{Deref, DerefMut};

use kinda_ui::storage::{Storage, StorageError};

/// Kinda's folder.
const REAL: &str = "/.kinda/";
/// Where a test's files go. Hidden from the library, as every folder with a
/// dot is.
pub const TEST_DIR: &str = "/.kinda-test";

/// Storage that keeps `/.kinda/` as it is while `on`.
pub struct Sandbox<S> {
    pub inner: S,
    on: bool,
}

/// `path` in the test folder, if it's in Kinda's.
fn test_path(path: &str) -> Option<String> {
    path.strip_prefix(REAL).map(|rest| format!("{TEST_DIR}/{rest}"))
}

impl<S: Storage> Sandbox<S> {
    pub fn new(inner: S, on: bool) -> Self {
        Self { inner, on }
    }

    /// The path to read `path` from.
    ///
    /// # Errors
    ///
    /// The card's: whether there's a test copy isn't known then, and the
    /// user's file could be older than what the test wrote.
    fn source(&mut self, path: &str) -> Result<String, StorageError> {
        let Some(test) = test_path(path).filter(|_| self.on) else { return Ok(String::from(path)) };
        match self.inner.size(&test) {
            Ok(_) => Ok(test),
            Err(StorageError::NotFound) => Ok(String::from(path)),
            Err(e @ (StorageError::NoCard | StorageError::TooBig | StorageError::Io)) => Err(e),
        }
    }
}

/// What the storage under it can do beyond files.
impl<S> Deref for Sandbox<S> {
    type Target = S;

    fn deref(&self) -> &S {
        &self.inner
    }
}

impl<S> DerefMut for Sandbox<S> {
    fn deref_mut(&mut self) -> &mut S {
        &mut self.inner
    }
}

impl<S: Storage> Storage for Sandbox<S> {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        self.inner.books()
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        self.inner.fonts()
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        self.inner.files(dir, keep, max)
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        self.inner.folders(dir, max)
    }

    /// Deleting only happens in the test folder; a book isn't deleted at
    /// all, and that's an error, so a test can't miss it.
    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        match test_path(path) {
            _ if !self.on => self.inner.remove(path),
            Some(test) => self.inner.remove(&test),
            None => Err(StorageError::Io),
        }
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        let path = self.source(path)?;
        self.inner.size(&path)
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        let path = self.source(path)?;
        self.inner.read_at(&path, offset, buf)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        match test_path(path) {
            _ if !self.on => self.inner.write(path, data),
            Some(test) => self.inner.write(&test, data),
            None => Err(StorageError::Io),
        }
    }

    /// What's written aside there starts anew (`at` 0), so nothing of the
    /// user's file has to be copied first.
    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        match test_path(path) {
            _ if !self.on => self.inner.append(path, at, data),
            Some(test) => self.inner.append(&test, at, data),
            None => Err(StorageError::Io),
        }
    }

    /// Only within the test folder: a book doesn't come or go in a test.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        match (test_path(from), test_path(to)) {
            _ if !self.on => self.inner.rename(from, to),
            (Some(from), Some(to)) => self.inner.rename(&from, &to),
            _ => Err(StorageError::Io),
        }
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use super::*;

    /// Files, and a path whose every read fails.
    #[derive(Default)]
    struct Files(BTreeMap<String, Vec<u8>>, Option<&'static str>);

    impl Storage for Files {
        fn books(&mut self) -> Result<Vec<String>, StorageError> {
            Ok(Vec::new())
        }

        fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
            Ok(Vec::new())
        }

        fn files(&mut self, _: &str, _: fn(&str) -> bool, _: usize) -> Result<Vec<String>, StorageError> {
            Ok(Vec::new())
        }

        fn folders(&mut self, _: &str, _: usize) -> Result<Vec<String>, StorageError> {
            Ok(Vec::new())
        }

        fn remove(&mut self, path: &str) -> Result<(), StorageError> {
            self.0.remove(path);
            Ok(())
        }

        fn size(&mut self, path: &str) -> Result<u64, StorageError> {
            if self.1 == Some(path) {
                return Err(StorageError::Io);
            }
            self.0.get(path).map(|d| d.len() as u64).ok_or(StorageError::NotFound)
        }

        fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
            let data = self.0.get(path).ok_or(StorageError::NotFound)?;
            let from = data.get(offset as usize..).unwrap_or_default();
            let n = buf.len().min(from.len());
            buf[..n].copy_from_slice(&from[..n]);
            Ok(n)
        }

        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
            self.0.insert(path.into(), data.into());
            Ok(())
        }

        fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
            let file = self.0.entry(path.into()).or_default();
            file.truncate(at as usize);
            file.extend_from_slice(data);
            Ok(())
        }

        fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
            let data = self.0.remove(from).ok_or(StorageError::NotFound)?;
            self.0.insert(to.into(), data);
            Ok(())
        }
    }

    const STATE: &str = "/.kinda/state.json";

    fn card() -> Files {
        Files([(STATE.into(), b"mine".to_vec()), ("/a.epub".into(), b"book".to_vec())].into(), None)
    }

    #[test]
    fn a_test_reads_the_users_files_and_writes_its_own() {
        let mut s = Sandbox::new(card(), true);
        assert_eq!(s.read(STATE).unwrap(), b"mine");
        s.write(STATE, b"test").unwrap();
        assert_eq!(s.read(STATE).unwrap(), b"test");
        s.write("/.kinda/progress/1.json", b"new").unwrap();
        s.remove(STATE).unwrap();
        assert_eq!(s.read(STATE).unwrap(), b"mine", "without its own it sees the user's again");
        assert_eq!(s.write("/a.epub", b""), Err(StorageError::Io));
        assert_eq!(s.remove("/a.epub"), Err(StorageError::Io));
        assert_eq!(s.read("/a.epub").unwrap(), b"book");
        // Next to what the test made, the card is as it was.
        let mut files = s.inner.0;
        files.retain(|path, _| !path.starts_with(TEST_DIR));
        assert_eq!(files, card().0);
    }

    #[test]
    fn files_arrive_in_the_test_folder_only() {
        const PART: &str = "/.kinda/upload.part";
        let mut s = Sandbox::new(card(), true);
        s.append(PART, 0, b"half ").unwrap();
        s.append(PART, 5, b"a font").unwrap();
        s.rename(PART, "/.kinda/fonts/a.ttf").unwrap();
        assert_eq!(s.read("/.kinda/fonts/a.ttf").unwrap(), b"half a font");
        s.append(PART, 0, b"a book").unwrap();
        assert_eq!(s.rename(PART, "/Books/b.epub"), Err(StorageError::Io));
        assert_eq!(s.append("/a.epub", 4, b"x"), Err(StorageError::Io));
        s.inner.0.retain(|path, _| !path.starts_with(TEST_DIR));
        assert_eq!(s.inner.0, card().0);
        // Without the sandbox they go where they should.
        let mut s = Sandbox::new(card(), false);
        s.append(PART, 0, b"a book").unwrap();
        s.rename(PART, "/Books/b.epub").unwrap();
        assert_eq!(s.read("/Books/b.epub").unwrap(), b"a book");
    }

    #[test]
    fn a_test_copy_that_cant_be_read_is_an_error() {
        let mut s = Sandbox::new(card(), true);
        s.inner.1 = Some("/.kinda-test/state.json");
        assert_eq!(s.size(STATE), Err(StorageError::Io));
        assert_eq!(s.read_at(STATE, 0, &mut [0; 4]), Err(StorageError::Io), "not the user's file");
        assert_eq!(s.read("/a.epub").unwrap(), b"book");
    }

    #[test]
    fn switched_off_it_changes_nothing() {
        let mut s = Sandbox::new(card(), false);
        s.inner.write("/.kinda-test/state.json", b"old test").unwrap();
        assert_eq!(s.read(STATE).unwrap(), b"mine");
        s.write(STATE, b"mine too").unwrap();
        s.remove("/a.epub").unwrap();
        assert_eq!(s.inner.0.get(STATE).unwrap(), b"mine too");
        assert!(!s.inner.0.contains_key("/a.epub"));
    }

    #[test]
    fn only_kindas_folder_is_moved() {
        assert_eq!(test_path("/.kinda/a/b"), Some("/.kinda-test/a/b".into()));
        assert_eq!(test_path("/.kinda-test/a"), None);
        assert_eq!(test_path("/books/.kinda/a"), None);
    }
}
