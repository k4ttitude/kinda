//! The text engine: turns a run of text into positioned glyphs and draws
//! them. Layout and pagination only see this trait.
//!
//! Layout shapes whole runs to break lines, and drawing shapes each line's
//! part of a run again. So an engine must give the same advances for a
//! substring that starts and ends at a space as it gave inside the run.
//! Shaping with kerning and marks keeps that: nothing joins across a space.
//!
//! `FontEngine` is the one Kinda uses: a family of runtime fonts
//! (`crate::fonts`), shaped with `rustybuzz` and drawn anti-aliased,
//! through the glyph cache (`crate::glyphcache`).

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec,
    vec::Vec,
};
use core::cell::{Cell, RefCell};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use rustybuzz::{Direction, Feature, Script, ShapePlan, UnicodeBuffer, ttf_parser::Tag};
use serde::{Deserialize, Serialize};
use skrifa::outline::HintingInstance;

use super::doc::Face;
use crate::{
    fonts::{
        self, Family, Font, FontError,
        raster::{self, Coverage, Job, Rasterizer, Synthetic},
    },
    gfx,
    glyphcache::{self, FontId, GlyphCache, GlyphKey},
    storage::Storage,
};

/// What to shape a run with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub face: Face,
    /// The body size in px.
    pub size: u32,
    /// Steps above the body size, for headings (0: body).
    pub step: u8,
    /// The book's embedded font family (`doc::Run::family`), or 0 for the
    /// reader's font. A family the engine hasn't loaded draws as 0.
    pub family: u8,
}

/// One shaped glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// The engine's glyph id.
    pub id: u16,
    /// Pen advance in 1/16 px.
    pub advance16: i32,
    /// Byte offset in the document's text of the character it comes from.
    pub cluster: u32,
    /// Where to draw it relative to the pen, 1/16 px, up and right
    /// (mark placement in shaped text).
    pub x_offset16: i16,
    pub y_offset16: i16,
    /// The font family that draws it: the style's, or 0 when the style's
    /// family lacks a letter of the word, so the reader's font drew the
    /// word.
    pub family: u8,
}

/// Vertical metrics of a style, in px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub ascent: i32,
    pub descent: i32,
    /// The size the engine draws at, which may differ from the asked size.
    pub size: u32,
}

pub trait TextEngine {
    fn metrics(&self, style: Style) -> Metrics;

    /// Appends the glyphs of `text`, which starts at byte `base` of the
    /// document, to `out`. Characters with no glyph (soft hyphens, line
    /// breaks) still get one, with advance 0 and id `NONE`, so every
    /// character has a cluster. A ligature or a mark joins its characters
    /// into one cluster, but never a space, a hyphen or a dash. A space
    /// (U+0020) takes the font's plain space advance: kerning with spaces is
    /// ignored, so words shape alike wherever they stand.
    fn shape(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>);

    /// `shape` for letters that get space between them (`spacing::add`):
    /// without the optional ligatures, so the "fi" in a spaced word doesn't
    /// stay joined. Kerning stays.
    fn shape_apart(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>);

    /// The glyph for a hyphen added at a line break.
    fn hyphen(&self, style: Style) -> Glyph;

    /// Draws `glyph` with the pen at `x16` (1/16 px) on baseline `y`. An
    /// engine may hold a line's glyphs back until `flush`. Ink stays within
    /// twice `metrics(style).size` above the baseline and once below:
    /// `layout::draw_page` skips lines that can't reach a clipped target.
    fn draw<D: DrawTarget<Color = Gray4>>(&self, style: Style, glyph: &Glyph, x16: i32, y: i32, target: &mut D) -> Result<(), D::Error>;

    /// Draws whatever `draw` held back. Call it after each line.
    fn flush<D: DrawTarget<Color = Gray4>>(&self, target: &mut D) -> Result<(), D::Error> {
        let _ = target;
        Ok(())
    }
}

/// Id of a glyph that draws nothing.
pub const NONE: u16 = u16::MAX;

/// The reader's body sizes in px (the typography panel's range).
pub const SIZES: core::ops::RangeInclusive<u32> = 24..=64;

/// Heading sizes, in eighths of the body size, by `Style::step`.
const STEP_EIGHTHS: [u32; 3] = [8, 9, 10];

/// Bytes of glyphs the cache may hold: a page at 64 px in four faces is
/// about 1 MB of coverage, and the heap is PSRAM.
pub const CACHE_BUDGET: usize = 2 << 20;

/// Bytes of shaped words the word cache may hold before it starts over:
/// about 14,000 word forms ("word," and "word." count twice) in PSRAM.
const WORDS_BUDGET: usize = if cfg!(test) { 64 << 10 } else { 2 << 20 };

/// What a cached word costs besides its text and glyphs: its tree node share
/// and two allocation headers.
const WORD_OVERHEAD: usize = 112;

/// Longer words are shaped each time rather than cached: they're rare, and a
/// text without spaces would otherwise fill the cache with one entry.
const MAX_CACHED_WORD: usize = 48;

/// Coverage at or above this (of 255) inks a pixel
/// when drawing black and white, the same cut the baked M2 fonts used for
/// thin serifs.
const THRESHOLD: f32 = 96.0;

/// Characters shaping draws as an invisible space (default ignorables):
/// they get `NONE` so drawing skips them.
const IGNORABLE: [char; 7] = ['\u{AD}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}', '\u{34F}'];

/// How glyph outlines are hinted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hinting {
    /// The font's own shapes: edges fall anywhere in a pixel.
    Off,
    /// Vertical only: heights and horizontal stems snap (dpReader). Vertical
    /// stems keep their fractions, so the two strokes of an "n" get different
    /// gray edges and look uneven.
    Light,
    /// Light, and each letter is moved by up to half a pixel and stretched by
    /// up to 7%, as one piece, so that its upright stems start on whole pixels: sharp
    /// stems, with curves, joins and weights as designed.
    #[default]
    Full,
}

/// How text turns into ink: the typography panel's anti-aliasing, text
/// darkness, weight and hinting. Edges use many grays (dpReader's way,
/// which I preferred on the panel to CrossPoint's 4 tones on 2026-12-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Render {
    /// Smooth letter edges with grays (true), or draw text in black
    /// and white only, cut at `THRESHOLD`. A `bool` like the other
    /// typography toggles (`Settings::hyphenate`, `book_fonts`): it is an
    /// on/off switch with nothing else to say, and both values are valid
    /// with any darkness.
    pub antialias: bool,
    /// Text darkness, `DARKNESS` (0 to 100 %). Coverage `c` becomes ink
    /// `1 - (1 - c)^k`, with `k = 1 + darkness / 50`, so from 1 (0%,
    /// coverage as is) to 3 (100%): edges darken, solid stems and paper
    /// stay. 50% is `k = 2`, dpReader's "text contrast" curve. The default
    /// is 0%: more makes diagonal and round letters heavier than upright
    /// ones, and the weight doesn't. It only
    /// shows while `antialias` is on, and is kept while it's off, so
    /// turning anti-aliasing back on brings the same look back.
    pub darkness: u8,
    /// Stroke weight change in 1/16 px (`WEIGHTS`).
    pub weight16: i8,
    pub hinting: Hinting,
}

impl Default for Render {
    fn default() -> Self {
        Self { antialias: true, darkness: 0, weight16: 0, hinting: Hinting::Full }
    }
}

/// The text darkness range, in %.
pub const DARKNESS: core::ops::RangeInclusive<u8> = 0..=100;
/// One step of the text darkness, in %.
pub const DARKNESS_STEP: u8 = 10;
/// The weight range, in 1/16 px: from 1 px thinner to 2 px heavier.
pub const WEIGHTS: core::ops::RangeInclusive<i8> = -16..=32;

impl Render {
    /// Clamped to the ranges: a saved value is outside data, and a hand
    /// edit can hold any number. A darkness between two steps goes to the
    /// nearest, as the other hand-edited settings do, so the stepper only
    /// ever shows its own steps.
    #[must_use]
    pub fn clamped(self) -> Self {
        let in_range = self.darkness.clamp(*DARKNESS.start(), *DARKNESS.end());
        // At most 100 + 5: fits a `u8`. Both ends are on the grid.
        let darkness = (in_range + DARKNESS_STEP / 2) / DARKNESS_STEP * DARKNESS_STEP;
        Self { darkness, weight16: self.weight16.clamp(*WEIGHTS.start(), *WEIGHTS.end()), ..self }
    }

