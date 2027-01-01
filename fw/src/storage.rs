//! `kinda_ui::Storage` on the SD card's FAT volume.
//!
//! Files are opened by path on every call, as the trait asks; the disk's
//! sector cache keeps that cheap.
//!
//! A write goes to `<name>.tmp`, then the old file is removed and the copy
//! renamed, with the disk flushed after each step, so a power cut between
//! steps leaves the old file, the new one, or the new one as `.tmp`. A read
//! falls back to `.tmp`, and the next write of that file first puts a lone
//! `.tmp` in place. Within one step `fatfs` can still leave a window: its
//! rename marks the old entry deleted before it writes the new one, so a
//! cut there in a folder that spans sectors can lose both names.
//!
//! On power-off `close` unmounts the volume, which writes the FAT32 free
//! count and clears the "not unmounted" flag that PCs warn about.

use alloc::{format, rc::Rc, string::String, vec::Vec};
use core::cell::RefCell;

use fatfs::{Dir, FileSystem, FsOptions, LossyOemCpConverter, NullTimeProvider, Read, Seek, SeekFrom, Write};
use kinda_ui::{
    fonts::FONT_DIR,
    storage::{fits_fat, Storage, StorageError, is_book, is_font},
};

use crate::{
    disk::{Disk, DiskError},
    sd::{Card, SdError},
};

type Fs<'d> = FileSystem<Disk<'d>, NullTimeProvider, LossyOemCpConverter>;
type FsDir<'a, 'd> = Dir<'a, Disk<'d>, NullTimeProvider, LossyOemCpConverter>;
type FsFile<'a, 'd> = fatfs::File<'a, Disk<'d>, NullTimeProvider, LossyOemCpConverter>;

/// The files as the UI gets them. For the remote control, Kinda's own can
/// be test copies.
#[cfg(not(feature = "remote"))]
pub type Files<'d> = SdStorage<'d>;
#[cfg(feature = "remote")]
pub type Files<'d> = kinda_remote::sandbox::Sandbox<SdStorage<'d>>;

