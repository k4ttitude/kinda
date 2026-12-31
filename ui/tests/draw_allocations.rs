//! Drawing text allocates nothing per glyph. The device's heap is a
//! first-fit list in PSRAM: an allocation and a free per glyph cost about
//! 13 ms a page once it holds many free blocks, and the host never shows
//! that as time. So this counts allocations instead.
//!
//! Once the glyph cache (exercise 4) is on, this also asks a cache hit to
//! allocate nothing.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    convert::Infallible,
};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{
    SCREEN_SIZE,
    reader::{
        doc::Face,
        engine::{FontEngine, Hinting, Render, Style, TextEngine},
    },
};

thread_local! {
    /// Allocations on this thread while counting, `None` when not counting.
    static COUNT: Cell<Option<u32>> = const { Cell::new(None) };
}

struct Counting;

// SAFETY: forwards to the system allocator unchanged; only counts calls.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // `try_with`: the thread-local is gone while a thread exits, and
        // nothing counts then.
        if let Ok(()) = COUNT.try_with(|c| c.set(c.get().map(|n| n + 1))) {}
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Counts inked pixels, so the draw can't be skipped.
struct Ink(u32);

impl OriginDimensions for Ink {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for Ink {
    type Color = Gray4;
    type Error = Infallible;
    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        self.0 += pixels.into_iter().count() as u32;
        Ok(())
    }
}

#[test]
fn drawing_a_line_allocates_nothing_per_glyph() {
    // Light and full hinting also take the hinter path.
    for hinting in [Hinting::Off, Hinting::Light, Hinting::Full] {
        let engine = FontEngine::builtin();
        engine.set_render(Render { hinting, ..engine.render() });
        check(&engine);
    }
}

fn check(engine: &FontEngine) {
    let style = Style { face: Face::Regular, size: 32, step: 0, family: 0 };
    let text = "The quick brown fox jumps over the lazy dog, again and again.";
    let mut glyphs = Vec::new();
    engine.shape(style, text, 0, &mut glyphs);
    let draw = |ink: &mut Ink| {
        let mut pen16 = 40 * 16;
        for g in &glyphs {
            let Ok(()) = engine.draw(style, g, pen16, 100, ink);
            pen16 += g.advance16;
        }
        let Ok(()) = engine.flush(ink);
    };
    // The first draw grows the rasterizer's and the band's buffers.
    draw(&mut Ink(0));
    let mut ink = Ink(0);
    COUNT.with(|c| c.set(Some(0)));
    draw(&mut ink);
    let allocations = COUNT.with(|c| c.replace(None)).unwrap_or(0);
    assert!(ink.0 > 1000, "the line drew ink");
    assert_eq!(allocations, 0, "{} glyphs drawn", glyphs.len());
}
