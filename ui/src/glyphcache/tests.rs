//! What "done" means for exercise 4. Claude's file: these tests define the
//! behavior. They are `#[ignore]`d so the workspace stays green; run them with
//! `cargo test -p kinda-ui glyphcache -- --ignored` and remove each
//! `#[ignore]` once its test passes.
//!
//! The rules they check:
//! - A miss calls `rasterize` exactly once; a hit never calls it and gives
//!   the same bitmap back.
//! - Font, glyph and size each make a different key.
//! - `bytes()` is the sum of the cached glyphs' `Bitmap::cost` and never goes
//!   over the budget.
//! - When a new glyph doesn't fit, the least recently used glyphs go first,
//!   only as many as needed. Both inserting and a hit count as a use.
//! - A glyph that alone costs more than the budget is returned but not kept,
//!   and nothing is evicted for it. One that costs exactly the budget is kept.
//! - Glyphs without pixels (spaces) are cached too: they cost
//!   `ENTRY_OVERHEAD`.

extern crate std;

use core::cell::Cell;
use std::vec;

use super::*;

/// A one-row bitmap with `pixels` coverage bytes, so it costs
/// `pixels + ENTRY_OVERHEAD`. Its first byte tells bitmaps apart.
fn bitmap(pixels: usize, mark: u8) -> Bitmap {
    let mut coverage = vec![255; pixels];
    if let Some(first) = coverage.first_mut() {
        *first = mark;
    }
    Bitmap { width: pixels as u16, height: 1, left: 0, top: 0, coverage: coverage.into_boxed_slice() }
}

fn key(glyph: u16) -> GlyphKey {
    GlyphKey { font: FontId(0), glyph, size: 32 }
}

/// Glyphs of 68 pixels cost 100 bytes each.
const PIXELS: usize = 100 - ENTRY_OVERHEAD;

/// Gets `k` and reports whether that called the rasterizer.
fn missed(cache: &mut GlyphCache, k: GlyphKey) -> bool {
    let called = Cell::new(false);
    let _ = cache.get(k, |_| {
        called.set(true);
        bitmap(PIXELS, k.glyph as u8)
    });
    called.get()
}

#[test]
#[ignore]
fn a_new_cache_is_empty() {
    let cache = GlyphCache::new(1000);
    assert_eq!(cache.len(), 0);
    assert_eq!(cache.bytes(), 0);
}

#[test]
#[ignore]
fn a_miss_rasterizes_once_and_a_hit_never() {
    let mut cache = GlyphCache::new(10_000);
    let calls = Cell::new(0);
    for _ in 0..5 {
        let b = cache.get(key(7), |k| {
            calls.set(calls.get() + 1);
            assert_eq!(k, key(7), "rasterize gets the key it's for");
            bitmap(10, 42)
        });
        assert_eq!(b.coverage[0], 42);
        assert_eq!(b.width, 10);
    }
    assert_eq!(calls.get(), 1);
    assert_eq!(cache.len(), 1);
}

#[test]
#[ignore]
fn font_glyph_and_size_are_all_part_of_the_key() {
    let mut cache = GlyphCache::new(10_000);
    let base = key(1);
    let keys = [
        base,
        GlyphKey { glyph: 2, ..base },
        GlyphKey { size: 33, ..base },
        GlyphKey { font: FontId(1), ..base },
    ];
    for (i, &k) in keys.iter().enumerate() {
        let b = cache.get(k, |_| bitmap(10, i as u8));
        assert_eq!(b.coverage[0], i as u8, "key {k:?} got another key's bitmap");
    }
    assert_eq!(cache.len(), 4);
    for (i, &k) in keys.iter().enumerate() {
        let b = cache.get(k, |_| panic!("{k:?} should be cached"));
        assert_eq!(b.coverage[0], i as u8);
    }
}

#[test]
#[ignore]
fn bytes_add_up_and_stay_under_the_budget() {
    let mut cache = GlyphCache::new(1050);
    let mut expected = 0;
    for g in 0..10 {
        let pixels = 10 * g as usize;
        let _ = cache.get(key(g), |_| bitmap(pixels, 0));
        expected += pixels + ENTRY_OVERHEAD;
        assert_eq!(cache.bytes(), expected, "after glyph {g}");
    }
    // 10 glyphs cost 450 + 320 = 770. Keep going past the budget.
    for g in 10..100 {
        let _ = cache.get(key(g), |_| bitmap(PIXELS, 0));
        assert!(cache.bytes() <= 1050, "{} bytes after glyph {g}", cache.bytes());
    }
    assert!(cache.bytes() > 1050 - 100, "evicting more than needed: {} bytes", cache.bytes());
}