/// The files of a card that was just mounted.
pub fn files(card: SdStorage<'_>) -> Files<'_> {
    #[cfg(feature = "remote")]
    let card = crate::remote::sandbox(card);
    card
}

/// The mounted card under `files`.
pub fn mounted(files: Files<'_>) -> SdStorage<'_> {
    #[cfg(feature = "remote")]
    let files = files.inner;
    files
}

/// Folders the library walks into, at most: deeper trees are rare and a
/// cycle in a damaged filesystem must not hang the scan.
const MAX_DEPTH: usize = 8;

pub struct SdStorage<'d> {
    /// `None` after `close`.
    fs: Option<Fs<'d>>,
    /// The card under `fs`, for `into_card`.
    card: Rc<RefCell<Card<'d>>>,
    /// The volume's serial number, made up when it was formatted.
    volume: u32,
}

/// What tells one card from another. Cheap cards may share the id register,
/// so the size and the volume's serial number count too.
#[derive(Clone, Copy, Debug)]
pub struct CardId {
    cid: [u32; 4],
    blocks: Option<u32>,
    volume: u32,
}

impl CardId {
    /// Whether both are the same card with the same volume. A size that
    /// couldn't be read says nothing.
    pub fn is_same(&self, other: &Self) -> bool {
        let sizes_differ = self.blocks.zip(other.blocks).is_some_and(|(a, b)| a != b);
        self.cid == other.cid && self.volume == other.volume && !sizes_differ
    }
}

/// The card, when nothing else holds it any more.
fn unshared(card: Rc<RefCell<Card<'_>>>) -> Option<Card<'_>> {
    Rc::into_inner(card).map(RefCell::into_inner)
}

#[expect(clippy::wildcard_enum_match_arm, reason = "fatfs's enum: every other error is Io")]
fn error(e: fatfs::Error<DiskError>) -> StorageError {
    match e {
        fatfs::Error::NotFound => StorageError::NotFound,
        fatfs::Error::Io(DiskError::Card(SdError::NoCard | SdError::Lost)) => StorageError::NoCard,
        e => {
            log::warn!("sd: {e:?}");
            StorageError::Io
        }
    }
}

/// A card path without its leading `/`, as `fatfs` wants it.
fn rel(path: &str) -> &str {
    path.trim_start_matches('/')
}

impl<'d> SdStorage<'d> {
    /// Mounts the FAT volume of `sectors` sectors at `start`. If that fails,
    /// it says why and gives the card back.
    pub fn mount(mut card: Card<'d>, start: u32, sectors: u32) -> Result<Self, (fatfs::Error<DiskError>, Option<Card<'d>>)> {
        // Before the first sector is remembered.
        card.guard();
        let card = Rc::new(RefCell::new(card));
        match FileSystem::new(Disk::new(card.clone(), start, sectors), FsOptions::new()) {
            Ok(fs) => {
                log::info!("sd: {:?} volume mounted", fs.fat_type());
                let volume = fs.volume_id();
                Ok(Self { fs: Some(fs), card, volume })
            }
            // `new` dropped the disk, so this is the only holder left.
            Err(e) => Err((e, unshared(card))),
        }
    }

    /// Unmounts the volume and gives the card back, with every write on it.
    /// The error is the card without that promise: it didn't take a write,
    /// which is lost now, or `close` ran before, and nobody can tell.
    pub fn into_card(mut self) -> Result<Card<'d>, Option<Card<'d>>> {
        // `close` alone wouldn't do: it can only log that a write failed.
        let stored = match self.fs.as_ref().map(FileSystem::flush) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                log::error!("sd: the last writes failed ({e:?})");
                false
            }
            None => false,
        };
        // The disk tries what's left once more, on this card only (see
        // `sd::Card::swapped`), and forgets it.
        self.close();
        match unshared(self.card) {
            Some(card) if stored => Ok(card),
            card => Err(card),
        }
    }

    /// Whether the card answers. Only between transfers.
    pub fn answers(&mut self) -> bool {
        self.card.borrow_mut().answers()
    }

    /// Whether the card stopped answering: nothing reads or writes it now.
    pub fn lost(&self) -> bool {
        self.card.borrow().lost()
    }

    /// What tells this card, as it's formatted now, from others.
    pub fn id(&self) -> CardId {
        let card = self.card.borrow();
        CardId { cid: card.cid(), blocks: card.blocks(), volume: self.volume }
    }

    /// Refuses every read and write from now on: the card has to be mounted
    /// again.
    pub fn refuse(&mut self) {
        self.card.borrow_mut().refuse();
    }

    /// Lets go of a card that was out, and of all that's remembered of it.
    /// Nothing is written: the card is refused first.
    pub fn abandon(mut self) -> Option<Card<'d>> {
        self.card.borrow_mut().refuse();
        // Its last writes fail at the first sector, and say so in the log.
        self.fs = None;
        unshared(self.card)
    }

    fn fs(&self) -> Result<&Fs<'d>, StorageError> {
        // The cache would still answer.
        if self.lost() {
            return Err(StorageError::NoCard);
        }
        self.fs.as_ref().ok_or(StorageError::NoCard)
    }

    /// Collects the paths under `dir` that `keep` accepts, skipping
    /// dot-folders and going at most `depth` folders down.
    fn walk(dir: &FsDir<'_, 'd>, prefix: &str, depth: usize, keep: fn(&str) -> bool, max: usize, out: &mut Vec<String>) -> Result<(), fatfs::Error<DiskError>> {
        for entry in dir.iter() {
            if out.len() >= max {
                break;
            }
            let entry = entry?;
            let name = entry.file_name();
            if name.starts_with('.') {
                continue;
            }
            let path = format!("{prefix}/{name}");
            if entry.is_dir() {
                if depth > 0 {
                    Self::walk(&entry.to_dir(), &path, depth - 1, keep, max, out)?;
                }
            } else if keep(&path) {
                out.push(path);
            }
        }
        Ok(())
    }

    /// Opens `path`, or its `.tmp` copy left by a write cut short.
    fn open(&self, path: &str) -> Result<FsFile<'_, 'd>, StorageError> {
        let root = self.fs()?.root_dir();
        match root.open_file(rel(path)) {
            Err(fatfs::Error::NotFound) => root.open_file(&format!("{}.tmp", rel(path))).map_err(error),
            other => other.map_err(error),
        }
    }

    /// Creates the folders of `path` that don't exist yet.
    fn create_dirs(root: &FsDir<'_, 'd>, path: &str) -> Result<(), StorageError> {
        let Some((dirs, _)) = path.rsplit_once('/') else { return Ok(()) };
        let mut at = 0;
        for part in dirs.split('/') {
            at += part.len();
            let sub = &dirs[..at];
            at += 1;
            match root.create_dir(sub) {
                Ok(_) | Err(fatfs::Error::AlreadyExists) => {}
                Err(e) => return Err(error(e)),
            }
        }
        Ok(())
    }

    /// Writes `data` as `tmp`, a new file each time.
    fn write_tmp(root: &FsDir<'_, 'd>, path: &str, tmp: &str, data: &[u8]) -> Result<(), StorageError> {
        let mut file = match root.create_file(tmp) {
            // The folder is missing: the first write under it.
            Err(fatfs::Error::NotFound) => {
                Self::create_dirs(root, path)?;
                root.create_file(tmp).map_err(error)?
            }
            other => other.map_err(error)?,
        };
        file.truncate().map_err(error)?;
        file.write_all(data).map_err(error)?;
        file.flush().map_err(error)
    }
}