    /// The darkness the letter edges draw with: `None` while anti-aliasing
    /// is off, since text is then black and white and has no gray edges.
    fn edge_darkness(self) -> Option<u8> {
        self.antialias.then_some(self.darkness)
    }
}

/// Luma for each coverage value (255 is ink, 0 paper): one of the grays
/// after the darkness curve, or with no `darkness` (anti-aliasing off)
/// thresholded to black and white. Darkness only changes grays, so
/// black-and-white text keeps its weight.
fn luma_table(darkness: Option<u8>) -> [u8; 256] {
    let Some(darkness) = darkness else {
        // `c` is a table index, 0 to 255: exact as an `f32`.
        return core::array::from_fn(|c| if c as f32 >= THRESHOLD { 0 } else { 15 });
    };
    let k = 1.0 + f32::from(darkness.clamp(*DARKNESS.start(), *DARKNESS.end())) / 50.0;
    core::array::from_fn(|c| {
        let ink = 100.0 * (1.0 - libm::powf(1.0 - c as f32 / 255.0, k));
        // Within 0 to 100, so the cast fits.
        gfx::luma_showing(libm::roundf(ink) as u8)
    })
}

/// One of the four faces: a loaded font, or another face drawn instead.
#[derive(Clone, Copy)]
struct Slot {
    /// Index into `FontEngine::fonts`, or past its end into the book's
    /// fonts (`FontEngine::with_font`).
    font: usize,
    synthetic: Synthetic,
}

impl Slot {
    /// The cache's font id: the font and how it's drawn, so two faces that
    /// fall back to the same font share their glyphs.
    fn id(&self) -> FontId {
        FontId(self.font as u16 * 4 + u16::from(self.synthetic.oblique) + 2 * u16::from(self.synthetic.bold))
    }
}

/// One line's coverage, added up glyph by glyph and drawn in one go, so
/// overlapping glyphs (marks, kerned pairs, italic overhangs) add their ink
/// instead of the later one's light edge overwriting the earlier one's ink.
#[derive(Default)]
struct Band {
    /// `width * rows` coverage, zero outside `dirty`.
    coverage: Vec<u8>,
    width: usize,
    rows: usize,
    /// The screen row of the band's first row, and the line's baseline, while
    /// a line is open.
    top: i32,
    baseline: Option<i32>,
    /// What was drawn: (x0, y0, x1, y1) in band coordinates, ends exclusive.
    dirty: Option<(usize, usize, usize, usize)>,
}

impl Band {
    /// Opens a line on `baseline` for glyphs of `px` on a screen `width` wide:
    /// two sizes above the baseline (stacked Vietnamese marks) and one below.
    fn open(&mut self, baseline: i32, px: u32, width: usize) {
        let rows = 3 * px as usize;
        if self.coverage.len() < width * rows {
            self.coverage.resize(width * rows, 0);
        }
        self.width = width;
        self.rows = rows;
        self.top = baseline - 2 * px as i32;
        self.baseline = Some(baseline);
    }

    /// Adds `b`, its pen at `x16` (1/16 px) on the line's baseline shifted
    /// down by `dy`, at the nearest whole pixel.
    /// Pixels outside the band are dropped.
    fn add(&mut self, b: Coverage<'_>, x16: i32, dy: i32) {
        let Some(baseline) = self.baseline else { return };
        let w = usize::from(b.width);
        if w == 0 {
            return;
        }
        let left = (x16 + i32::from(b.left) + 8).div_euclid(16);
        let top = baseline + dy - i32::from(b.top) - self.top;
        let x0 = left.clamp(0, self.width as i32) as usize;
        let x1 = (left + w as i32).clamp(0, self.width as i32) as usize;
        let y0 = top.clamp(0, self.rows as i32) as usize;
        let y1 = (top + i32::from(b.height)).clamp(0, self.rows as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let skip = (x0 as i32 - left) as usize;
        for y in y0..y1 {
            let src = &b.coverage[(y as i32 - top) as usize * w + skip..][..x1 - x0];
            let dst = &mut self.coverage[y * self.width + x0..][..x1 - x0];
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = d.saturating_add(s);
            }
        }
        self.dirty = Some(match self.dirty {
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            None => (x0, y0, x1, y1),
        });
    }

    /// Draws what was added through `luma`, clears it and closes the line.
    fn flush<D: DrawTarget<Color = Gray4>>(&mut self, luma: &[u8; 256], target: &mut D) -> Result<(), D::Error> {
        self.baseline = None;
        let Some((x0, y0, x1, y1)) = self.dirty.take() else { return Ok(()) };
        let (width, top) = (self.width, self.top);
        let coverage = &self.coverage;
        let pixels = (y0..y1).flat_map(move |y| {
            let row = &coverage[y * width + x0..y * width + x1];
            row.iter().enumerate().filter_map(move |(i, &c)| {
                let l = luma[usize::from(c)];
                (l < 15).then(|| Pixel(Point::new((x0 + i) as i32, top + y as i32), Gray4::new(l)))
            })
        });
        let result = target.draw_iter(pixels);
        for y in y0..y1 {
            self.coverage[y * width + x0..y * width + x1].fill(0);
        }
        result
    }
}

/// Whether shaping joins letters into the ligatures a font offers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ligatures {
    Joined,
    /// `liga` and `clig` off, which CSS turns off for spaced letters too. The
    /// ones a script can't do without (`rlig`, `ccmp`) stay.
    Apart,
}

/// What's drawn for `c` in a font that lacks it. Many fonts have only the
/// plain hyphen, and books use the other two inside words ("well\u{2010}known").
const fn stand_in(c: char) -> char {
    match c {
        '\u{2010}' | '\u{2011}' => '-',
        _ => '?',
    }
}

/// What a word was shaped in: its font family, face and pixel size, and
/// whether with ligatures. Not the letter spacing: that comes after.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    family: u8,
    face: Face,
    px: u16,
    ligatures: Ligatures,
}

/// One shaped word, its clusters relative to the word's start.
struct Word {
    look: Look,
    text: Box<str>,
    glyphs: Box<[Glyph]>,
}

/// Shaped words by a hash of (family, face, ligatures, size, text). Shaping costs about 30 µs a
/// character on the device and a chapter repeats most of its words, so
/// layout shapes each distinct word once. Drawing a page shapes its lines
/// again, which then costs only lookups.
#[derive(Default)]
struct Words {
    map: BTreeMap<u64, Word>,
    bytes: usize,
}

