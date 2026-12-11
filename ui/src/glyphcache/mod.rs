//! The glyph cache: rasterized glyphs kept between draws, so a page doesn't
//! rasterize every letter again. A page of about 1500 glyphs uses only 100
//! to 200 different ones, and the next page mostly the same.
//!
//! The text engine (`reader::engine::FontEngine`) calls `get` for every glyph
//! it draws, with the key and a closure that rasterizes the glyph on a miss.
//! It uses the bitmap right away and lets go of it before the next `get`.
//! The cache holds at most `budget` bytes, counted with `Bitmap::cost`, and
//! evicts the least recently used glyphs to stay under it. It also holds at
//! most `MAX_GLYPHS` glyphs, evicting the same way. The types are in
//! `io.rs`. The behavior is pinned down in `tests.rs` (run those with
//! `cargo test -p kinda-ui glyphcache -- --ignored`) and `lru_tests.rs`.
//! Measure it with `cargo run -p kinda-ui --release --example glyph_bench`.
//!
//! How it's built:
//! - The glyphs live in `slots`, one `Vec`. Each slot also holds the index
//!   of the glyph used just after it and just before it, so the slots form a
//!   list in order of use without `Rc` or `unsafe`. A hit moves its slot to
//!   the front by rewriting a few of those indices, and eviction takes the
//!   slot at the back. Both are O(1).
//! - `map` finds a key's slot index. Its hasher is one multiply, because the
//!   whole key is 48 bits.
//! - An evicted slot goes on a free list and the next miss takes it, so a
//!   full cache stops growing `slots`.
//! - A hit allocates nothing and copies no coverage. A miss allocates what
//!   the rasterizer's bitmap needs, and now and then a bigger `slots` or
//!   `map`.
//!
//! What it uses beyond `bytes()`: `ENTRY_OVERHEAD` (32 bytes) stands for a
//! glyph's slot, which is 32 bytes on the device (32-bit). The map adds 13
//! bytes a bucket and keeps up to twice as many buckets as glyphs, `slots`
//! may have grown to twice its length, and the heap adds a header to every
//! coverage allocation. A font of thousands of glyphs without pixels would
//! make that most of the cache, so `MAX_GLYPHS` limits the count as well:
//! at 8192 glyphs `slots` is 256 KB and the map about 210 KB.

mod io;
#[cfg(test)]
mod lru_tests;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;
use core::{
    hash::{BuildHasherDefault, Hasher},
    mem,
    ops::Deref,
};

use hashbrown::HashMap;

pub use io::*;

/// `true`: the engine draws through the cache. With `false` it rasterizes
/// every glyph it draws and never builds one.
pub const IMPLEMENTED: bool = true;

/// The most glyphs the cache keeps, whatever the byte budget. A page uses
/// 100 to 200, and a long book in four faces a few thousand. At the limit
/// the least recently used glyph goes, as when the bytes run out.
const MAX_GLYPHS: usize = 8192;

/// "No slot": the end of a list.
const NIL: u32 = u32::MAX;

/// A cached glyph and its place in the list of use.
struct Slot {
    key: GlyphKey,
    /// The coverage. A free slot holds `Bitmap::empty()`, which owns no heap.
    bitmap: Bitmap,
    /// The slot used more recently than this one, or `NIL` at the front.
    newer: u32,
    /// The slot used less recently, or `NIL` at the back. In a free slot,
    /// the next free slot.
    older: u32,
}

/// Hashes a `GlyphKey`: its three `u16` fields packed into one word, then
/// one multiply. The key is 48 bits, so packing loses nothing. It holds up
/// to four `u16` fields: a fifth would shift the first out of the hash, and
/// a field of another width would go through the slower `write`.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    /// Not used by `GlyphKey`, whose fields all go through `write_u16`.
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(byte);
        }
    }

    fn write_u16(&mut self, value: u16) {
        self.0 = (self.0 << 16) | u64::from(value);
    }

    fn finish(&self) -> u64 {
        // 2^64 / the golden ratio: an odd number whose multiples spread out.
        const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;
        let hash = self.0.wrapping_mul(SPREAD);
        // The device's map keeps only the low 32 bits. The low half of a
        // product depends on the low half of the key alone (glyph and size),
        // so fold the high half in: it depends on the font too.
        hash ^ (hash >> 32)
    }
}

/// What `get` returns: the glyph, borrowed from the cache or owned.
///
/// A glyph bigger than the whole budget is returned but not kept, so
/// something has to own it. The other choice was a spare slot in the cache
/// and a plain `&Bitmap`, but then a glyph of megabytes would stay allocated
/// until the next one replaced it. Owned here, it's freed when the engine
/// drops the guard, right after drawing it.
enum Fetched<'a> {
    Cached(&'a Bitmap),
    Uncached(Bitmap),
}

impl Deref for Fetched<'_> {
    type Target = Bitmap;

    fn deref(&self) -> &Bitmap {
        match self {
            Fetched::Cached(bitmap) => bitmap,
            Fetched::Uncached(bitmap) => bitmap,
        }
    }
}

/// Rasterized glyphs by key, within a byte budget.
pub struct GlyphCache {
    /// The most bytes the cached glyphs may cost.
    budget: usize,
    /// What they cost now: never more than `budget`.
    bytes: usize,
    /// Each cached key's index in `slots`.
    map: HashMap<GlyphKey, u32, BuildHasherDefault<KeyHasher>>,
    /// Cached glyphs and free slots: at most `MAX_GLYPHS` long.
    slots: Vec<Slot>,
    /// The most recently used slot, or `NIL` when the cache is empty.
    newest: u32,
    /// The least recently used slot, the next to evict, or `NIL`.
    oldest: u32,
    /// The first free slot, or `NIL`.
    free: u32,
}

