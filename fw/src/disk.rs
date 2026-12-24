//! The card as one byte-addressed volume for `fatfs`: finds the FAT
//! partition, caches recently used sectors (directory and FAT lookups hit
//! the same few sectors on every file open, since `Storage` opens files by
//! path), and sends large sector-aligned reads straight to the card in
//! multi-block transfers.
//!
//! Writes stay in the cache until `flush`, which writes the changed sectors
//! in card order, neighbours in one transfer, and waits for the card to
//! store them. `fatfs` writes a directory entry
//! field by field, so one small file write touches the same few sectors
//! about 200 times; writing each straight to the card cost 300 ms.
//! `Storage::write` flushes before it returns, so nothing waits in memory
//! when the device can lose power.

use alloc::{boxed::Box, rc::Rc};
use core::cell::RefCell;

use fatfs::{IoBase, IoError, Read, Seek, SeekFrom, Write};

use crate::sd::{BLOCK, Card, SdError};

/// Cached sectors, 64 KiB of PSRAM: a save scans its whole folder several
/// times (`fatfs` checks for name clashes), and `/.kinda/progress` with 500
/// books is about 94 sectors. The tag scan stays cheap at this size.
const CACHE: usize = 128;

#[derive(Debug, Clone, Copy)]
pub enum DiskError {
    Card(SdError),
    /// A read or write past the volume's end.
    OutOfRange,
    UnexpectedEof,
    WriteZero,
}

impl IoError for DiskError {
    fn is_interrupted(&self) -> bool {
        false
    }

    fn new_unexpected_eof_error() -> Self {
        DiskError::UnexpectedEof
    }

    fn new_write_zero_error() -> Self {
        DiskError::WriteZero
    }
}

impl From<SdError> for DiskError {
    fn from(e: SdError) -> Self {
        DiskError::Card(e)
    }
}

/// What the card holds, from its first sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Volume {
    /// A FAT volume starting at this sector.
    Fat { start: u32, sectors: u32 },
    /// exFAT, which Kinda doesn't read (cards over 32 GB come formatted so).
    ExFat,
    /// No partition Kinda knows: GPT, or not formatted.
    Unknown,
}

/// Finds the volume from the first sector (MBR or a partitionless FAT
/// volume) and the volume's own first sector.
pub fn find_volume(card: &mut Card<'_>) -> Result<Volume, SdError> {
    let mut mbr = [0u8; BLOCK];
    card.read(0, &mut mbr)?;
    if mbr[510..512] != [0x55, 0xAA] {
        return Ok(Volume::Unknown);
    }
    if is_fat_boot(&mbr) {
        // Formatted without a partition table ("superfloppy").
        return Ok(Volume::Fat { start: 0, sectors: total_sectors(&mbr) });
    }
    if &mbr[3..11] == b"EXFAT   " {
        return Ok(Volume::ExFat);
    }
    // The first used entry of the partition table.
    for entry in mbr[446..510].as_chunks::<16>().0 {
        let kind = entry[4];
        let start = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
        let sectors = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]);
        match kind {
            0 => continue,
            0xEE => return Ok(Volume::Unknown), // GPT
            _ => {
                let mut boot = [0u8; BLOCK];
                card.read(start, &mut boot)?;
                return Ok(if &boot[3..11] == b"EXFAT   " {
                    Volume::ExFat
                } else if is_fat_boot(&boot) {
                    Volume::Fat { start, sectors }
                } else {
                    Volume::Unknown
                });
            }
        }
    }
    Ok(Volume::Unknown)
}

/// The volume's size from its boot sector: the 16-bit count, or the 32-bit
/// one when that is 0.
fn total_sectors(boot: &[u8; BLOCK]) -> u32 {
    match u16::from_le_bytes([boot[0x13], boot[0x14]]) {
        0 => u32::from_le_bytes([boot[0x20], boot[0x21], boot[0x22], boot[0x23]]),
        n => u32::from(n),
    }
}