impl Words {
    fn key(look: Look, text: &str) -> u64 {
        // FNV-1a.
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        let [lo, hi] = look.px.to_le_bytes();
        // Four faces: the top bit is free.
        let face = look.face as u8 | u8::from(look.ligatures == Ligatures::Apart) << 7;
        for b in [look.family, face, lo, hi].into_iter().chain(text.bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
        h
    }

    fn get(&self, look: Look, text: &str) -> Option<&[Glyph]> {
        self.map.get(&Self::key(look, text)).filter(|w| w.look == look && &*w.text == text).map(|w| &*w.glyphs)
    }

    fn cost(word: &Word) -> usize {
        word.text.len() + word.glyphs.len() * core::mem::size_of::<Glyph>() + WORD_OVERHEAD
    }

    /// Adds `word`. The budget is checked at the start of each `shape`
    /// call, never here, so a call's own words stay until it's done.
    fn insert(&mut self, word: Word) {
        self.bytes += Self::cost(&word);
        if let Some(old) = self.map.insert(Self::key(word.look, &word.text), word) {
            self.bytes -= Self::cost(&old);
        }
    }

    /// Appends the glyphs of `text` if every word in it is cached; returns
    /// whether it did (on `false`, `out` holds a partial run to cut off).
    fn emit(&self, look: Look, text: &str, base: u32, space: Glyph, out: &mut Vec<Glyph>) -> bool {
        let mut start = 0;
        for (i, piece) in text.split(' ').enumerate() {
            if i > 0 {
                out.push(Glyph { cluster: base + start as u32 - 1, ..space });
            }
            if !piece.is_empty() {
                let Some(glyphs) = self.get(look, piece) else { return false };
                let at = base + start as u32;
                out.extend(glyphs.iter().map(|g| Glyph { cluster: g.cluster + at, ..*g }));
            }
            start += piece.len() + 1;
        }
        true
    }
}

/// Whether `word` can be shaped in a batch of other words: Latin script
/// only (Vietnamese included), and not starting with a combining mark,
/// which would attach to the batch's joining space. Other words are shaped
/// on their own, so a word's shaping never depends on its neighbours.
fn batchable(word: &str) -> bool {
    let mark = |c: u32| matches!(c, 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F);
    let latin = |c: u32| matches!(c, 0x21..=0x7E | 0xA0..=0x24F | 0x300..=0x36F | 0x1E00..=0x1EFF | 0x2000..=0x206F | 0x20A0..=0x20CF);
    word.chars().next().is_some_and(|c| !mark(c as u32)) && word.chars().all(|c| latin(c as u32))
}

/// One embedded face of a book, loaded (`FontEngine::set_book`).
pub struct BookFace {
    /// Its family, from 1 (`Style::family`).
    pub family: u8,
    pub face: Face,
    pub font: Font,
}

/// Glyph id 0, which a font draws as an empty box: a character it lacks.
const NOTDEF: u16 = 0;

/// The open book's embedded families (`FontEngine::set_book`).
#[derive(Default)]
struct BookFonts {
    /// Their fonts; `Slot::font` counts them after the reader's.
    fonts: Vec<Font>,
    /// Each family's faces, family 1 first; `None` for a family with no
    /// face that loaded, which draws as the reader's.
    slots: Vec<Option<[Slot; 4]>>,
}

/// A font family shaped with `rustybuzz` and drawn anti-aliased, plus the
/// open book's embedded families when Book fonts is on.
///
/// The reader's family takes the per-glyph path with plain fields, as it
/// did before book fonts. The book's sit behind a `RefCell` reached only
/// from `#[cold]` functions. On the device the code runs from flash through
/// a cache: when round 1 of M6 sent every glyph through `RefCell` borrows,
/// the per-glyph functions grew by about 400 bytes each and page draws got
/// about 140 ms slower (2026-12-10). The borrows alone can't cost that much.
/// A sampling profiler on the device (2026-12-11) found part of it in the
/// heap allocator instead (see `Rasterizer`); the rest is not yet named.
/// Keep this path small anyway.
pub struct FontEngine {
    /// The family it was loaded from, to load it again.
    family: Family,
    /// The reader's family's fonts.
    fonts: Vec<Font>,
    /// Its four faces.
    slots: [Slot; 4],
    /// The book's. Only `set_book` changes them, never while a draw or
    /// shape borrows them.
    book: RefCell<BookFonts>,
    /// Counts `set_book` calls, so a reader clears only the fonts it set.
    book_token: Cell<u32>,
    raster: RefCell<Rasterizer>,
    /// Rasterized glyphs, if `glyphcache::IMPLEMENTED`.
    cache: RefCell<Option<GlyphCache>>,
    /// Reused between `shape` calls.
    buffer: Cell<Option<UnicodeBuffer>>,
    /// Shape plans by (font, script, ligatures): building one costs about a
    /// sixth of shaping a line.
    plans: RefCell<Vec<(usize, Script, Ligatures, ShapePlan)>>,
    words: RefCell<Words>,
    band: RefCell<Band>,
    /// Inside `in_black_and_white`: draw black and white whatever `render`
    /// says.
    plain: Cell<bool>,
    render: Cell<Render>,
    /// `luma_table` for black and white, then for `render` (the same table
    /// twice while its anti-aliasing is off).
    lumas: RefCell<[[u8; 256]; 2]>,
    /// Hinters by (font, px), for `render.hinting`. Making one costs more
    /// than a glyph, so they're kept; a few sizes at most are in use.
    /// `None` remembers a font the hinter refused, so it isn't retried per
    /// glyph.
    hinters: RefCell<Vec<(usize, u16, Option<HintingInstance>)>>,
    /// Glyphs rasterized so far, for the benchmark.
    rasterized: Cell<u32>,
    /// `rustybuzz` calls so far (about 1.3 ms each on the device), for the
    /// benchmark.
    shaped: Cell<u32>,
}

impl FontEngine {
    /// Built-in Literata, which needs no card.
    pub fn builtin() -> Self {
        Self::load(&mut crate::storage::NoCard, &Family::builtin()).expect("the built-in fonts parse")
    }

    /// Loads `family`'s faces from the card, within `fonts::FAMILY_BUDGET`
    /// bytes in all. Fails if its regular face doesn't load; another face
    /// that fails falls back like a missing one.
    pub fn load(storage: &mut impl Storage, family: &Family) -> Result<Self, FontError> {
        let mut fonts: Vec<Font> = Vec::new();
        let mut loaded: Vec<&fonts::Source> = Vec::new();
        let mut index = [None; 4];
        let mut budget = fonts::FAMILY_BUDGET;
        for (i, source) in family.faces.iter().enumerate() {
            let Some(source) = source else { continue };
            // A file named for two faces loads once.
            if let Some(j) = loaded.iter().position(|&s| s == source) {
                index[i] = Some(j);
                continue;
            }
            match Font::load(storage, source, budget) {
                Ok(font) => {
                    budget -= font.heap_bytes() as u64;
                    index[i] = Some(fonts.len());
                    fonts.push(font);
                    loaded.push(source);
                }
                Err(e) if i == Face::Regular.index() => return Err(e),
                Err(_) => {}
            }
        }
        let have = index.map(|i| i.is_some());
        let slots = [Face::Regular, Face::Italic, Face::Bold, Face::BoldItalic].map(|face| {
            let (with, synthetic) = fonts::fallback(have, face);
            Slot { font: index[with.index()].unwrap_or(0), synthetic }
        });
        Ok(Self {
            family: family.clone(),
            fonts,
            slots,
            book: RefCell::new(BookFonts::default()),
            book_token: Cell::new(0),
            raster: RefCell::new(Rasterizer::default()),
            cache: RefCell::new(glyphcache::IMPLEMENTED.then(|| GlyphCache::new(CACHE_BUDGET))),
            buffer: Cell::new(None),
            plans: RefCell::new(Vec::new()),
            words: RefCell::new(Words::default()),
            band: RefCell::new(Band::default()),
            plain: Cell::new(false),
            render: Cell::new(Render::default()),
            lumas: RefCell::new([luma_table(None), luma_table(Render::default().edge_darkness())]),
            hinters: RefCell::new(Vec::new()),
            rasterized: Cell::new(0),
            shaped: Cell::new(0),
        })
    }

    /// The family's name.
    pub fn family(&self) -> &str {
        &self.family.name
    }

    /// The family it was loaded from.
    pub fn source(&self) -> &Family {
        &self.family
    }

    /// Runs `draw` with text in black and white whatever the Anti-aliasing
    /// setting, for the typography previews that update the panel the fast
    /// way, which shows no grays. A closure and not a flag to set and reset,
    /// so no caller can leave the engine in black and white.
    pub fn in_black_and_white<T>(&self, draw: impl FnOnce() -> T) -> T {
        let was = self.plain.replace(true);
        let out = draw();
        self.plain.set(was);
        out
    }

    /// Draws with `render`. Anti-aliasing and darkness apply at once
    /// (glyphs are kept as coverage, and these only pick the table that
    /// turns coverage into ink); a hinting or weight change drops the glyphs
    /// made under the old one.
    pub fn set_render(&self, render: Render) {
        let render = render.clamped();
        let old = self.render.replace(render);
        if old == render {
            return;
        }
        if old.edge_darkness() != render.edge_darkness() {
            let [_, set] = &mut *self.lumas.borrow_mut();
            *set = luma_table(render.edge_darkness());
        }
        if old.hinting != render.hinting {
            self.hinters.borrow_mut().clear();
        }
        if (old.hinting, old.weight16) != (render.hinting, render.weight16) {
            self.reset_cache();
        }
    }

    /// Empties the glyph cache. It keeps its tables, so the next page
    /// doesn't grow them again glyph by glyph.
    fn reset_cache(&self) {
        if let Some(cache) = self.cache.borrow_mut().as_mut() {
            cache.clear();
        }
    }

    pub fn render(&self) -> Render {
        self.render.get()
    }

    /// Makes sure `hinters` has one for `font` at `px`, if hinting is on.
    /// Returns its index, or `None` to draw unhinted.
    fn hinter(&self, font: usize, px: u16) -> Option<usize> {
        if self.render.get().hinting == Hinting::Off {
            return None;
        }
        let mut hinters = self.hinters.borrow_mut();
        if let Some(i) = hinters.iter().position(|(f, p, _)| (*f, *p) == (font, px)) {
            return hinters[i].2.is_some().then_some(i);
        }
        let hinter = self.with_font(font, |f| f.hinter(px));
        // Body and heading sizes of a few faces; more means old sizes.
        if hinters.len() >= 16 {
            hinters.clear();
        }
        let ok = hinter.is_some();
        hinters.push((font, px, hinter));
        ok.then_some(hinters.len() - 1)
    }

