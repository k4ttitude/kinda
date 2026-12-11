//! Tests of how the cache is built, beside the behavior in `tests.rs`: the
//! list of use, the free list, the byte count and the hasher.

extern crate std;

use core::hash::BuildHasher;
use std::{vec, vec::Vec};

use super::*;

fn bitmap(pixels: usize, mark: u8) -> Bitmap {
    Bitmap { width: u16::try_from(pixels).unwrap_or(u16::MAX), height: 1, left: 0, top: 0, coverage: vec![mark; pixels].into_boxed_slice() }
}

fn key(glyph: u16) -> GlyphKey {
    GlyphKey { font: FontId(0), glyph, size: 32 }
}

/// Walks the cache's lists and returns the cached keys, newest first.
/// Panics if the lists, the map and the counts disagree.
fn keys_newest_first(cache: &GlyphCache) -> Vec<GlyphKey> {
    let mut keys = Vec::new();
    let mut bytes = 0;
    let (mut newer, mut index) = (NIL, cache.newest);
    while index != NIL {
        let slot = &cache.slots[index as usize];
        assert_eq!(slot.newer, newer, "slot {index} points back at the wrong slot");
        assert_eq!(cache.map.get(&slot.key), Some(&index), "the map doesn't lead to slot {index}");
        assert!(keys.len() < cache.slots.len(), "the list of use loops");
        keys.push(slot.key);
        bytes += slot.bitmap.cost();
        (newer, index) = (index, slot.older);
    }
    assert_eq!(cache.oldest, newer, "the back of the list");
    assert_eq!(keys.len(), cache.len());
    assert_eq!(bytes, cache.bytes(), "bytes() is the sum of the costs");
    assert!(cache.bytes() <= cache.budget);

    let mut free = 0;
    let mut index = cache.free;
    while index != NIL {
        let slot = &cache.slots[index as usize];
        assert!(slot.bitmap.coverage.is_empty(), "free slot {index} still holds coverage");
        free += 1;
        assert!(free <= cache.slots.len(), "the free list loops");
        index = slot.older;
    }
    assert_eq!(keys.len() + free, cache.slots.len(), "every slot is cached or free");
    keys
}

/// The same cache the slow, obvious way: keys and costs, newest first.
struct Model {
    budget: usize,
    glyphs: Vec<(GlyphKey, usize)>,
}

impl Model {
    fn get(&mut self, key: GlyphKey, cost: usize) {
        if let Some(at) = self.glyphs.iter().position(|&(k, _)| k == key) {
            let hit = self.glyphs.remove(at);
            self.glyphs.insert(0, hit);
            return;
        }
        if cost > self.budget {
            return;
        }
        while self.glyphs.iter().map(|&(_, c)| c).sum::<usize>() + cost > self.budget {
            self.glyphs.pop();
        }
        self.glyphs.insert(0, (key, cost));
    }
}

#[test]
fn matches_a_simple_model_through_hits_misses_and_evictions() {
    const BUDGET: usize = 2000;
    let mut cache = GlyphCache::new(BUDGET);
    let mut model = Model { budget: BUDGET, glyphs: Vec::new() };
    let mut seed = 2026u32;
    let mut most_slots = 0;
    for step in 0..20_000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let glyph = ((seed >> 16) % 60) as u16;
        // Sizes by glyph: empty ones, small ones, and a few over the budget.
        let pixels = match glyph % 10 {
            0 => 0,
            9 => BUDGET,
            n => usize::from(n) * 37,
        };
        let cached = model.glyphs.iter().any(|&(k, _)| k == key(glyph));
        let mut rasterized = false;
        {
            let got = cache.get(key(glyph), |_| {
                rasterized = true;
                bitmap(pixels, glyph as u8)
            });
            assert_eq!(got.coverage.len(), pixels, "step {step}");
            assert!(got.coverage.iter().all(|&c| c == glyph as u8), "step {step}: another glyph's coverage");
        }
        assert_eq!(rasterized, !cached, "step {step}: glyph {glyph}");
        model.get(key(glyph), pixels + ENTRY_OVERHEAD);
        let expected: Vec<GlyphKey> = model.glyphs.iter().map(|&(k, _)| k).collect();
        assert_eq!(keys_newest_first(&cache), expected, "step {step}");
        most_slots = most_slots.max(cache.slots.len());
    }
    // Evicted slots are used again: the slots never outnumber the most
    // glyphs that fit at once.
    assert!(most_slots <= BUDGET / ENTRY_OVERHEAD, "{most_slots} slots");
}

