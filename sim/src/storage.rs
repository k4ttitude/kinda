//! The emulator's SD card: a folder on the host.

use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use kinda_ui::{
    fonts::FONT_DIR,
    storage::{Storage, StorageError, is_book, is_font},
};

pub struct DirStorage {
    root: PathBuf,
    /// The card is out: every call says so.
    pub out: bool,
}

impl DirStorage {
    pub fn new(root: PathBuf) -> Self {
        Self { root, out: false }
    }

    fn host_path(&self, path: &str) -> Result<PathBuf, StorageError> {
        if self.out {
            return Err(StorageError::NoCard);
        }
        // Card paths are absolute from the card's root; never step outside it.
        let rel = path.trim_start_matches('/');
        if rel.split('/').any(|part| part == "..") {
            return Err(StorageError::NotFound);
        }
        Ok(self.root.join(rel))
    }
}

#[expect(clippy::wildcard_enum_match_arm, reason = "std's ErrorKind: every other kind is Io")]
#[expect(clippy::needless_pass_by_value, reason = "by value so `.map_err(io_error)` reads plainly; io::Error is small")]
fn io_error(e: std::io::Error) -> StorageError {
    match e.kind() {
        std::io::ErrorKind::NotFound => StorageError::NotFound,
        _ => StorageError::Io,
    }
}

impl Storage for DirStorage {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        let mut books = Vec::new();
        walk(&self.host_path("/")?, "", usize::MAX, is_book, kinda_ui::library::MAX_BOOKS, &mut books).map_err(io_error)?;
        books.sort();
        Ok(books)
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        let mut fonts = Vec::new();
        match walk(&self.host_path(FONT_DIR)?, FONT_DIR, 1, is_font, usize::MAX, &mut fonts) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            r => r.map_err(io_error)?,
        }
        fonts.sort();
        Ok(fonts)
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        let mut files = Vec::new();
        match walk(&self.host_path(dir)?, dir, 0, keep, max, &mut files) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            r => r.map_err(io_error)?,
        }
        files.sort();
        Ok(files)
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        let entries = match fs::read_dir(self.host_path(dir)?) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            r => r.map_err(io_error)?,
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if names.len() < max && entry.path().is_dir() && !name.starts_with('.') {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        Ok(fs::metadata(self.host_path(path)?).map_err(io_error)?.len())
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        let mut file = fs::File::open(self.host_path(path)?).map_err(io_error)?;
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        let mut n = 0;
        while n < buf.len() {
            match file.read(&mut buf[n..]).map_err(io_error)? {
                0 => break,
                m => n += m,
            }
        }
        Ok(n)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        let target = self.host_path(path)?;
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(io_error)?;
        }
        // Write aside, then rename: a crash leaves the old or the new file.
        let tmp = target.with_extension("tmp");
        fs::write(&tmp, data).map_err(io_error)?;
        fs::rename(&tmp, &target).map_err(io_error)
    }

    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        let target = self.host_path(path)?;
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(io_error)?;
        }
        let mut file = fs::OpenOptions::new().create(true).write(true).truncate(at == 0).open(target).map_err(io_error)?;
        file.seek(SeekFrom::Start(at)).map_err(io_error)?;
        file.write_all(data).map_err(io_error)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        let (from, to) = (self.host_path(from)?, self.host_path(to)?);
        if to.exists() {
            return Err(StorageError::Io);
        }
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(io_error)?;
        }
        fs::rename(from, to).map_err(io_error)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        match fs::remove_file(self.host_path(path)?) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r.map_err(io_error),
        }
    }
}

/// Collects the paths under `dir` that `keep` accepts, as card paths,
/// skipping dot-folders, going at most `depth` folders down and stopping at
/// `max` paths.
fn walk(dir: &Path, prefix: &str, depth: usize, keep: fn(&str) -> bool, max: usize, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        if out.len() >= max {
            break;
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = format!("{prefix}/{name}");
        if entry.file_type()?.is_dir() {
            if depth > 0 {
                walk(&entry.path(), &path, depth - 1, keep, max, out)?;
            }
        } else if keep(&path) {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_books_reads_and_writes() {
        let dir = std::env::temp_dir().join(format!("kinda-sim-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("Dune")).unwrap();
        fs::create_dir_all(dir.join(".kinda")).unwrap();
        fs::write(dir.join("Dune/a.txt"), b"hello world").unwrap();
        fs::write(dir.join(".kinda/hidden.txt"), b"x").unwrap();
        fs::write(dir.join("cover.jpg"), b"x").unwrap();
        let mut s = DirStorage::new(dir.clone());
        assert_eq!(s.books().unwrap(), ["/Dune/a.txt"]);
        assert_eq!(s.fonts().unwrap(), Vec::<String>::new());
        fs::create_dir_all(dir.join(".kinda/fonts/F/deeper")).unwrap();
        for f in ["a.ttf", "F/b.otf", "F/deeper/c.ttf", "F/notes.txt"] {
            fs::write(dir.join(".kinda/fonts").join(f), b"x").unwrap();
        }
        assert_eq!(s.fonts().unwrap(), ["/.kinda/fonts/F/b.otf", "/.kinda/fonts/a.ttf"]);
        let mut buf = [0; 5];
        assert_eq!(s.read_at("/Dune/a.txt", 6, &mut buf).unwrap(), 5);
        assert_eq!(&buf, b"world");
        s.write("/.kinda/progress/x.json", b"{}").unwrap();
        assert_eq!(s.read("/.kinda/progress/x.json").unwrap(), b"{}");
        assert_eq!(s.size("/../etc/passwd"), Err(StorageError::NotFound));
        fs::remove_dir_all(dir).unwrap();
    }
}