    /// Draws without the glyph cache from here on, so `rasterized` counts
    /// every glyph drawn. For tests that measure how
    /// much of a page a redraw draws.
    #[cfg(test)]
    pub(crate) fn without_glyph_cache(&self) {
        *self.cache.borrow_mut() = None;
    }

    /// Glyphs rasterized since the engine was made. With the glyph cache,
    /// that's the cache's misses, not the glyphs drawn.
    pub fn rasterized(&self) -> u32 {
        self.rasterized.get()
    }

    /// `rustybuzz` shaping calls since the engine was made.
    pub fn shaped(&self) -> u32 {
        self.shaped.get()
    }

    /// The heap the loaded fonts take, in bytes, the book's included.
    pub fn heap_bytes(&self) -> usize {
        self.fonts.iter().map(Font::heap_bytes).sum::<usize>() + self.book_bytes()
    }

    /// The heap the book's fonts take, in bytes.
    pub fn book_bytes(&self) -> usize {
        self.book.borrow().fonts.iter().map(Font::heap_bytes).sum()
    }

    /// Calls `f` with font `font` (`Slot::font`). The reader's own fonts
    /// take the short path; the book's are out of line.
    #[inline]
    fn with_font<R>(&self, font: usize, f: impl FnOnce(&Font) -> R) -> R {
        match self.fonts.get(font) {
            Some(own) => f(own),
            None => self.with_book_font(font - self.fonts.len(), f),
        }
    }

    #[cold]
    #[inline(never)]
    fn with_book_font<R>(&self, font: usize, f: impl FnOnce(&Font) -> R) -> R {
        let book = self.book.borrow();
        debug_assert!(font < book.fonts.len(), "a slot names a font set_book pushed");
        // The reader's regular face (`load` fails without it) stands in
        // should a slot ever name another.
        f(book.fonts.get(font).unwrap_or(&self.fonts[0]))
    }

    /// Uses a book's embedded faces for `Style::family` 1 and up, replacing
    /// any book's before. A family without a face that loaded draws in the
    /// reader's font; a face a family lacks falls back within it as the
    /// reader's family does (`fonts::fallback`). Returns a token for
    /// `clear_book`.
    pub fn set_book(&self, faces: Vec<BookFace>) -> u32 {
        let mut book = self.book.borrow_mut();
        let user = self.fonts.len();
        let BookFonts { fonts, slots } = &mut *book;
        let changed = !fonts.is_empty() || !slots.is_empty() || !faces.is_empty();
        fonts.clear();
        slots.clear();
        // `fonts` indices of each family's faces, family 1 first.
        let families = faces.iter().map(|f| usize::from(f.family)).max().unwrap_or(0);
        let mut index: Vec<[Option<usize>; 4]> = vec![[None; 4]; families];
        for f in faces {
            let Some(family) = usize::from(f.family).checked_sub(1).and_then(|i| index.get_mut(i)) else { continue };
            let at = &mut family[f.face.index()];
            if at.is_none() {
                *at = Some(user + fonts.len());
                fonts.push(f.font);
            }
        }
        for mut family in index {
            let Some(first) = family.iter().flatten().next().copied() else {
                slots.push(None);
                continue;
            };
            // A family without a regular face (a bold display face) draws
            // regular text in the face it has.
            family[0] = family[0].or(Some(first));
            let have = family.map(|i| i.is_some());
            slots.push(Some([Face::Regular, Face::Italic, Face::Bold, Face::BoldItalic].map(|face| {
                let (with, synthetic) = fonts::fallback(have, face);
                Slot { font: family[with.index()].unwrap_or(first), synthetic }
            })));
        }
        drop(book);
        if changed {
            // What was made with the old book's fonts goes with them.
            let mut words = self.words.borrow_mut();
            words.map.retain(|_, w| w.look.family == 0);
            words.bytes = words.map.values().map(Words::cost).sum();
            self.plans.borrow_mut().retain(|(f, ..)| *f < user);
            self.hinters.borrow_mut().retain(|(f, _, _)| *f < user);
            self.reset_cache();
        }
        let token = self.book_token.get().wrapping_add(1);
        self.book_token.set(token);
        token
    }

    /// Drops the book fonts `set_book` returned `token` for, unless another
    /// book's have replaced them since.
    pub fn clear_book(&self, token: u32) {
        if self.has_book(token) {
            self.set_book(Vec::new());
        }
    }

    /// Whether the book fonts `set_book` returned `token` for are still in.
    pub fn has_book(&self, token: u32) -> bool {
        self.book_token.get() == token
    }

    /// The family to draw `family` with (0 when the engine hasn't loaded
    /// it) and its slot for `face`.
    #[inline]
    fn slot(&self, family: u8, face: Face) -> (u8, Slot) {
        if family == 0 { (0, self.slots[face.index()]) } else { self.book_slot(family, face) }
    }

    #[cold]
    #[inline(never)]
    fn book_slot(&self, family: u8, face: Face) -> (u8, Slot) {
        let book = usize::from(family).checked_sub(1).and_then(|i| self.book.borrow().slots.get(i).copied().flatten());
        match book {
            Some(faces) => (family, faces[face.index()]),
            None => (0, self.slots[face.index()]),
        }
    }

    /// The pixel size of `style`, headings included.
    fn px(style: Style) -> u32 {
        let body = style.size.clamp(*SIZES.start(), *SIZES.end());
        let eighths = STEP_EIGHTHS[usize::from(style.step).min(STEP_EIGHTHS.len() - 1)];
        (body * eighths + 4) / 8
    }

    /// What a made-up bold adds to each advance, 1/16 px.
    fn bold16(slot: &Slot, px: u32) -> i32 {
        if slot.synthetic.bold { (px as f32 * raster::EMBOLDEN * 16.0) as i32 } else { 0 }
    }

    /// Font units to 1/16 px at `px`, rounded.
    fn to16(units: i32, px: u32, upem: i32) -> i32 {
        let n = i64::from(units) * i64::from(px) * 16;
        let d = i64::from(upem);
        (if n >= 0 { (n + d / 2) / d } else { (n - d / 2) / d }) as i32
    }

    /// The glyph for `c` alone in family `font`, or the reader's font's if
    /// the family lacks it.
    fn glyph_for(&self, family: u8, face: Face, c: char, px: u32) -> Glyph {
        let (family, slot) = self.slot(family, face);
        let found = self.with_font(slot.font, |font| {
            let shaper = font.face();
            shaper.glyph_index(c).map(|id| (id.0, Self::to16(shaper.glyph_hor_advance(id).map_or(0, i32::from), px, shaper.units_per_em())))
        });
        match found {
            Some((id, advance16)) => Glyph { id, advance16: advance16 + Self::bold16(&slot, px), cluster: 0, x_offset16: 0, y_offset16: 0, family },
            None if family != 0 => self.glyph_for(0, face, c, px),
            None => Glyph { id: NONE, advance16: 0, cluster: 0, x_offset16: 0, y_offset16: 0, family },
        }
    }
}

impl TextEngine for FontEngine {
    fn metrics(&self, style: Style) -> Metrics {
        let (_, slot) = self.slot(style.family, style.face);
        let px = Self::px(style);
        self.with_font(slot.font, |font| {
            let face = font.face();
            let upem = face.units_per_em();
            let ascent = (Self::to16(i32::from(face.ascender()), px, upem) + 8).div_euclid(16);
            let descent = (Self::to16(-i32::from(face.descender()), px, upem) + 8).div_euclid(16);
            Metrics { ascent, descent, size: px }
        })
    }

    fn shape(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>) {
        self.shape_words(style, Ligatures::Joined, text, base, out);
    }

    fn shape_apart(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>) {
        self.shape_words(style, Ligatures::Apart, text, base, out);
    }

    fn hyphen(&self, style: Style) -> Glyph {
        self.glyph_for(style.family, style.face, '-', Self::px(style))
    }