/// A FAT boot sector: a jump instruction and a FAT type label.
fn is_fat_boot(s: &[u8; BLOCK]) -> bool {
    matches!(s[0], 0xEB | 0xE9) && (s[54..57] == *b"FAT" || s[82..87] == *b"FAT32")
}

struct Cache {
    /// Absolute card sector of each slot, `u32::MAX` when empty.
    tags: [u32; CACHE],
    /// Changed since read: must reach the card before the slot is reused.
    dirty: [bool; CACHE],
    /// Use counter of each slot, for least-recently-used eviction.
    used: [u32; CACHE],
    clock: u32,
    data: Box<[[u8; BLOCK]; CACHE]>,
}

impl Cache {
    fn find(&mut self, lba: u32) -> Option<usize> {
        let i = self.tags.iter().position(|&t| t == lba)?;
        self.clock += 1;
        self.used[i] = self.clock;
        Some(i)
    }

    /// The slot to reuse: an empty one or the least recently used.
    fn victim(&self) -> usize {
        (0..CACHE).min_by_key(|&i| if self.tags[i] == u32::MAX { 0 } else { self.used[i] }).unwrap_or(0)
    }
}

/// The FAT volume as a seekable byte stream.
pub struct Disk<'d> {
    /// Shared with `SdStorage`, which takes the card back after unmounting:
    /// `fatfs` keeps the disk to itself. Only the disk uses it while mounted,
    /// so a borrow never meets another.
    card: Rc<RefCell<Card<'d>>>,
    start: u32,
    sectors: u32,
    pos: u64,
    cache: Cache,
}

impl<'d> Disk<'d> {
    pub fn new(card: Rc<RefCell<Card<'d>>>, start: u32, sectors: u32) -> Self {
        let cache = Cache {
            tags: [u32::MAX; CACHE],
            dirty: [false; CACHE],
            used: [0; CACHE],
            clock: 0,
            // Straight onto the heap: `Box::new([..])` built the 64 KB array on the stack first.
            data: alloc::vec![[0; BLOCK]; CACHE].into_boxed_slice().try_into().expect("vec! made CACHE sectors"),
        };
        Self { card, start, sectors, pos: 0, cache }
    }

    /// Writes slot `i` to the card if it changed.
    fn clean(&mut self, i: usize) -> Result<(), DiskError> {
        if self.cache.dirty[i] {
            self.card.borrow_mut().write(self.cache.tags[i], &self.cache.data[i])?;
            self.cache.dirty[i] = false;
        }
        Ok(())
    }

    /// The cached sector `lba` (volume-relative), read if needed. `whole`:
    /// the caller overwrites all of it, so the card isn't read.
    fn sector(&mut self, lba: u32, whole: bool) -> Result<usize, DiskError> {
        if lba >= self.sectors {
            return Err(DiskError::OutOfRange);
        }
        let abs = self.start + lba;
        if let Some(i) = self.cache.find(abs) {
            return Ok(i);
        }
        let i = self.cache.victim();
        self.clean(i)?;
        self.cache.tags[i] = u32::MAX;
        if !whole {
            self.card.borrow_mut().read(abs, &mut self.cache.data[i])?;
        }
        self.cache.clock += 1;
        self.cache.used[i] = self.cache.clock;
        self.cache.tags[i] = abs;
        Ok(i)
    }

    /// Forgets cached sectors in `start..start + count` (absolute) after the
    /// card was written there directly.
    fn drop_range(&mut self, start: u32, count: u32) {
        for i in 0..CACHE {
            if (start..start + count).contains(&self.cache.tags[i]) {
                self.cache.tags[i] = u32::MAX;
                self.cache.dirty[i] = false;
            }
        }
    }

    /// Writes changed sectors in `start..start + count` (absolute) before
    /// the card is read there directly.
    fn clean_range(&mut self, start: u32, count: u32) -> Result<(), DiskError> {
        for i in 0..CACHE {
            if (start..start + count).contains(&self.cache.tags[i]) {
                self.clean(i)?;
            }
        }
        Ok(())
    }
}

