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
        doc::{Block, DocBuilder, Face},
        engine::{FontEngine, Hinting, Render, Style, TextEngine},
        layout::{self, Settings},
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

/// Letter spacing adds no allocation to a page, and no shaping: its words are
/// all cached from the layout.
#[test]
fn a_spaced_page_allocates_no_more_than_a_plain_one() {
    let engine = FontEngine::builtin();
    let draw = |letter_spacing| {
        let settings = Settings { letter_spacing, ..Settings::default() };
        let area = settings.area(SCREEN_SIZE);
        let mut b = DocBuilder::new();
        b.start_block(Block::default());
        // No ligatures, and one line: the same glyphs on it at any spacing.
        b.push_text("It is a truth, Tiếng Việt");
        let doc = b.finish();
        let laid = layout::layout(&doc, &engine, &settings, area.size);
        assert_eq!(laid.lines.len(), 1);
        let Ok(()) = layout::draw_page(&doc, &laid, 0, &engine, &settings, area, &mut Ink(0));
        let shaped = engine.shaped();
        COUNT.with(|c| c.set(Some(0)));
        let Ok(()) = layout::draw_page(&doc, &laid, 0, &engine, &settings, area, &mut Ink(0));
        let allocations = COUNT.with(|c| c.replace(None));
        assert_eq!(engine.shaped(), shaped);
        allocations
    };
    assert_eq!(draw(0), draw(6));
}