    fn draw<D: DrawTarget<Color = Gray4>>(&self, style: Style, glyph: &Glyph, x16: i32, y: i32, target: &mut D) -> Result<(), D::Error> {
        if glyph.id == NONE {
            return Ok(());
        }
        let px = Self::px(style);
        let mut band = self.band.borrow_mut();
        // A glyph on another line closes the open one first.
        if band.baseline.is_some_and(|b| b != y) {
            band.flush(&self.lumas.borrow()[usize::from(!self.plain.get())], target)?;
        }
        if band.baseline.is_none() {
            band.open(y, px, target.bounding_box().size.width as usize);
        }
        // The bitmap's left edge joins in before the rounding: under full
        // hinting it isn't on a whole pixel.
        let x16 = x16 + i32::from(glyph.x_offset16);
        let dy = -(i32::from(glyph.y_offset16) + 8).div_euclid(16);
        let (_, slot) = self.slot(glyph.family, style.face);
        let key = GlyphKey { font: slot.id(), glyph: glyph.id, size: px as u16 };
        match self.cache.borrow_mut().as_mut() {
            Some(cache) => {
                let bitmap = cache.get(key, |k| self.rasterize(slot, k, |c| c.to_bitmap()));
                band.add(Coverage::from(&*bitmap), x16, dy);
            }
            // No cache: straight from the rasterizer's buffer, so a glyph
            // allocates nothing (see `Rasterizer`).
            None => self.rasterize(slot, key, |c| band.add(c, x16, dy)),
        }
        Ok(())
    }

    fn flush<D: DrawTarget<Color = Gray4>>(&self, target: &mut D) -> Result<(), D::Error> {
        self.band.borrow_mut().flush(&self.lumas.borrow()[usize::from(!self.plain.get())], target)
    }
}

impl FontEngine {
    /// Rasterizes `key` in `slot` and hands it to `f`, borrowed from the
    /// rasterizer's buffer.
    fn rasterize<R>(&self, slot: Slot, key: GlyphKey, f: impl FnOnce(Coverage<'_>) -> R) -> R {
        self.rasterized.set(self.rasterized.get().wrapping_add(1));
        let at = self.hinter(slot.font, key.size);
        let hinters = self.hinters.borrow();
        let render = self.render.get();
        let job = Job {
            glyph: key.glyph,
            size: key.size,
            hint: at.and_then(|i| hinters[i].2.as_ref()),
            fit_stems: render.hinting == Hinting::Full,
            synthetic: slot.synthetic,
            weight16: render.weight16,
        };
        self.with_font(slot.font, |font| f(self.raster.borrow_mut().render(font.outlines(), &job)))
    }

    /// `TextEngine::shape`, with or without ligatures, through the word cache.
    fn shape_words(&self, style: Style, ligatures: Ligatures, text: &str, base: u32, out: &mut Vec<Glyph>) {
        // A family the engine hasn't loaded shapes, and caches, as the
        // reader's font.
        let style = Style { family: self.slot(style.family, style.face).0, ..style };
        let (family, face, px) = (style.family, style.face, Self::px(style) as u16);
        let look = Look { family, face, px, ligatures };
        let mut words = self.words.borrow_mut();
        if words.bytes > WORDS_BUDGET {
            *words = Words::default();
        }
        let space = self.glyph_for(family, face, ' ', u32::from(px));
        out.reserve(text.len());
        // Words between spaces shape on their own (nothing joins across a
        // space, see the trait), so each distinct word is shaped once. Most
        // calls find every word cached.
        let first = out.len();
        if words.emit(look, text, base, space, out) {
            return;
        }
        out.truncate(first);
        // Each rustybuzz call costs about 1.3 ms on the device whatever its
        // length, so the missing Latin words are shaped together in one run,
        // with the script fixed so the result doesn't depend on the batch,
        // and split at their spaces.
        let mut batch = String::new();
        let mut spans: Vec<(&str, usize)> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for piece in text.split(' ') {
            if piece.is_empty()
                || piece.len() > MAX_CACHED_WORD
                || !seen.insert(piece)
                || words.get(look, piece).is_some()
            {
                continue;
            }
            if batchable(piece) {
                if !batch.is_empty() {
                    batch.push(' ');
                }
                spans.push((piece, batch.len()));
                batch.push_str(piece);
            } else {
                let mut glyphs = Vec::new();
                self.shape_word((style, ligatures), piece, 0, None, &mut glyphs);
                words.insert(Word { look, text: piece.into(), glyphs: glyphs.into_boxed_slice() });
            }
        }
        if !batch.is_empty() {
            let mut shaped = Vec::with_capacity(batch.len());
            self.shape_run_in((style, ligatures), &batch, 0, Some(rustybuzz::script::LATIN), &mut shaped);
            let mut rest = &shaped[..];
            for &(piece, a) in &spans {
                // Skip the joining space, then take the word's glyphs.
                rest = &rest[rest.iter().take_while(|g| (g.cluster as usize) < a).count()..];
                let n = rest.iter().take_while(|g| (g.cluster as usize) < a + piece.len()).count();
                let glyphs: Box<[Glyph]> = if rest[..n].iter().any(|g| g.id == NOTDEF) {
                    // A letter the book's font lacks: the word in the reader's.
                    let mut glyphs = Vec::new();
                    self.shape_run_in((Style { family: 0, ..style }, ligatures), piece, 0, None, &mut glyphs);
                    glyphs.into_boxed_slice()
                } else {
                    rest[..n].iter().map(|g| Glyph { cluster: g.cluster - a as u32, ..*g }).collect()
                };
                rest = &rest[n..];
                words.insert(Word { look, text: piece.into(), glyphs });
            }
        }
        let mut start = 0;
        for (i, piece) in text.split(' ').enumerate() {
            if i > 0 {
                out.push(Glyph { cluster: base + start as u32 - 1, ..space });
            }
            if !piece.is_empty() {
                let at = base + start as u32;
                match words.get(look, piece) {
                    Some(glyphs) => out.extend(glyphs.iter().map(|g| Glyph { cluster: g.cluster + at, ..*g })),
                    // Too long to cache: shaped each time.
                    None => self.shape_word((style, ligatures), piece, at, None, out),
                }
            }
            start += piece.len() + 1;
        }
    }

    /// `shape_run_in`, but in the reader's font if the book's font lacks a
    /// letter of `text`, so the word draws whole in one font.
    fn shape_word(&self, (style, ligatures): (Style, Ligatures), text: &str, base: u32, script: Option<Script>, out: &mut Vec<Glyph>) {
        let from = out.len();
        self.shape_run_in((style, ligatures), text, base, script, out);
        if out.iter().skip(from).any(|g| g.id == NOTDEF) {
            out.truncate(from);
            self.shape_run_in((Style { family: 0, ..style }, ligatures), text, base, script, out);
        }
    }

    /// Shapes `text` as one run, without the word cache, in `script` or the
    /// one its first letters suggest. `style.family` must be loaded (`shape`
    /// resolves it). A character the reader's font lacks becomes '?'; one
    /// a book's font lacks keeps id `NOTDEF` for `shape_word` to redo.
    fn shape_run_in(&self, (style, ligatures): (Style, Ligatures), text: &str, base: u32, script: Option<Script>, out: &mut Vec<Glyph>) {
        let (family, slot) = self.slot(style.family, style.face);
        self.with_font(slot.font, |font| {
            let face = font.face();
            let px = Self::px(style);
            let upem = face.units_per_em();
            let bold16 = Self::bold16(&slot, px);
            self.shaped.set(self.shaped.get().wrapping_add(1));
            let mut buffer = self.buffer.take().unwrap_or_default();
            buffer.push_str(text);
            if let Some(script) = script {
                buffer.set_script(script);
            }
            buffer.guess_segment_properties();
            // Kinda lays out left to right only, and layout needs clusters in
            // text order: a run starting with a Hebrew word would come back
            // reversed.
            buffer.set_direction(Direction::LeftToRight);
            let script = buffer.script();
            let shaped = {
                let mut plans = self.plans.borrow_mut();
                let at = match plans.iter().position(|(f, s, l, _)| (*f, *s, *l) == (slot.font, script, ligatures)) {
                    Some(at) => at,
                    None => {
                        let off = [b"liga", b"clig"].map(|tag| Feature::new(Tag::from_bytes(tag), 0, ..));
                        let features: &[Feature] = match ligatures {
                            Ligatures::Joined => &[],
                            Ligatures::Apart => &off,
                        };
                        plans.push((slot.font, script, ligatures, ShapePlan::new(face, Direction::LeftToRight, Some(script), None, features)));
                        plans.len() - 1
                    }
                };
                rustybuzz::shape_with_plan(face, &plans[at].3, buffer)
            };
            out.reserve(shaped.len());
            for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                let c = text[info.cluster as usize..].chars().next().unwrap_or(' ');
                let cluster = base + info.cluster;
                let glyph = if (c as u32) < 0x20 || c == '\u{7F}' || (pos.x_advance == 0 && IGNORABLE.contains(&c)) {
                    // Line breaks, other controls and invisible characters.
                    Glyph { id: NONE, advance16: 0, cluster, x_offset16: 0, y_offset16: 0, family }
                } else if info.glyph_id == u32::from(NOTDEF) && family == 0 {
                    // Not in the font, whose own stand-in is an empty box.
                    Glyph { cluster, ..self.glyph_for(family, style.face, stand_in(c), px) }
                } else {
                    let offset = |units| Self::to16(units, px, upem).clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                    let advance16 = Self::to16(pos.x_advance, px, upem);
                    Glyph {
                        id: info.glyph_id as u16,
                        // Marks keep advance 0 under a made-up bold.
                        advance16: if advance16 > 0 { advance16 + bold16 } else { advance16 },
                        cluster,
                        x_offset16: offset(pos.x_offset),
                        y_offset16: offset(pos.y_offset),
                        family,
                    }
                };
                out.push(glyph);
            }
            self.buffer.set(Some(shaped.clear()));
        });
    }