impl Storage for SdStorage<'_> {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        let mut books = Vec::new();
        Self::walk(&self.fs()?.root_dir(), "", MAX_DEPTH, is_book, kinda_ui::library::MAX_BOOKS, &mut books).map_err(error)?;
        books.sort();
        Ok(books)
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        let mut fonts = Vec::new();
        match self.fs()?.root_dir().open_dir(rel(FONT_DIR)) {
            Ok(dir) => Self::walk(&dir, FONT_DIR, 1, is_font, usize::MAX, &mut fonts).map_err(error)?,
            Err(fatfs::Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        fonts.sort();
        Ok(fonts)
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        let mut files = Vec::new();
        match self.fs()?.root_dir().open_dir(rel(dir)) {
            Ok(d) => Self::walk(&d, dir, 0, keep, max, &mut files).map_err(error)?,
            Err(fatfs::Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        files.sort();
        Ok(files)
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        match self.fs()?.root_dir().open_dir(rel(dir)) {
            Ok(d) => {
                for entry in d.iter() {
                    let entry = entry.map_err(error)?;
                    let name = entry.file_name();
                    if names.len() < max && entry.is_dir() && !name.starts_with('.') {
                        names.push(name);
                    }
                }
            }
            Err(fatfs::Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        names.sort();
        Ok(names)
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        let mut file = self.open(path)?;
        file.seek(SeekFrom::End(0)).map_err(error)
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        let mut file = self.open(path)?;
        file.seek(SeekFrom::Start(offset)).map_err(error)?;
        let mut n = 0;
        while n < buf.len() {
            match file.read(&mut buf[n..]).map_err(error)? {
                0 => break,
                m => n += m,
            }
        }
        Ok(n)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        let fs = self.fs()?;
        let root = fs.root_dir();
        let path = rel(path);
        let tmp = format!("{path}.tmp");
        let flush = || fs.flush().map_err(error);

        // A `.tmp` from a write cut short: alone, it's the newest copy, so
        // put it in place before it gets overwritten; next to the file, the
        // file is complete and the copy can go.
        let has_file = root.open_file(path).is_ok();
        if root.open_file(&tmp).is_ok() {
            if has_file {
                root.remove(&tmp).map_err(error)?;
            } else {
                root.rename(&tmp, &root, path).map_err(error)?;
            }
            flush()?;
        }

        if let Err(e) = Self::write_tmp(&root, path, &tmp, data) {
            // Don't leave a partial copy for a read to find.
            match root.remove(&tmp) {
                Ok(()) | Err(fatfs::Error::NotFound) => {}
                Err(rm) => log::warn!("sd: removing {tmp} after a failed write: {rm:?}"),
            }
            #[expect(clippy::let_underscore_must_use, reason = "error() logs it; the write's error is returned")]
            let _ = flush();
            return Err(e);
        }
        flush()?;
        match root.remove(path) {
            Ok(()) | Err(fatfs::Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        flush()?;
        root.rename(&tmp, &root, path).map_err(error)?;
        flush()
    }

    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        let root = self.fs()?.root_dir();
        let path = rel(path);
        if at == 0 {
            return Self::write_tmp(&root, path, path, data);
        }
        let mut file = root.open_file(path).map_err(error)?;
        // Past the end it would stop there, and the file would be wrong.
        if file.seek(SeekFrom::End(0)).map_err(error)? != at {
            log::error!("sd: a file isn't as long as what was written to it");
            return Err(StorageError::Io);
        }
        file.write_all(data).map_err(error)?;
        file.flush().map_err(error)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        if !fits_fat(to) {
            log::error!("sd: a name the card can't take");
            return Err(StorageError::Io);
        }
        let fs = self.fs()?;
        let root = fs.root_dir();
        // All of the file first, then its new name.
        fs.flush().map_err(error)?;
        let to = rel(to);
        Self::create_dirs(&root, to)?;
        // Never over another: what follows would delete it.
        match root.open_file(to) {
            Err(fatfs::Error::NotFound) => {}
            Ok(_) => return Err(StorageError::Io),
            Err(e) => return Err(error(e)),
        }
        // `rename` takes the old name away before it makes the new one. If the
        // folder has to grow for that and the card is full, the file is lost
        // and its space with it. So the new name is made once beforehand: if
        // that works, the folder has room.
        root.create_file(to).map(drop).map_err(error)?;
        root.remove(to).map_err(error)?;
        root.rename(rel(from), &root, to).map_err(error)?;
        fs.flush().map_err(error)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        let fs = self.fs()?;
        match fs.root_dir().remove(rel(path)) {
            Ok(()) | Err(fatfs::Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        fs.flush().map_err(error)
    }

    fn close(&mut self) {
        if let Some(fs) = self.fs.take() {
            // Unmounting drops the disk, which flushes and waits for the card.
            if let Err(e) = fs.unmount() {
                log::error!("sd: unmount failed ({e:?})");
            }
        }
    }
}

#[cfg(feature = "remote")]
impl SdStorage<'_> {
    /// Deletes the folder at `path` with everything in it. A missing one is
    /// fine.
    pub fn delete_folder(&mut self, path: &str) -> Result<(), StorageError> {
        let fs = self.fs()?;
        let root = fs.root_dir();
        let dir = match root.open_dir(rel(path)) {
            Ok(dir) => dir,
            Err(fatfs::Error::NotFound) => return Ok(()),
            Err(e) => return Err(error(e)),
        };
        Self::empty(&dir, MAX_DEPTH).map_err(error)?;
        drop(dir);
        root.remove(rel(path)).map_err(error)?;
        fs.flush().map_err(error)
    }

    /// Deletes what's in `dir`, at most `depth` folders down.
    fn empty(dir: &FsDir<'_, '_>, depth: usize) -> Result<(), fatfs::Error<DiskError>> {
        // The names first: deleting while listing would skip some.
        let entries = dir.iter().map(|e| e.map(|e| (e.file_name(), e.is_dir()))).collect::<Result<Vec<_>, _>>()?;
        for (name, is_dir) in entries.into_iter().filter(|(name, _)| name != "." && name != "..") {
            if is_dir && depth > 0 {
                Self::empty(&dir.open_dir(&name)?, depth - 1)?;
            }
            dir.remove(&name)?;
        }
        Ok(())
    }
}