impl GlyphCache {
    /// An empty cache that holds at most `budget` bytes of glyphs.
    #[must_use]
    pub fn new(budget: usize) -> Self {
        Self { budget, bytes: 0, map: HashMap::default(), slots: Vec::new(), newest: NIL, oldest: NIL, free: NIL }
    }

    /// The glyph for `key`. On a miss, calls `rasterize(key)` once and keeps
    /// the result if it fits the budget, evicting the least recently used
    /// glyphs to make room. A hit counts as a use.
    pub fn get(&mut self, key: GlyphKey, rasterize: impl FnOnce(GlyphKey) -> Bitmap) -> impl Deref<Target = Bitmap> + '_ {
        // The index is copied out of the map before anything else borrows
        // `self`. Returning a `&Bitmap` straight from the lookup would keep
        // the cache borrowed on the miss path too, where it has to change.
        let index = match self.map.get(&key) {
            Some(&index) => {
                self.touch(index);
                index
            }
            None => match self.insert(key, rasterize(key)) {
                Ok(index) => index,
                Err(bitmap) => return Fetched::Uncached(bitmap),
            },
        };
        match self.slots.get(index as usize) {
            Some(slot) => Fetched::Cached(&slot.bitmap),
            // Can't happen: `map` and `insert` only give indices of slots
            // that hold a glyph (`lru_tests` checks this after every call).
            // A glyph that draws nothing beats a panic on a page turn.
            None => {
                debug_assert!(false, "slot {index} of a cached glyph is missing");
                Fetched::Uncached(Bitmap::empty())
            }
        }
    }

    /// The bytes the cached glyphs cost, the sum of their `Bitmap::cost`.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many glyphs are cached.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops every glyph and frees their coverage. `map` and `slots` keep
    /// their capacity, at most what `MAX_GLYPHS` glyphs need.
    pub fn clear(&mut self) {
        self.map.clear();
        self.slots.clear();
        self.bytes = 0;
        self.newest = NIL;
        self.oldest = NIL;
        self.free = NIL;
    }

    /// Keeps `bitmap` as the most recently used glyph and returns its slot,
    /// evicting from the back until it fits. Gives the bitmap back if it
    /// can't be kept, with nothing evicted.
    fn insert(&mut self, key: GlyphKey, bitmap: Bitmap) -> Result<u32, Bitmap> {
        let cost = bitmap.cost();
        if cost > self.budget {
            return Err(bitmap);
        }
        // Compared as `cost > budget - bytes` because `bytes + cost` could
        // overflow. `bytes <= budget` always, so the difference is exact.
        while cost > self.budget.saturating_sub(self.bytes) || self.map.len() >= MAX_GLYPHS {
            if !self.evict_oldest() {
                debug_assert!(false, "nothing to evict with {} bytes counted", self.bytes);
                break;
            }
        }
        let index = if self.free == NIL {
            // `NIL` is never a slot's index. `MAX_GLYPHS` keeps `slots` far
            // shorter, so this never gives up.
            let Some(index) = u32::try_from(self.slots.len()).ok().filter(|&index| index != NIL) else {
                return Err(bitmap);
            };
            self.slots.push(Slot { key, bitmap, newer: NIL, older: NIL });
            index
        } else {
            let index = self.free;
            let Some(slot) = self.slots.get_mut(index as usize) else {
                debug_assert!(false, "free slot {index} is missing");
                return Err(bitmap);
            };
            self.free = slot.older;
            *slot = Slot { key, bitmap, newer: NIL, older: NIL };
            index
        };
        self.map.insert(key, index);
        self.bytes = self.bytes.saturating_add(cost);
        self.push_newest(index);
        Ok(index)
    }

    /// Counts a use of the glyph in slot `index`: moves it to the front.
    fn touch(&mut self, index: u32) {
        // A doubled letter ("ll", "ee") hits the newest glyph again.
        if index != self.newest {
            self.unlink(index);
            self.push_newest(index);
        }
    }

    /// Drops the least recently used glyph. `false` if there is none.
    fn evict_oldest(&mut self) -> bool {
        let index = self.oldest;
        self.unlink(index);
        let Some(slot) = self.slots.get_mut(index as usize) else {
            return false;
        };
        // Frees the coverage now, not when the slot is used again.
        let bitmap = mem::replace(&mut slot.bitmap, Bitmap::empty());
        slot.older = self.free;
        self.free = index;
        self.map.remove(&slot.key);
        self.bytes = self.bytes.saturating_sub(bitmap.cost());
        true
    }

    /// Takes slot `index` out of the list of use, joining its neighbors.
    fn unlink(&mut self, index: u32) {
        let Some(slot) = self.slots.get(index as usize) else {
            debug_assert!(index == NIL, "slot {index} to unlink is missing");
            return;
        };
        let (newer, older) = (slot.newer, slot.older);
        // `get_mut(NIL)` is `None`: `slots` never gets that long.
        match self.slots.get_mut(newer as usize) {
            Some(neighbor) => neighbor.older = older,
            None => self.newest = older,
        }
        match self.slots.get_mut(older as usize) {
            Some(neighbor) => neighbor.newer = newer,
            None => self.oldest = newer,
        }
    }

    /// Puts slot `index`, which is in no list, at the front of the list of
    /// use.
    fn push_newest(&mut self, index: u32) {
        let second = self.newest;
        let Some(slot) = self.slots.get_mut(index as usize) else {
            debug_assert!(false, "slot {index} to put in front is missing");
            return;
        };
        slot.newer = NIL;
        slot.older = second;
        match self.slots.get_mut(second as usize) {
            Some(neighbor) => neighbor.newer = index,
            None => self.oldest = index,
        }
        self.newest = index;
    }
}