    /// `shape_run_in` with ligatures, for tests to compare cached words with.
    #[cfg(test)]
    fn shape_run(&self, style: Style, text: &str, base: u32, script: Option<Script>, out: &mut Vec<Glyph>) {
        self.shape_run_in((style, Ligatures::Joined), text, base, script, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(face: Face, size: u32) -> Style {
        Style { face, size, step: 0, family: 0 }
    }

    fn shape(e: &FontEngine, s: Style, text: &str) -> Vec<Glyph> {
        let mut out = Vec::new();
        e.shape(s, text, 0, &mut out);
        out
    }

    #[test]
    fn any_size_in_range_and_headings_step_up() {
        let e = FontEngine::builtin();
        let body = style(Face::Regular, 31);
        assert_eq!(e.metrics(body).size, 31);
        assert_eq!(e.metrics(Style { step: 1, ..body }).size, 35);
        assert_eq!(e.metrics(Style { step: 9, ..body }).size, 39);
        assert_eq!(e.metrics(style(Face::Regular, 10)).size, 24);
        assert_eq!(e.metrics(style(Face::Regular, 99)).size, 64);
        let m = e.metrics(style(Face::Regular, 32));
        assert!(m.ascent > 20 && m.ascent < 40 && m.descent > 3 && m.descent < 15, "{m:?}");
    }

    #[test]
    fn every_character_gets_a_cluster() {
        let mut out = Vec::new();
        let e = FontEngine::builtin();
        e.shape(style(Face::Italic, 32), "a\u{AD}ệ \n♥\u{200B}", 10, &mut out);
        let clusters: Vec<u32> = out.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, [10, 11, 13, 16, 17, 18, 21]);
        let none = |cluster| Glyph { id: NONE, advance16: 0, cluster, x_offset16: 0, y_offset16: 0, family: 0 };
        // The soft hyphen, the line break and the zero-width space draw nothing.
        assert_eq!(out[1], none(11));
        assert_eq!(out[4], none(17));
        assert_eq!(out[6], none(21));
        // ♥ isn't in Literata: '?' instead.
        assert_eq!(out[5].id, e.glyph_for(0, Face::Italic, '?', 32).id);
        assert!(out[5].advance16 > 0);
    }

    /// A font may lack the typographic hyphens: then they look like '-'.
    #[test]
    fn a_hyphen_the_font_lacks_is_a_plain_one() {
        assert_eq!(['\u{2010}', '\u{2011}', '-', '\u{2665}'].map(stand_in), ['-', '-', '?', '?']);
        // Book Sans has ASCII only. As the reader's font:
        let family = Family { name: String::from("Book Sans"), faces: [Some(fonts::Source::Builtin(include_bytes!("testdata/book-sans.ttf"))), None, None, None] };
        let e = FontEngine::load(&mut crate::storage::NoCard, &family).unwrap();
        let ids = |text| shape(&e, style(Face::Regular, 32), text).iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids("well\u{2010}known"), ids("well-known"));
        assert_eq!(ids("well\u{2011}known"), ids("well-known"));
        assert_eq!(ids("well\u{2665}known"), ids("well?known"));
    }

    #[test]
    fn cached_words_shape_like_the_whole_run() {
        let e = FontEngine::builtin();
        let s = style(Face::Regular, 32);
        let text = "Tiếng Việt  có dấu, the the office offi\u{AD}cial AV. Thể y\u{303}\u{323} quyển \n Supercalifragilisticexpialidocious-and-even-longer-than-that word.";
        let mut whole = Vec::new();
        e.shape_run(s, text, 7, None, &mut whole);
        for pass in 0..2 {
            let mut words = Vec::new();
            e.shape(s, text, 7, &mut words);
            assert_eq!(words, whole, "pass {pass}");
        }
        assert!(e.words.borrow().map.len() > 5);
        // A run bigger than the whole cache still gives every word.
        let many: String = (0..6_000).map(|i| alloc::format!("w{i} ")).collect();
        let mut out = Vec::new();
        e.shape(s, &many, 0, &mut out);
        let mut run = Vec::new();
        e.shape_run(s, &many, 0, None, &mut run);
        assert_eq!(out, run);
        // One call may overshoot the budget; the next starts over.
        assert!(e.words.borrow().bytes > WORDS_BUDGET);
        e.shape(s, "again", 0, &mut Vec::new());
        assert_eq!(e.words.borrow().map.len(), 1, "the cache started over");
        // Another size is another entry, not a wrong hit.
        let mut big = Vec::new();
        e.shape(style(Face::Regular, 48), "the", 0, &mut big);
        assert!(big[0].advance16 > whole.iter().find(|g| g.cluster == 7 + text.find("the").unwrap() as u32).unwrap().advance16);
    }

    #[test]
    fn a_word_shapes_the_same_whatever_came_before() {
        let e = FontEngine::builtin();
        let s = style(Face::Regular, 32);
        let alone = |text: &str| {
            let mut out = Vec::new();
            FontEngine::builtin().shape(s, text, 0, &mut out);
            out
        };
        // A Hebrew word first doesn't make "office" lose its ligature.
        let mut out = Vec::new();
        e.shape(s, "שלום office AV.", 0, &mut out);
        let mut after = Vec::new();
        e.shape(s, "office AV.", 0, &mut after);
        assert_eq!(after, alone("office AV."));
        // A mark right after a space keeps its cluster.
        let mut marked = Vec::new();
        e.shape(s, "ab \u{301}cd", 0, &mut marked);
        for i in [0, 1, 2, 3, 5, 6] {
            assert!(marked.iter().any(|g| g.cluster == i), "byte {i}: {marked:?}");
        }
    }

    #[test]
    fn darkness_darkens_edges_but_keeps_ends() {
        let table = |darkness| luma_table(Some(darkness));
        let (light, mid, dark) = (table(0), table(50), table(100));
        assert_eq!(gfx::INK_PCT[usize::from(light[128])], 56, "0%: the gray nearest to half ink");
        // 50% is dpReader's curve, k = 2: half coverage is 3/4 ink.
        assert_eq!(gfx::INK_PCT[usize::from(mid[128])], 76);
        for t in [&light, &mid, &dark] {
            assert_eq!((t[0], t[255]), (15, 0));
            assert!(t.windows(2).all(|w| w[0] >= w[1]), "more coverage is never lighter");
        }
        assert!((1..255).all(|c| light[c] >= mid[c] && mid[c] >= dark[c]));
        assert!(dark[64] < light[64]);
        // A darkness past the range draws as the darkest.
        assert_eq!(table(250), dark);
        // Anti-aliasing off is only black or white, and cuts where coverage
        // reaches the threshold.
        let off = luma_table(None);
        assert!(off.iter().all(|&l| l == 0 || l == 15));
        assert_eq!((off[0], off[255]), (15, 0));
        assert!(off.windows(2).all(|w| w[0] >= w[1]));
        // Every luma but the three that show as much ink as a darker one.
        let mut used = light.to_vec();
        used.dedup();
        assert_eq!(used.len(), 13);
    }