#[test]
#[ignore]
fn evicts_the_least_recently_used() {
    // Room for exactly three glyphs.
    let mut cache = GlyphCache::new(300);
    for g in [1, 2, 3] {
        assert!(missed(&mut cache, key(g)));
    }
    // Use 1 again: now 2 is the oldest.
    assert!(!missed(&mut cache, key(1)));
    assert!(missed(&mut cache, key(4)));
    assert_eq!(cache.len(), 3);
    assert!(!missed(&mut cache, key(1)), "1 was used recently and must stay");
    assert!(!missed(&mut cache, key(3)));
    assert!(!missed(&mut cache, key(4)));
    assert!(missed(&mut cache, key(2)), "2 was the least recently used");
    // Bringing 2 back evicted 1, the oldest at that point.
    assert!(missed(&mut cache, key(1)));
}

#[test]
#[ignore]
fn evicts_as_many_as_a_big_glyph_needs() {
    let mut cache = GlyphCache::new(500);
    for g in 1..=5 {
        let _ = cache.get(key(g), |_| bitmap(PIXELS, 0));
    }
    // 250 bytes: the three oldest (1, 2, 3) make room.
    let _ = cache.get(key(9), |_| bitmap(250 - ENTRY_OVERHEAD, 0));
    assert_eq!(cache.len(), 3);
    assert_eq!(cache.bytes(), 450);
    assert!(!missed(&mut cache, key(4)));
    assert!(!missed(&mut cache, key(5)));
}

#[test]
#[ignore]
fn a_glyph_bigger_than_the_budget_is_returned_but_not_kept() {
    let mut cache = GlyphCache::new(300);
    for g in [1, 2] {
        let _ = cache.get(key(g), |_| bitmap(PIXELS, 0));
    }
    let b = cache.get(key(9), |_| bitmap(1000, 77));
    assert_eq!(b.coverage.len(), 1000);
    assert_eq!(b.coverage[0], 77);
    drop(b);
    assert_eq!(cache.len(), 2, "nothing evicted for a glyph that can't fit");
    assert_eq!(cache.bytes(), 200);
    assert!(missed(&mut cache, key(9)), "too big to keep");
    assert!(!missed(&mut cache, key(1)));
}

#[test]
#[ignore]
fn a_glyph_that_fills_the_budget_is_kept() {
    let mut cache = GlyphCache::new(300);
    for g in [1, 2] {
        let _ = cache.get(key(g), |_| bitmap(PIXELS, 0));
    }
    // Exactly the budget: everything else goes, and it stays.
    let _ = cache.get(key(9), |_| bitmap(300 - ENTRY_OVERHEAD, 0));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.bytes(), 300);
    assert!(!missed(&mut cache, key(9)));
}

#[test]
#[ignore]
fn empty_glyphs_are_cached() {
    let mut cache = GlyphCache::new(1000);
    let calls = Cell::new(0);
    for _ in 0..3 {
        let b = cache.get(key(3), |_| {
            calls.set(calls.get() + 1);
            Bitmap::empty()
        });
        assert_eq!(b.coverage.len(), 0);
    }
    assert_eq!(calls.get(), 1);
    assert_eq!(cache.bytes(), ENTRY_OVERHEAD);
}

#[test]
#[ignore]
fn clear_drops_everything() {
    let mut cache = GlyphCache::new(1000);
    for g in 0..5 {
        let _ = cache.get(key(g), |_| bitmap(10, 0));
    }
    cache.clear();
    assert_eq!(cache.len(), 0);
    assert_eq!(cache.bytes(), 0);
    assert!(missed(&mut cache, key(0)));
}

#[test]
#[ignore]
fn a_page_rasterizes_each_glyph_once() {
    // 1500 glyphs drawn from 150 distinct ones, with room for all.
    let mut cache = GlyphCache::new(1 << 20);
    let calls = Cell::new(0);
    let mut seed = 12345u32;
    for _ in 0..1500 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let g = ((seed >> 16) % 150) as u16;
        let b = cache.get(key(g), |k| {
            calls.set(calls.get() + 1);
            bitmap(200, k.glyph as u8)
        });
        assert_eq!(b.coverage[0], g as u8);
    }
    assert_eq!(calls.get(), cache.len());
    assert!(cache.len() <= 150);
}
