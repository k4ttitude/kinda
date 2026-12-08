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
//! through the glyph cache once exercise 4 is done.

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use core::cell::{Cell, RefCell};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use rustybuzz::{Direction, Script, ShapePlan, UnicodeBuffer};
use serde::{Deserialize, Serialize};
use skrifa::outline::HintingInstance;

use super::doc::Face;
use crate::{
    fonts::{
        self, Family, Font, FontError,
        raster::{self, Job, Rasterizer, Synthetic},
    },
    glyphcache::{self, Bitmap, FontId, GlyphCache, GlyphKey},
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
    /// The default until the glyph cache (exercise 4) exists: without it,
    /// every draw hints every glyph again, about 1.7 ms each on the device,
    /// which makes a page draw 1.3 s against 0.37 s unhinted.
    #[default]
    Off,
    /// Vertical only: heights and horizontal stems snap (dpReader). Costs
    /// less than `Full`, and `Full` moves stems sideways without the pen
    /// following, so letter gaps vary by up to a pixel.
    Light,
    /// Both axes: vertical stems snap too (CrossPoint's runtime fonts).
    Full,
}

/// How text turns into ink: the typography panel's text darkness, weight
/// and hinting. Edges use all 16 grays (dpReader's way, which I preferred on
/// the panel to CrossPoint's 4 tones on 2026-12-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Render {
    /// 0 to 100 (%). Coverage `c` becomes ink `1 - (1 - c)^k`, with `k`
    /// from 1 (0%, coverage as is) to 3 (100%): edges darken, solid stems and
    /// paper stay. 50% is dpReader's "text contrast" curve.
    pub darkness: u8,
    /// Stroke weight change in 1/16 px (`WEIGHTS`).
    pub weight16: i8,
    pub hinting: Hinting,
}

impl Default for Render {
    fn default() -> Self {
        Self { darkness: 50, weight16: 0, hinting: Hinting::Off }
    }
}

/// The text darkness range, in %.
pub const DARKNESS: core::ops::RangeInclusive<u8> = 0..=100;
/// The weight range, in 1/16 px: from 1 px thinner to 2 px heavier.
pub const WEIGHTS: core::ops::RangeInclusive<i8> = -16..=32;

impl Render {
    /// Clamped to the ranges.
    pub fn clamped(self) -> Self {
        Self {
            darkness: self.darkness.clamp(*DARKNESS.start(), *DARKNESS.end()),
            weight16: self.weight16.clamp(*WEIGHTS.start(), *WEIGHTS.end()),
            ..self
        }
    }
}

/// Luma for each coverage value: anti-aliased (255 is ink, 0 paper) after
/// the darkness curve, or thresholded to black and white. Darkness only
/// changes grays, so black-and-white text (and the fast previews) keeps its
/// weight.
fn luma_table(gray: bool, render: Render) -> [u8; 256] {
    let k = 1.0 + f32::from(render.darkness.min(100)) / 50.0;
    core::array::from_fn(|c| {
        let ink = 1.0 - libm::powf(1.0 - c as f32 / 255.0, k);
        if !gray {
            if c as f32 >= THRESHOLD { 0 } else { 15 }
        } else {
            // The panel maps this luma (paper share) to its measured level.
            libm::roundf(15.0 * (1.0 - ink)) as u8
        }
    })
}

/// One of the four faces: a loaded font, or another face drawn instead.
struct Slot {
    /// Index into `FontEngine::fonts`.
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