#[test]
fn a_full_cache_reuses_slots_instead_of_growing() {
    let mut cache = GlyphCache::new(3 * (10 + ENTRY_OVERHEAD));
    for glyph in 0..1000 {
        let _ = cache.get(key(glyph), |_| bitmap(10, 0));
    }
    assert_eq!(cache.len(), 3);
    assert_eq!(cache.slots.len(), 3);
    keys_newest_first(&cache);
}

#[test]
fn clear_keeps_the_capacity_and_the_cache_works_after_it() {
    let mut cache = GlyphCache::new(10_000);
    for glyph in 0..50 {
        let _ = cache.get(key(glyph), |_| bitmap(10, 0));
    }
    let (slots, map) = (cache.slots.capacity(), cache.map.capacity());
    cache.clear();
    assert!(keys_newest_first(&cache).is_empty());
    assert_eq!(cache.slots.capacity(), slots);
    assert_eq!(cache.map.capacity(), map);
    for glyph in [5, 6, 5] {
        let _ = cache.get(key(glyph), |_| bitmap(10, 0));
    }
    assert_eq!(keys_newest_first(&cache), [key(5), key(6)]);
}

#[test]
fn a_cache_with_no_budget_keeps_nothing() {
    let mut cache = GlyphCache::new(0);
    for _ in 0..2 {
        let got = cache.get(key(1), |_| bitmap(4, 9));
        assert_eq!(*got.coverage, [9; 4]);
    }
    assert!(cache.is_empty());
    assert!(cache.slots.is_empty());
}

#[test]
fn the_biggest_budget_doesnt_overflow() {
    let mut cache = GlyphCache::new(usize::MAX);
    for glyph in 0..100 {
        let _ = cache.get(key(glyph), |_| bitmap(10, 0));
    }
    assert_eq!(cache.len(), 100);
    assert_eq!(cache.bytes(), 100 * (10 + ENTRY_OVERHEAD));
}

#[test]
fn the_glyph_count_is_limited_too() {
    // Room in bytes for far more empty glyphs than `MAX_GLYPHS`.
    let mut cache = GlyphCache::new(usize::MAX);
    let extra = 100;
    for glyph in 0..(MAX_GLYPHS + extra) as u16 {
        let _ = cache.get(key(glyph), |_| Bitmap::empty());
    }
    assert_eq!(cache.len(), MAX_GLYPHS);
    assert_eq!(cache.slots.len(), MAX_GLYPHS);
    assert_eq!(cache.bytes(), MAX_GLYPHS * ENTRY_OVERHEAD);
    // The first `extra` glyphs went, oldest first.
    let keys = keys_newest_first(&cache);
    assert_eq!(keys.last(), Some(&key(extra as u16)));
    assert_eq!(keys.first(), Some(&key((MAX_GLYPHS + extra - 1) as u16)));
}

#[test]
fn a_hit_on_the_oldest_and_on_a_middle_glyph_moves_it_to_the_front() {
    let mut cache = GlyphCache::new(10_000);
    for glyph in 1..=4 {
        let _ = cache.get(key(glyph), |_| bitmap(10, 0));
    }
    let _ = cache.get(key(1), |_| bitmap(10, 0));
    assert_eq!(keys_newest_first(&cache), [key(1), key(4), key(3), key(2)]);
    let _ = cache.get(key(3), |_| bitmap(10, 0));
    assert_eq!(keys_newest_first(&cache), [key(3), key(1), key(4), key(2)]);
    let _ = cache.get(key(3), |_| bitmap(10, 0));
    assert_eq!(keys_newest_first(&cache), [key(3), key(1), key(4), key(2)]);
}

/// The device's map sees only the low 32 bits of a hash, and takes the
/// bucket from the lowest of them and a tag from the top seven.
#[test]
fn the_low_half_of_the_hash_depends_on_every_field() {
    let hasher = BuildHasherDefault::<KeyHasher>::default();
    // Cut to 32 bits on purpose: that's all the device's map gets.
    let low = |k: GlyphKey| hasher.hash_one(k) as u32;
    let base = GlyphKey { font: FontId(1), glyph: 100, size: 32 };
    assert_ne!(low(base), low(GlyphKey { font: FontId(2), ..base }));
    assert_ne!(low(base), low(GlyphKey { glyph: 101, ..base }));
    assert_ne!(low(base), low(GlyphKey { size: 33, ..base }));

    // A page's worth of glyphs in four fonts spreads over 256 buckets: no
    // bucket gets more than a few times its share (4000 / 256 is about 16).
    let mut buckets = [0u32; 256];
    for font in 0..4 {
        for glyph in 0..1000 {
            let hash = low(GlyphKey { font: FontId(font), glyph, size: 32 });
            buckets[(hash & 0xFF) as usize] += 1;
        }
    }
    let fullest = buckets.iter().copied().max().unwrap_or(0);
    assert!(fullest <= 48, "{fullest} keys in one bucket of 256");
}