    #[test]
    fn render_round_trips_and_clamps_what_it_reads() {
        let read = |json: &str| serde_json::from_str::<Render>(json).unwrap();
        // Off keeps its darkness, and both round-trip.
        let off = Render { antialias: false, darkness: 70, ..Render::default() };
        let on = Render { antialias: true, darkness: 30, weight16: -8, hinting: Hinting::Full };
        for render in [off, on] {
            assert_eq!(read(&serde_json::to_string(&render).unwrap()), render);
        }
        assert_eq!(read(r#"{"antialias":false,"darkness":70}"#), off);
        // Missing fields take their defaults.
        assert_eq!(read("{}"), Render::default());
        assert_eq!(read(r#"{"antialias":false}"#), Render { antialias: false, ..Render::default() });
        // A darkness outside the range reads, and `clamped` brings it in.
        assert_eq!(read(r#"{"darkness":250}"#).clamped().darkness, 100);
        // Between two steps: the nearest one. Anti-aliasing is left alone.
        let snapped = |darkness| Render { darkness, ..off }.clamped();
        assert_eq!([37, 34, 95, 4, 5, 50, 0, 100].map(|d| snapped(d).darkness), [40, 30, 100, 0, 10, 50, 0, 100]);
        assert!(!snapped(37).antialias);
        // Garbage is an error, which `progress::lenient` turns into unset.
        for bad in [r#"{"darkness":300}"#, r#"{"darkness":-1}"#, r#"{"darkness":"dark"}"#, r#"{"antialias":"yes"}"#, r#"{"antialias":3}"#, r#"{"antialias":{"On":50}}"#] {
            assert!(serde_json::from_str::<Render>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pixel_shows_as_much_ink_as_it_is_covered() {
        let table = luma_table(Some(0));
        for (c, &luma) in table.iter().enumerate() {
            let (covered, shows) = (c as f32 / 2.55, f32::from(gfx::INK_PCT[usize::from(luma)]));
            // Half the widest gap between two of the panel's grays.
            assert!((covered - shows).abs() <= 8.6, "{covered}% covered shows {shows}%");
        }
        assert_eq!((table[0], table[255]), (15, 0));
        assert!(gfx::INK_PCT.is_sorted_by(|a, b| a >= b));
    }

    #[test]
    fn render_changes_apply() {
        let e = FontEngine::builtin();
        let s = style(Face::Regular, 32);
        let ink = |e: &FontEngine| draw(e, s, "o", 10).0.iter().map(|&(_, l)| 15 - u32::from(l)).sum::<u32>();
        let base = ink(&e);
        e.set_render(Render { darkness: 100, ..e.render() });
        let darker = ink(&e);
        e.set_render(Render { weight16: 16, ..e.render() });
        let heavier = ink(&e);
        assert!(base < darker && darker < heavier, "{base} {darker} {heavier}");
        for hinting in [Hinting::Off, Hinting::Light, Hinting::Full] {
            e.set_render(Render { hinting, ..e.render() });
            assert!(ink(&e) > 0);
        }
        e.set_render(Render { darkness: 250, weight16: 100, ..e.render() });
        assert_eq!((e.render().darkness, e.render().weight16), (100, 32), "clamped");
        e.set_render(Render { weight16: -100, ..e.render() });
        assert_eq!(e.render().weight16, -16, "clamped at the low end too");
        // With anti-aliasing off, darkness changes nothing on the page, and
        // it is still there when anti-aliasing comes back.
        e.set_render(Render::default());
        let on = ink(&e);
        e.set_render(Render { antialias: false, ..e.render() });
        let off = ink(&e);
        e.set_render(Render { darkness: 100, ..e.render() });
        assert_eq!(ink(&e), off, "black and white whatever the darkness");
        e.set_render(Render { antialias: true, ..e.render() });
        assert_eq!(e.render().darkness, 100);
        assert!(ink(&e) > on, "back on, at the darkness set while off");
    }

    #[test]
    fn runs_stay_left_to_right() {
        // A run that starts with Hebrew still gives clusters in text order.
        let e = FontEngine::builtin();
        let out = shape(&e, style(Face::Regular, 32), "שלום hello world");
        assert!(out.windows(2).all(|w| w[0].cluster <= w[1].cluster), "{:?}", out.iter().map(|g| g.cluster).collect::<Vec<_>>());
    }

    #[test]
    fn marks_without_a_precomposed_letter_are_placed() {
        // y + tilde + dot below has no precomposed form, so the dot is
        // positioned as a mark: no advance, moved onto the y.
        let e = FontEngine::builtin();
        let out = shape(&e, style(Face::Regular, 32), "y\u{303}\u{323}");
        assert!(out.len() >= 2 && out.iter().all(|g| g.cluster == 0));
        assert!(out[1..].iter().all(|g| g.advance16 == 0));
        assert!(out[1..].iter().any(|g| g.x_offset16 != 0 || g.y_offset16 != 0), "{out:?}");
        // Composed and decomposed ệ are as wide.
        let width = |s| shape(&e, style(Face::Regular, 32), s).iter().map(|g| g.advance16).sum::<i32>();
        assert_eq!(width("e\u{302}\u{323}"), width("ệ"));
    }

    #[test]
    fn kerning_and_scaling() {
        let e = FontEngine::builtin();
        let width = |s: &str, size| shape(&e, style(Face::Regular, size), s).iter().map(|g| g.advance16).sum::<i32>();
        let (av, a, v) = (width("AV", 32), width("A", 32), width("V", 32));
        assert!(av < a + v, "Literata kerns AV: {av} vs {a} + {v}");
        let (w32, w64) = (width("Hello", 32), width("Hello", 64));
        assert!((w64 - 2 * w32).abs() <= 4, "{w32} at 32, {w64} at 64");
    }

    #[test]
    fn missing_faces_fall_back_and_share_glyphs() {
        let family = Family { name: String::from("Only"), faces: [Family::builtin().faces[0].clone(), None, None, None] };
        let e = FontEngine::load(&mut crate::storage::NoCard, &family).unwrap();
        assert_eq!(e.fonts.len(), 1);
        assert!(e.slot(0, Face::Italic).1.synthetic.oblique);
        assert!(e.slot(0, Face::Bold).1.synthetic.bold);
        // Made-up bold is wider than regular.
        let w = |f| shape(&e, style(f, 32), "Hello").iter().map(|g| g.advance16).sum::<i32>();
        assert!(w(Face::Bold) > w(Face::Regular));
        // Distinct drawing means distinct cache ids; a shared font, one id.
        let ids: Vec<FontId> = e.slots.iter().map(Slot::id).collect();
        assert_eq!(ids, [FontId(0), FontId(1), FontId(2), FontId(3)]);
        let twice = Family { name: String::from("Twice"), faces: [family.faces[0].clone(), family.faces[0].clone(), None, None] };
        let e = FontEngine::load(&mut crate::storage::NoCard, &twice).unwrap();
        assert_eq!(e.fonts.len(), 1, "one file named twice loads once");
        assert_eq!(e.slot(0, Face::Regular).1.id(), e.slot(0, Face::Italic).1.id());
        let bad = Family { name: String::from("Bad"), faces: [Some(fonts::Source::Builtin(b"nope")), None, None, None] };
        assert_eq!(FontEngine::load(&mut crate::storage::NoCard, &bad).err(), Some(FontError::Invalid));
    }

    fn book_sans(family: u8) -> BookFace {
        let bytes: &'static [u8] = include_bytes!("testdata/book-sans.ttf");
        BookFace { family, face: Face::Regular, font: Font::new(fonts::FontData::Static(bytes)).unwrap() }
    }

    #[test]
    fn book_fonts_draw_their_families_and_fall_back_to_the_readers() {
        let e = FontEngine::builtin();
        let s = |family| Style { family, ..style(Face::Regular, 32) };
        let reader = shape(&e, s(1), "Hello");
        assert!(reader.iter().all(|g| g.family == 0), "no book fonts yet: the reader's");
        let token = e.set_book(vec![book_sans(2)]);
        assert!(e.book_bytes() == 0, "static bytes");
        let sans = shape(&e, s(2), "Hello");
        assert!(sans.iter().all(|g| g.family == 2));
        assert_ne!(sans, shape(&e, s(0), "Hello"), "another font, other glyphs");
        assert!(shape(&e, s(1), "Hello").iter().all(|g| g.family == 0), "family 1 has no face: the reader's");
        assert!(shape(&e, s(9), "Hello").iter().all(|g| g.family == 0), "an unknown family: the reader's");
        // Book Sans lacks ệ: that word draws whole in the reader's font, the
        // others stay, in a batch and alone.
        let mixed = shape(&e, s(2), "Hello Việt world Supercalifragilisticexpialidocious-ệ-and-longer-than-the-cache");
        let fonts: Vec<u8> = mixed.iter().map(|g| g.family).collect();
        assert_eq!(&fonts[..6], [2; 6], "Hello and its space");
        assert!(mixed.iter().filter(|g| (6..12).contains(&g.cluster)).all(|g| g.family == 0), "{mixed:?}");
        assert!(mixed.iter().filter(|g| (13..18).contains(&g.cluster)).all(|g| g.family == 2));
        assert!(mixed.iter().filter(|g| g.cluster >= 19).all(|g| g.family == 0));
        assert!(mixed.iter().all(|g| g.id != NOTDEF));
        // Book Sans has no soft hyphen glyph: shaping still hides it in the
        // book's font, so hyphenated words don't fall back.
        assert!(shape(&e, s(2), "extra\u{AD}ordinary").iter().all(|g| g.family == 2));
        // A bold face the family lacks is made from its regular.
        assert!(e.slot(2, Face::Bold).1.synthetic.bold);
        assert_eq!(e.hyphen(s(2)).family, 2);
        let canvas = draw(&e, s(2), "Hello", 10);
        assert!(!canvas.0.is_empty());
        // Another book replaces the fonts; the old reader's token is stale.
        let next = e.set_book(vec![book_sans(1)]);
        e.clear_book(token);
        assert!(shape(&e, s(1), "Hello").iter().all(|g| g.family == 1));
        assert!(shape(&e, s(2), "Hello").iter().all(|g| g.family == 0), "the old book's family is gone, not served from the word cache");
        e.clear_book(next);
        assert!(shape(&e, s(1), "Hello").iter().all(|g| g.family == 0));
    }

    #[test]
    fn the_readers_own_font_never_touches_the_book_fonts() {
        // The reader's family must take the plain path: the book's sit
        // behind a `RefCell` reached only from cold functions. Holding that
        // borrow while shaping, measuring and drawing family 0, hinted or
        // not, panics if any of them reaches it. Page draws on the device
        // got slower when every glyph went through it (M6 round 1).
        let e = FontEngine::builtin();
        e.set_book(vec![book_sans(1)]);
        let s = style(Face::Italic, 32);
        for hinting in [Hinting::Off, Hinting::Light, Hinting::Full] {
            e.set_render(Render { hinting, ..e.render() });
            let held = e.book.borrow_mut();
            let canvas = draw(&e, s, "Hello, Tiếng Việt", 10);
            assert!(!canvas.0.is_empty());
            assert!(e.metrics(s).ascent > 0);
            assert!(e.hyphen(s).advance16 > 0);
            drop(held);
        }
    }

    /// Records drawn pixels.
    struct Canvas(Vec<(Point, u8)>);

    impl OriginDimensions for Canvas {
        fn size(&self) -> Size {
            Size::new(200, 100)
        }
    }

    impl DrawTarget for Canvas {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            self.0.extend(pixels.into_iter().map(|Pixel(p, c)| (p, c.luma())));
            Ok(())
        }
    }

    fn draw(e: &FontEngine, s: Style, text: &str, at: i32) -> Canvas {
        let mut canvas = Canvas(Vec::new());
        let mut pen = at * 16;
        for g in shape(e, s, text) {
            e.draw(s, &g, pen, 60, &mut canvas).unwrap();
            pen += g.advance16;
        }
        e.flush(&mut canvas).unwrap();
        canvas
    }

    /// `draw`, but of glyphs already shaped, whatever font shaped them.
    fn draw_glyphs(e: &FontEngine, s: Style, glyphs: &[Glyph]) -> Canvas {
        let mut canvas = Canvas(Vec::new());
        let mut pen = 10 * 16;
        for g in glyphs {
            e.draw(s, g, pen, 60, &mut canvas).unwrap();
            pen += g.advance16;
        }
        e.flush(&mut canvas).unwrap();
        canvas
    }

    #[test]
    fn a_new_books_font_never_draws_the_old_books_glyphs() {
        // Two books give their fonts the same family number, so the same
        // font id in the glyph cache. The second must not get the first's.
        let serif = || BookFace { family: 2, face: Face::Regular, font: Font::new(fonts::FontData::Static(include_bytes!("../../fonts/Literata-Regular.ttf"))).unwrap() };
        let s = Style { family: 2, ..style(Face::Regular, 32) };
        let alone = FontEngine::builtin();
        alone.set_book(vec![serif()]);
        let glyphs = shape(&alone, s, "Hello");
        assert!(glyphs.iter().all(|g| g.family == 2));
        let expected = draw_glyphs(&alone, s, &glyphs);

        let e = FontEngine::builtin();
        e.set_book(vec![book_sans(2)]);
        // The same glyph ids mean other shapes in Book Sans: now cached.
        let sans = draw_glyphs(&e, s, &glyphs);
        assert!(sans.0 != expected.0, "the two fonts draw these ids alike: the test proves nothing");
        e.set_book(vec![serif()]);
        assert!(draw_glyphs(&e, s, &glyphs).0 == expected.0, "glyphs of the old book's font");
    }

    #[test]
    fn a_hinting_change_never_draws_glyphs_hinted_the_old_way() {
        let s = style(Face::Regular, 31);
        let full = Render { hinting: Hinting::Full, ..Render::default() };
        let fresh = FontEngine::builtin();
        fresh.set_render(full);
        let expected = draw(&fresh, s, "Hamburg", 10);

        let e = FontEngine::builtin();
        e.set_render(Render { hinting: Hinting::Off, ..Render::default() });
        let unhinted = draw(&e, s, "Hamburg", 10);
        assert!(unhinted.0 != expected.0, "hinting changes nothing here: the test proves nothing");
        e.set_render(full);
        assert!(draw(&e, s, "Hamburg", 10).0 == expected.0, "glyphs from before the change");
    }

    #[test]
    fn draws_gray_edges_or_black_and_white() {
        let s = style(Face::Regular, 48);
        let e = FontEngine::builtin();
        let gray = draw(&e, s, "o", 10);
        assert!(gray.0.iter().any(|&(_, l)| l == 0) && gray.0.iter().any(|&(_, l)| l > 0 && l < 15));
        // The glyph sits on the baseline: its lowest row near y = 60.
        let bottom = gray.0.iter().map(|(p, _)| p.y).max().unwrap();
        assert!((59..=61).contains(&bottom), "bottom row {bottom}");
        assert_eq!(e.rasterized(), 1);
        // Anti-aliasing off: the same glyph in black only, with fewer
        // pixels, since the light edge pixels fall to paper.
        let mono_engine = FontEngine::builtin();
        mono_engine.set_render(Render { antialias: false, ..mono_engine.render() });
        let mono = draw(&mono_engine, s, "o", 10);
        assert!(!mono.0.is_empty() && mono.0.iter().all(|&(_, l)| l == 0));
        assert!(mono.0.len() < gray.0.len());
        // A fast preview draws the same black and white with the setting
        // on, and the setting is back once it's done.
        assert_eq!(e.in_black_and_white(|| draw(&e, s, "o", 10)).0, mono.0);
        assert_eq!(draw(&e, s, "o", 10).0, gray.0);
        // Back on, the grays return without a new engine.
        mono_engine.set_render(Render::default());
        assert_eq!(draw(&mono_engine, s, "o", 10).0, gray.0);
        // Each pixel is drawn once, and a second line starts clean.
        let mut seen: Vec<Point> = gray.0.iter().map(|(p, _)| *p).collect();
        seen.sort_by_key(|p| (p.y, p.x));
        seen.dedup();
        assert_eq!(seen.len(), gray.0.len());
        assert_eq!(draw(&e, s, "o", 10).0, gray.0);
    }

    #[test]
    fn overlapping_glyphs_keep_their_ink() {
        // "fj" in Literata overlaps; no pixel may come out lighter than
        // either glyph alone gives it.
        let e = FontEngine::builtin();
        let s = style(Face::Italic, 48);
        let glyphs = shape(&e, s, "fj");
        let alone: Vec<Canvas> = glyphs
            .iter()
            .scan(10 * 16, |pen, g| {
                let mut c = Canvas(Vec::new());
                e.draw(s, g, *pen, 60, &mut c).unwrap();
                e.flush(&mut c).unwrap();
                *pen += g.advance16;
                Some(c)
            })
            .collect();
        let both = draw(&e, s, "fj", 10);
        for part in &alone {
            for (p, l) in &part.0 {
                let got = both.0.iter().find(|(q, _)| q == p).map(|&(_, l)| l).unwrap_or(15);
                assert!(got <= *l, "{p:?}: {got} lighter than {l}");
            }
        }
    }
}
