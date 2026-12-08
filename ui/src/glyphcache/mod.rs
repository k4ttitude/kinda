//! Exercise 4: the glyph cache. **This file is yours.**
//!
//! Keep rasterized glyphs so drawing a page doesn't rasterize every letter
//! again. A page of about 1500 glyphs uses only 100 to 200 different ones,
//! and the next page mostly the same.
//!
//! The text engine (`reader::engine::FontEngine`) calls `get` for every glyph
//! it draws, with the key and a closure that rasterizes the glyph on a miss.
//! It uses the bitmap right away and lets go of it before the next `get`.
//! The cache holds at most `budget` bytes, counted with `Bitmap::cost`, and
//! evicts the least recently used glyphs to stay under it. The types are in
//! `io.rs`; what "done" means is in `tests.rs`. Run them with
//! `cargo test -p kinda-ui glyphcache -- --ignored` and remove each
//! `#[ignore]` as a test starts passing. When all pass, set `IMPLEMENTED` to
//! `true`: the engine then draws through your cache. Measure it with
//! `cargo run -p kinda-ui --release --example glyph_bench`.
//!
//! You may change everything in this file except the signatures of the pub
//! functions, which the engine and the tests call. `get` returns anything
//! that derefs to a `Bitmap` and may borrow the cache (`'_`): a plain
//! `&Bitmap` and an `Rc<Bitmap>` both fit. Which one you pick, and why the
//! borrow checker cares, is the point of the exercise.

mod io;
#[cfg(test)]
mod tests;

use core::ops::Deref;

pub use io::*;

/// Set to `true` when your cache works. Until then the engine rasterizes
/// every glyph it draws and never calls the cache, which would hit `todo!()`.
pub const IMPLEMENTED: bool = false;

/// Rasterized glyphs by key, within a byte budget.
pub struct GlyphCache {}

impl GlyphCache {
    /// An empty cache that holds at most `budget` bytes of glyphs.
    pub fn new(budget: usize) -> Self {
        let _ = budget;
        todo!("exercise 4: an empty cache")
    }

    /// The glyph for `key`. On a miss, calls `rasterize(key)` once and keeps
    /// the result if it fits the budget, evicting the least recently used
    /// glyphs to make room. A hit counts as a use.
    #[allow(unreachable_code, clippy::diverging_sub_expression, reason = "the todo!() stub; remove this line with the stub")]
    pub fn get(&mut self, key: GlyphKey, rasterize: impl FnOnce(GlyphKey) -> Bitmap) -> impl Deref<Target = Bitmap> + '_ {
        let _ = (key, rasterize);
        let bitmap: &Bitmap = todo!("exercise 4: look up or rasterize");
        bitmap
    }

    /// The bytes the cached glyphs cost, the sum of their `Bitmap::cost`.
    pub fn bytes(&self) -> usize {
        todo!("exercise 4: bytes in use")
    }

    /// How many glyphs are cached.
    pub fn len(&self) -> usize {
        todo!("exercise 4: glyph count")
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops every glyph.
    pub fn clear(&mut self) {
        todo!("exercise 4: clear")
    }
}