    /// Adds `b`, its pen at `x` on the line's baseline shifted down by `dy`.
    /// Pixels outside the band are dropped.
    fn add(&mut self, b: &Bitmap, x: i32, dy: i32) {
        let Some(baseline) = self.baseline else { return };
        let w = usize::from(b.width);
        if w == 0 {
            return;
        }
        let left = x + i32::from(b.left);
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

/// One shaped word, its clusters relative to the word's start.
struct Word {
    face: Face,
    px: u16,
    text: Box<str>,
    glyphs: Box<[Glyph]>,
}

/// Shaped words by a hash of (face, size, text). Shaping costs about 30 µs a
/// character on the device and a chapter repeats most of its words, so
/// layout shapes each distinct word once. Drawing a page shapes its lines
/// again, which then costs only lookups.
#[derive(Default)]
struct Words {
    map: BTreeMap<u64, Word>,
    bytes: usize,
}

impl Words {
    fn key(face: Face, px: u16, text: &str) -> u64 {
        // FNV-1a.
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for b in [face as u8, px as u8, (px >> 8) as u8].into_iter().chain(text.bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
        h
    }

    fn get(&self, key: u64, face: Face, px: u16, text: &str) -> Option<&[Glyph]> {
        self.map.get(&key).filter(|w| w.face == face && w.px == px && &*w.text == text).map(|w| &*w.glyphs)
    }

    fn cost(word: &Word) -> usize {
        word.text.len() + word.glyphs.len() * core::mem::size_of::<Glyph>() + WORD_OVERHEAD
    }

    /// Adds `word`. The budget is checked at the start of each `shape`
    /// call, never here, so a call's own words stay until it's done.
    fn insert(&mut self, key: u64, word: Word) {
        self.bytes += Self::cost(&word);
        if let Some(old) = self.map.insert(key, word) {
            self.bytes -= Self::cost(&old);
        }
    }

    /// Appends the glyphs of `text` if every word in it is cached; returns
    /// whether it did (on `false`, `out` holds a partial run to cut off).
    fn emit(&self, face: Face, px: u16, text: &str, base: u32, space: Glyph, out: &mut Vec<Glyph>) -> bool {
        let mut start = 0;
        for (i, piece) in text.split(' ').enumerate() {
            if i > 0 {
                out.push(Glyph { cluster: base + start as u32 - 1, ..space });
            }
            if !piece.is_empty() {
                let Some(glyphs) = self.get(Self::key(face, px, piece), face, px, piece) else { return false };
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

/// A font family shaped with `rustybuzz` and drawn anti-aliased.
pub struct FontEngine {
    /// The family it was loaded from, to load it again.
    family: Family,
    fonts: Vec<Font>,
    slots: [Slot; 4],
    raster: RefCell<Rasterizer>,
    /// The exercise 4 cache, once `glyphcache::IMPLEMENTED`.
    cache: RefCell<Option<GlyphCache>>,
    /// Reused between `shape` calls.
    buffer: Cell<Option<UnicodeBuffer>>,
    /// Shape plans by (font, script): building one costs about a sixth of
    /// shaping a line.
    plans: RefCell<Vec<(usize, Script, ShapePlan)>>,
    words: RefCell<Words>,
    band: RefCell<Band>,
    /// Draw gray edges or threshold to black and white.
    gray: Cell<bool>,
    render: Cell<Render>,
    /// `luma_table` for black and white, then gray, under `render`.
    lumas: RefCell<[[u8; 256]; 2]>,
    /// Hinters by (font, px), for `render.hinting`. Making one costs more
    /// than a glyph, so they're kept; a few sizes at most are in use.
    /// `None` remembers a font the hinter refused, so it isn't retried per
    /// glyph.
    hinters: RefCell<Vec<(usize, u16, Option<HintingInstance>)>>,
    /// Glyphs rasterized so far, for the benchmark.
    rasterized: Cell<u32>,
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
            raster: RefCell::new(Rasterizer::default()),
            cache: RefCell::new(glyphcache::IMPLEMENTED.then(|| GlyphCache::new(CACHE_BUDGET))),
            buffer: Cell::new(None),
            plans: RefCell::new(Vec::new()),
            words: RefCell::new(Words::default()),
            band: RefCell::new(Band::default()),
            gray: Cell::new(true),
            render: Cell::new(Render::default()),
            lumas: RefCell::new([luma_table(false, Render::default()), luma_table(true, Render::default())]),
            hinters: RefCell::new(Vec::new()),
            rasterized: Cell::new(0),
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

    /// Draw anti-aliased (16 grays) or black and white. The panel needs a
    /// gray update for anti-aliased text.
    pub fn set_gray(&self, gray: bool) {
        self.gray.set(gray);
    }

    /// Whether it draws anti-aliased.
    pub fn gray(&self) -> bool {
        self.gray.get()
    }

    /// Draws with `render`. Darkness applies at once; a hinting or weight
    /// change drops the glyphs made under the old one.
    pub fn set_render(&self, render: Render) {
        let render = render.clamped();
        let old = self.render.replace(render);
        if old == render {
            return;
        }
        *self.lumas.borrow_mut() = [luma_table(false, render), luma_table(true, render)];
        if old.hinting != render.hinting {
            self.hinters.borrow_mut().clear();
        }
        if (old.hinting, old.weight16) != (render.hinting, render.weight16) {
            *self.cache.borrow_mut() = glyphcache::IMPLEMENTED.then(|| GlyphCache::new(CACHE_BUDGET));
        }
    }

    pub fn render(&self) -> Render {
        self.render.get()
    }

    /// Makes sure `hinters` has one for `font` at `px`, if hinting is on.
    /// Returns its index, or `None` to draw unhinted.
    fn hinter(&self, font: usize, px: u16) -> Option<usize> {
        let light = match self.render.get().hinting {
            Hinting::Off => return None,
            Hinting::Light => true,
            Hinting::Full => false,
        };
        let mut hinters = self.hinters.borrow_mut();
        if let Some(i) = hinters.iter().position(|(f, p, _)| (*f, *p) == (font, px)) {
            return hinters[i].2.is_some().then_some(i);
        }
        let hinter = self.fonts[font].hinter(px, light);
        // Body and heading sizes of a few faces; more means old sizes.
        if hinters.len() >= 16 {
            hinters.clear();
        }
        let ok = hinter.is_some();
        hinters.push((font, px, hinter));
        ok.then_some(hinters.len() - 1)
    }

    /// Glyphs rasterized since the engine was made.
    pub fn rasterized(&self) -> u32 {
        self.rasterized.get()
    }

    /// The heap the loaded fonts take, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.fonts.iter().map(Font::heap_bytes).sum()
    }

    fn font(&self, face: Face) -> (&rustybuzz::Face<'_>, &Slot) {
        let slot = &self.slots[face.index()];
        (self.fonts[slot.font].face(), slot)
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

    fn glyph_for(&self, face: Face, c: char, px: u32) -> Glyph {
        let (font, slot) = self.font(face);
        match font.glyph_index(c) {
            Some(id) => {
                let advance = font.glyph_hor_advance(id).map_or(0, i32::from);
                let advance16 = Self::to16(advance, px, font.units_per_em()) + Self::bold16(slot, px);
                Glyph { id: id.0, advance16, cluster: 0, x_offset16: 0, y_offset16: 0 }
            }
            None => Glyph { id: NONE, advance16: 0, cluster: 0, x_offset16: 0, y_offset16: 0 },
        }
    }
}

impl TextEngine for FontEngine {
    fn metrics(&self, style: Style) -> Metrics {
        let (face, _) = self.font(style.face);
        let px = Self::px(style);
        let upem = face.units_per_em();
        let ascent = (Self::to16(i32::from(face.ascender()), px, upem) + 8).div_euclid(16);
        let descent = (Self::to16(-i32::from(face.descender()), px, upem) + 8).div_euclid(16);
        Metrics { ascent, descent, size: px }
    }

    fn shape(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>) {
        let (face, px) = (style.face, Self::px(style) as u16);
        let mut words = self.words.borrow_mut();
        if words.bytes > WORDS_BUDGET {
            *words = Words::default();
        }
        let space = self.glyph_for(face, ' ', u32::from(px));
        out.reserve(text.len());
        // Words between spaces shape on their own (nothing joins across a
        // space, see the trait), so each distinct word is shaped once. Most
        // calls find every word cached.
        let first = out.len();
        if words.emit(face, px, text, base, space, out) {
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
            if piece.is_empty() || piece.len() > MAX_CACHED_WORD || !seen.insert(piece) || words.get(Words::key(face, px, piece), face, px, piece).is_some() {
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
                self.shape_run(style, piece, 0, None, &mut glyphs);
                words.insert(Words::key(face, px, piece), Word { face, px, text: piece.into(), glyphs: glyphs.into_boxed_slice() });
            }
        }
        if !batch.is_empty() {
            let mut shaped = Vec::with_capacity(batch.len());
            self.shape_run(style, &batch, 0, Some(rustybuzz::script::LATIN), &mut shaped);
            let mut rest = &shaped[..];
            for &(piece, a) in &spans {
                // Skip the joining space, then take the word's glyphs.
                rest = &rest[rest.iter().take_while(|g| (g.cluster as usize) < a).count()..];
                let n = rest.iter().take_while(|g| (g.cluster as usize) < a + piece.len()).count();
                let glyphs: Box<[Glyph]> = rest[..n].iter().map(|g| Glyph { cluster: g.cluster - a as u32, ..*g }).collect();
                rest = &rest[n..];
                words.insert(Words::key(face, px, piece), Word { face, px, text: piece.into(), glyphs });
            }
        }
        let mut start = 0;
        for (i, piece) in text.split(' ').enumerate() {
            if i > 0 {
                out.push(Glyph { cluster: base + start as u32 - 1, ..space });
            }
            if !piece.is_empty() {
                let at = base + start as u32;
                match words.get(Words::key(face, px, piece), face, px, piece) {
                    Some(glyphs) => out.extend(glyphs.iter().map(|g| Glyph { cluster: g.cluster + at, ..*g })),
                    // Too long to cache: shaped each time.
                    None => self.shape_run(style, piece, at, None, out),
                }
            }
            start += piece.len() + 1;
        }
    }

    fn hyphen(&self, style: Style) -> Glyph {
        self.glyph_for(style.face, '-', Self::px(style))
    }

    fn draw<D: DrawTarget<Color = Gray4>>(&self, style: Style, glyph: &Glyph, x16: i32, y: i32, target: &mut D) -> Result<(), D::Error> {
        if glyph.id == NONE {
            return Ok(());
        }
        let px = Self::px(style);
        let mut band = self.band.borrow_mut();
        // A glyph on another line closes the open one first.
        if band.baseline.is_some_and(|b| b != y) {
            band.flush(&self.lumas.borrow()[usize::from(self.gray.get())], target)?;
        }
        if band.baseline.is_none() {
            band.open(y, px, target.bounding_box().size.width as usize);
        }
        let x = (x16 + i32::from(glyph.x_offset16) + 8).div_euclid(16);
        let dy = -(i32::from(glyph.y_offset16) + 8).div_euclid(16);
        let slot = &self.slots[style.face.index()];
        let key = GlyphKey { font: slot.id(), glyph: glyph.id, size: px as u16 };
        let weight16 = self.render.get().weight16;
        let rasterize = |k: GlyphKey| {
            self.rasterized.set(self.rasterized.get() + 1);
            let at = self.hinter(slot.font, k.size);
            let hinters = self.hinters.borrow();
            let snap_x = self.render.get().hinting == Hinting::Full;
            let job = Job { glyph: k.glyph, size: k.size, hint: at.and_then(|i| hinters[i].2.as_ref()), snap_x, synthetic: slot.synthetic, weight16 };
            self.raster.borrow_mut().rasterize(self.fonts[slot.font].outlines(), &job)
        };
        match self.cache.borrow_mut().as_mut() {
            Some(cache) => band.add(&cache.get(key, rasterize), x, dy),
            None => band.add(&rasterize(key), x, dy),
        }
        Ok(())
    }

    fn flush<D: DrawTarget<Color = Gray4>>(&self, target: &mut D) -> Result<(), D::Error> {
        self.band.borrow_mut().flush(&self.lumas.borrow()[usize::from(self.gray.get())], target)
    }
}

impl FontEngine {
    /// Shapes `text` as one run, without the word cache, in `script` or the
    /// one its first letters suggest.
    fn shape_run(&self, style: Style, text: &str, base: u32, script: Option<Script>, out: &mut Vec<Glyph>) {
        let (face, slot) = self.font(style.face);
        let px = Self::px(style);
        let upem = face.units_per_em();
        let bold16 = Self::bold16(slot, px);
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
            let at = match plans.iter().position(|(f, s, _)| *f == slot.font && *s == script) {
                Some(at) => at,
                None => {
                    plans.push((slot.font, script, ShapePlan::new(face, Direction::LeftToRight, Some(script), None, &[])));
                    plans.len() - 1
                }
            };
            rustybuzz::shape_with_plan(face, &plans[at].2, buffer)
        };
        let fallback = self.glyph_for(style.face, '?', px);
        out.reserve(shaped.len());
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let c = text[info.cluster as usize..].chars().next().unwrap_or(' ');
            let cluster = base + info.cluster;
            let glyph = if (c as u32) < 0x20 || c == '\u{7F}' || (pos.x_advance == 0 && IGNORABLE.contains(&c)) {
                // Line breaks, other controls and invisible characters.
                Glyph { id: NONE, advance16: 0, cluster, x_offset16: 0, y_offset16: 0 }
            } else if info.glyph_id == 0 {
                // Not in the font: '?' rather than the font's empty box.
                Glyph { cluster, ..fallback }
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
                }
            };
            out.push(glyph);
        }
        self.buffer.set(Some(shaped.clear()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(face: Face, size: u32) -> Style {
        Style { face, size, step: 0 }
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
        let none = |cluster| Glyph { id: NONE, advance16: 0, cluster, x_offset16: 0, y_offset16: 0 };
        // The soft hyphen, the line break and the zero-width space draw nothing.
        assert_eq!(out[1], none(11));
        assert_eq!(out[4], none(17));
        assert_eq!(out[6], none(21));
        // ♥ isn't in Literata: '?' instead.
        assert_eq!(out[5].id, e.glyph_for(Face::Italic, '?', 32).id);
        assert!(out[5].advance16 > 0);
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
        let table = |darkness| luma_table(true, Render { darkness, ..Render::default() });
        let (light, mid, dark) = (table(0), table(50), table(100));
        assert_eq!(light[128], 7, "linear at 0%");
        for t in [&light, &mid, &dark] {
            assert_eq!((t[0], t[255]), (15, 0));
            assert!(t.windows(2).all(|w| w[0] >= w[1]), "more coverage is never lighter");
        }
        assert!((1..255).all(|c| light[c] >= mid[c] && mid[c] >= dark[c]));
        assert!(dark[64] < light[64]);
        // Black and white keeps its cut whatever the darkness.
        assert_eq!(luma_table(false, Render { darkness: 0, ..Render::default() }), luma_table(false, Render { darkness: 100, ..Render::default() }));
        // All 16 lumas show up in a 16-gray table.
        let mut used = light.to_vec();
        used.dedup();
        assert_eq!(used.len(), 16);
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
        assert!(e.slots[Face::Italic.index()].synthetic.oblique);
        assert!(e.slots[Face::Bold.index()].synthetic.bold);
        // Made-up bold is wider than regular.
        let w = |f| shape(&e, style(f, 32), "Hello").iter().map(|g| g.advance16).sum::<i32>();
        assert!(w(Face::Bold) > w(Face::Regular));
        // Distinct drawing means distinct cache ids; a shared font, one id.
        let ids: Vec<FontId> = e.slots.iter().map(Slot::id).collect();
        assert_eq!(ids, [FontId(0), FontId(1), FontId(2), FontId(3)]);
        let twice = Family { name: String::from("Twice"), faces: [family.faces[0].clone(), family.faces[0].clone(), None, None] };
        let e = FontEngine::load(&mut crate::storage::NoCard, &twice).unwrap();
        assert_eq!(e.fonts.len(), 1, "one file named twice loads once");
        assert_eq!(e.slots[0].id(), e.slots[1].id());
        let bad = Family { name: String::from("Bad"), faces: [Some(fonts::Source::Builtin(b"nope")), None, None, None] };
        assert_eq!(FontEngine::load(&mut crate::storage::NoCard, &bad).err(), Some(FontError::Invalid));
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
        let mono_engine = FontEngine::builtin();
        mono_engine.set_gray(false);
        let mono = draw(&mono_engine, s, "o", 10);
        assert!(mono.0.iter().all(|&(_, l)| l == 0));
        assert!(mono.0.len() < gray.0.len());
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