impl IoBase for Disk<'_> {
    type Error = DiskError;
}

impl Read for Disk<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, DiskError> {
        let lba = (self.pos / BLOCK as u64) as u32;
        let offset = (self.pos % BLOCK as u64) as usize;
        let n = if offset == 0 && buf.len() >= 2 * BLOCK {
            // Whole sectors straight from the card, around the cache, which
            // keeps directory and FAT sectors. Changed cached sectors there
            // go to the card first.
            let blocks = (buf.len() / BLOCK).min((self.sectors.saturating_sub(lba)) as usize);
            if blocks == 0 {
                return Ok(0); // the volume's end
            }
            self.clean_range(self.start + lba, blocks as u32)?;
            let n = blocks * BLOCK;
            self.card.borrow_mut().read(self.start + lba, &mut buf[..n])?;
            n
        } else {
            let i = self.sector(lba, false)?;
            let n = buf.len().min(BLOCK - offset);
            buf[..n].copy_from_slice(&self.cache.data[i][offset..offset + n]);
            n
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for Disk<'_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, DiskError> {
        let lba = (self.pos / BLOCK as u64) as u32;
        let offset = (self.pos % BLOCK as u64) as usize;
        let n = if offset == 0 && buf.len() >= 2 * BLOCK {
            // Whole sectors straight to the card in one transfer (a new
            // folder's zeroed cluster, a large file). Cached copies there are
            // now stale: drop them, changed or not.
            let blocks = (buf.len() / BLOCK).min((self.sectors.saturating_sub(lba)) as usize);
            if blocks == 0 {
                return Err(DiskError::OutOfRange);
            }
            let n = blocks * BLOCK;
            self.card.borrow_mut().write(self.start + lba, &buf[..n])?;
            self.drop_range(self.start + lba, blocks as u32);
            n
        } else {
            let n = buf.len().min(BLOCK - offset);
            let i = self.sector(lba, offset == 0 && n == BLOCK)?;
            self.cache.data[i][offset..offset + n].copy_from_slice(&buf[..n]);
            self.cache.dirty[i] = true;
            n
        };
        self.pos += n as u64;
        Ok(n)
    }

    /// Writes every changed sector in card order, each run of neighbouring
    /// sectors in one transfer, then waits until the card has stored them.
    fn flush(&mut self) -> Result<(), DiskError> {
        let mut order: alloc::vec::Vec<usize> = (0..CACHE).filter(|&i| self.cache.dirty[i]).collect();
        if order.is_empty() {
            return Ok(());
        }
        order.sort_unstable_by_key(|&i| self.cache.tags[i]);
        let mut run: alloc::vec::Vec<u8> = alloc::vec::Vec::with_capacity(order.len() * BLOCK);
        let mut k = 0;
        while k < order.len() {
            let first = self.cache.tags[order[k]];
            let mut end = k;
            run.clear();
            while end < order.len() && self.cache.tags[order[end]] == first + (end - k) as u32 {
                run.extend_from_slice(&self.cache.data[order[end]]);
                end += 1;
            }
            self.card.borrow_mut().write(first, &run)?;
            k = end;
        }
        self.card.borrow_mut().wait_stored()?;
        // Only now: after an error the next flush writes them all again.
        for i in order {
            self.cache.dirty[i] = false;
        }
        Ok(())
    }
}

impl Drop for Disk<'_> {
    /// On unmount (power-off): store what's left and let the card finish
    /// programming before power goes.
    fn drop(&mut self) {
        if let Err(e) = self.flush() {
            log::error!("sd: last flush failed ({e:?})");
        }
    }
}

impl Seek for Disk<'_> {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, DiskError> {
        let end = u64::from(self.sectors) * BLOCK as u64;
        let new = match pos {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => end.checked_add_signed(d),
        };
        self.pos = new.filter(|&p| p <= end).ok_or(DiskError::OutOfRange)?;
        Ok(self.pos)
    }
}

