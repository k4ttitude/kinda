//! Reflow: breaks a chapter's blocks into lines and the lines into pages.
//!
//! A chapter is laid out whole when it opens; lines keep only byte ranges,
//! positions and justification, 28 bytes each, and drawing a page shapes
//! its lines again. Positions in a book are byte offsets in a
//! chapter's text, so they survive a font size change.
//!
//! Lines break greedily at spaces, after dashes and slashes, and, with
//! Hyphenation on, at soft hyphens and (in English books) where the
//! patterns allow in the word that overflows, with a hyphen drawn.
//! Justified lines spread the leftover room over their spaces; the last
//! line of a block stays ragged.

use alloc::vec::Vec;
use core::ops::Range;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{
    doc::{Block, BlockKind, Doc, Face, TextAlign},
    engine::{Glyph, Style, TextEngine},
    hyphen, spacing,
};
use crate::gfx::INK;

/// The reader's typography settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Body size in px.
    pub size: u32,
    /// Line height in percent of the size.
    pub line_height: u32,
    /// Extra space after each letter, in px (`LETTER_SPACINGS`).
    pub letter_spacing: u8,
    pub justify: bool,
    /// First-line indent of paragraphs that follow a paragraph, 1/16 em.
    pub indent: i16,
    /// Space between paragraphs, 1/16 line.
    pub paragraph_space: u16,
    pub margins: Margins,
    /// Draw text in the fonts an EPUB embeds (its `@font-face` rules)
    /// instead of the reader's font. `Reader` loads them; layout only sees
    /// the engine.
    pub book_fonts: bool,
    /// Break words at the end of a line with a hyphen: at the book's soft
    /// hyphens, and by the English patterns in English books. Off: words
    /// never break, soft hyphens included.
    pub hyphenate: bool,
}

/// Line heights the typography panel offers, in percent of the size: below
/// 1.2, stacked Vietnamese marks reach the line above.
pub const LINE_HEIGHTS: core::ops::RangeInclusive<u32> = 120..=200;

pub use super::spacing::LETTER_SPACINGS;

/// Paragraph spacing the typography panel offers, in 1/16 line: up to
/// 1.5 lines.
pub const PARAGRAPH_SPACES: core::ops::RangeInclusive<u16> = 0..=24;

/// First-line indents the typography panel offers, in tenths of an em (it
/// steps by 0.2 em); `Settings::indent` keeps 1/16 em.
pub const INDENT_TENTHS: core::ops::RangeInclusive<i16> = 0..=30;

/// Tenths of an em, rounded, from 1/16 em. `sixteenths(tenths(x))` gives
/// back any value `sixteenths` made: the rounding error stays under half.
pub const fn tenths(sixteenths: i16) -> i16 {
    (sixteenths * 10 + 8).div_euclid(16)
}

/// 1/16 em, rounded, from tenths of an em.
pub const fn sixteenths(tenths: i16) -> i16 {
    (tenths * 16 + 5).div_euclid(10)
}

/// One edge of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Top, Side::Bottom, Side::Left, Side::Right];

    /// The margins the typography panel offers on this side, in px. The
    /// status bar sits in the top and bottom margins (its text spans about
    /// 12 to 42 px from the edge), so those stop at 48.
    pub const fn range(self) -> core::ops::RangeInclusive<u32> {
        match self {
            Side::Top | Side::Bottom => 48..=160,
            Side::Left | Side::Right => 8..=120,
        }
    }
}

/// Page margins in px, from the screen's edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Margins {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl Margins {
    pub fn get(&self, side: Side) -> u32 {
        match side {
            Side::Top => self.top,
            Side::Bottom => self.bottom,
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }

    /// Sets `side` to `px`, clamped to its range.
    pub fn set(&mut self, side: Side, px: u32) {
        let px = px.clamp(*side.range().start(), *side.range().end());
        match side {
            Side::Top => self.top = px,
            Side::Bottom => self.bottom = px,
            Side::Left => self.left = px,
            Side::Right => self.right = px,
        }
    }
}

impl Default for Settings {
    /// The design's defaults (`design/tokens.css`): Literata 32 px, line
    /// height 1.5, justified, 1.4 em indent, a body of exactly 23 lines.
    fn default() -> Self {
        Self {
            size: 32,
            line_height: 150,
            letter_spacing: 0,
            justify: true,
            indent: 22,
            paragraph_space: 0,
            margins: Margins { top: 52, bottom: 56, left: 40, right: 40 },
            book_fonts: false,
            hyphenate: true,
        }
    }
}

impl Settings {
    /// The body line height in px.
    pub fn line_px(&self) -> i32 {
        (self.size * self.line_height).div_ceil(100) as i32
    }

    /// The text area on a screen of `screen` px.
    pub fn area(&self, screen: Size) -> Rectangle {
        let m = self.margins;
        Rectangle::new(
            Point::new(m.left as i32, m.top as i32),
            Size::new(screen.width.saturating_sub(m.left + m.right), screen.height.saturating_sub(m.top + m.bottom)),
        )
    }

    fn em16(&self, sixteenths: i32) -> i32 {
        sixteenths * self.size as i32 / 16
    }
}

/// One line of a page, relative to the text area's top-left corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub block: u32,
    /// The characters on the line, without the spaces at its end.
    pub text: Range<u32>,
    /// The line box: left edge and width (block margins applied).
    pub left: i16,
    pub width: i16,
    /// Where the pen starts, from `left` (indent, centering).
    pub x: i16,
    pub baseline: i16,
    pub height: i16,
    /// Extra advance per space, 1/16 px, for justification.
    pub gap16: i16,
    /// A hyphen ends the line (a break at a soft hyphen).
    pub hyphen: bool,
}

/// The lines of a chapter and where its pages start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub lines: Vec<Line>,
    /// The first line of each page. Never empty: an empty chapter has one
    /// empty page.
    pub pages: Vec<u32>,
}

/// A text line's box, for Ruled Lines. Screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineBox {
    pub baseline: i32,
    pub left: i32,
    pub right: i32,
    pub height: i32,
}

impl Layout {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The lines of `page`.
    pub fn page(&self, page: usize) -> &[Line] {
        let start = self.pages.get(page).map_or(self.lines.len(), |&s| s as usize);
        let end = self.pages.get(page + 1).map_or(self.lines.len(), |&e| e as usize);
        &self.lines[start..end]
    }

    /// The byte offset where `page` starts.
    pub fn page_start(&self, page: usize) -> u32 {
        self.page(page).first().map_or(0, |l| l.text.start)
    }

    /// The page that shows byte `offset`.
    pub fn page_of(&self, offset: u32) -> usize {
        // The last line starting at or before `offset`, then its page.
        let line = self.lines.partition_point(|l| l.text.start <= offset).saturating_sub(1);
        self.pages.partition_point(|&p| p as usize <= line).saturating_sub(1)
    }

    /// The line boxes of `page` on screen, with the text area at `area`.
    pub fn line_boxes(&self, page: usize, area: Rectangle) -> impl Iterator<Item = LineBox> + '_ {
        let origin = area.top_left;
        self.page(page).iter().filter(|l| l.text.start < l.text.end).map(move |l| LineBox {
            baseline: origin.y + i32::from(l.baseline),
            left: origin.x + i32::from(l.left),
            right: origin.x + i32::from(l.left) + i32::from(l.width),
            height: i32::from(l.height),
        })
    }
}

fn body_style(settings: &Settings, face: Face, family: u8, kind: BlockKind) -> Style {
    let step = match kind {
        BlockKind::Heading(1) => 2,
        BlockKind::Heading(2 | 3) => 1,
        BlockKind::Paragraph | BlockKind::Heading(_) | BlockKind::ListItem | BlockKind::Rule => 0,
    };
    // With Book fonts off, the book's families are never asked for, even
    // if another book's are still in the engine.
    Style { face, size: settings.size, step, family: if settings.book_fonts { family } else { 0 } }
}

/// Appends the glyphs of `range` of the text, with the letter spacing in
/// their advances. Breaking, drawing and hit tests all shape through this.
fn shape<E: TextEngine>(doc: &Doc, engine: &E, settings: &Settings, style: Style, range: Range<u32>, out: &mut Vec<Glyph>) {
    let Some(text) = doc.text.get(range.start as usize..range.end as usize) else { return };
    if settings.letter_spacing == 0 {
        return engine.shape(style, text, range.start, out);
    }
    let from = out.len();
    engine.shape_apart(style, text, range.start, out);
    spacing::add(&doc.text, out.get_mut(from..).unwrap_or_default(), range.end, settings.letter_spacing);
}

/// The style of `block`'s first font, the height of its lines, and their
/// baseline from the line's top.
fn line_place<E: TextEngine>(doc: &Doc, block: &Block, engine: &E, settings: &Settings) -> (Style, i32, i32) {
    let lh = settings.line_px();
    let family = doc.block_runs(block).next().map_or(0, |(_, _, family)| family);
    let style = body_style(settings, Face::Regular, family, block.kind);
    let m = engine.metrics(style);
    let line_h = if style.step == 0 { lh } else { lh.max((m.size * 6).div_ceil(5) as i32) };
    (style, line_h, (line_h - m.ascent - m.descent) / 2 + m.ascent)
}

/// The rows `line`'s box takes, from the text area's top: the lines of a
/// paragraph touch, and nothing but their ink's tails leaves the box.
pub(super) fn line_rows<E: TextEngine>(doc: &Doc, line: &Line, engine: &E, settings: &Settings) -> Range<i32> {
    let baseline = doc.blocks.get(line.block as usize).map_or(0, |block| line_place(doc, block, engine, settings).2);
    let top = i32::from(line.baseline) - baseline;
    top..top + i32::from(line.height)
}

/// The rows a mark on `line` takes, from the text area's top: its box, at
/// most 1.5 times the font's size, so wide spacing makes no big black bar.
pub(super) fn mark_rows<E: TextEngine>(doc: &Doc, line: &Line, engine: &E, settings: &Settings) -> Range<i32> {
    let rows = line_rows(doc, line, engine, settings);
    let size = doc.blocks.get(line.block as usize).map_or(0, |block| engine.metrics(line_place(doc, block, engine, settings).0).size);
    // Fits: the engine draws at most 80 px.
    let spare = (i32::from(line.height) - (size * 3).div_ceil(2) as i32).max(0);
    rows.start + spare / 2..rows.end - (spare - spare / 2)
}

/// Calls `glyph` with each glyph of `line`, its style, and where its pen is
/// from the text area's left edge (1/16 px), as `draw_page` places them. The
/// hyphen a break adds comes last, with the line's end as its cluster. A
/// glyph's advance is its own here, without the letter spacing after it.
pub(super) fn line_glyphs<E: TextEngine>(doc: &Doc, line: &Line, engine: &E, settings: &Settings, mut glyph: impl FnMut(&Glyph, i32)) {
    let Some(block) = doc.blocks.get(line.block as usize).filter(|b| b.kind != BlockKind::Rule) else { return };
    let mut pen16 = (i32::from(line.left) + i32::from(line.x)) * 16;
    let mut last_style = body_style(settings, Face::Regular, 0, block.kind);
    let mut glyphs = Vec::new();
    for (range, face, family) in doc.block_runs(block) {
        let (start, end) = (range.start.max(line.text.start), range.end.min(line.text.end));
        if start >= end {
            continue;
        }
        last_style = body_style(settings, face, family, block.kind);
        glyphs.clear();
        shape(doc, engine, settings, last_style, start..end, &mut glyphs);
        for (i, g) in glyphs.iter().enumerate() {
            let extra16 = spacing::after16(&doc.text, &glyphs, i, end, settings.letter_spacing);
            glyph(&Glyph { advance16: g.advance16 - extra16, ..*g }, pen16);
            pen16 += g.advance16;
            if doc.text.as_bytes().get(g.cluster as usize) == Some(&b' ') {
                pen16 += i32::from(line.gap16);
            }
        }
    }
    if line.hyphen {
        glyph(&Glyph { cluster: line.text.end, ..engine.hyphen(last_style) }, pen16);
    }
}

/// Lays out `doc` for a text area of `area` px.
pub fn layout<E: TextEngine>(doc: &Doc, engine: &E, settings: &Settings, area: Size) -> Layout {
    let mut out = Layout { lines: Vec::with_capacity(doc.text.len() / 30 + 1), pages: Vec::with_capacity(doc.text.len() / 700 + 1) };
    out.pages.push(0);
    let page_h = area.height as i32;
    let lh = settings.line_px();
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut y = 0;
    // Space owed below the last block (after a heading); dropped at a page top.
    let mut pending = 0;
    let mut prev_kind = None;
    let hyphens = Hyphens::new(settings, doc);

    for (bi, block) in doc.blocks.iter().enumerate() {
        // Line height and baseline follow the block's first font.
        let (_, line_h, baseline) = line_place(doc, block, engine, settings);

        let mut space = pending.max(i32::from(block.space_before) * lh / 16);
        if block.kind == BlockKind::Paragraph && prev_kind == Some(BlockKind::Paragraph) {
            space = space.max(i32::from(settings.paragraph_space) * lh / 16);
        }
        let heading = matches!(block.kind, BlockKind::Heading(_));
        pending = if heading { lh } else { 0 };

        let left = settings.em16(i32::from(block.margin_left)).min(area.width as i32 / 2);
        let width = (area.width as i32 - left - settings.em16(i32::from(block.margin_right))).max(lh);
        let indent = match block.indent {
            Some(i) => settings.em16(i32::from(i)),
            None if block.kind == BlockKind::Paragraph && prev_kind == Some(BlockKind::Paragraph) => settings.em16(i32::from(settings.indent)),
            None => 0,
        };
        let align = block.align.unwrap_or(match block.kind {
            BlockKind::Rule => TextAlign::Center,
            BlockKind::Heading(_) => TextAlign::Center,
            BlockKind::Paragraph | BlockKind::ListItem if settings.justify => TextAlign::Justify,
            BlockKind::Paragraph | BlockKind::ListItem => TextAlign::Left,
        });
        prev_kind = Some(block.kind);

        // Break the block into lines first, then place them on pages.
        let first_line = out.lines.len();
        if block.kind == BlockKind::Rule || block.text.is_empty() {
            out.lines.push(Line {
                block: bi as u32,
                text: block.text.start..block.text.start,
                left: left as i16,
                width: width as i16,
                x: 0,
                baseline: 0,
                height: line_h as i16,
                gap16: 0,
                hyphen: false,
            });
        } else {
            glyphs.clear();
            // The widest hyphen of the block's faces: a line's hyphen draws in
            // the face its last run has, so this one never runs past the edge.
            let mut hyphen16 = 0;
            for (range, face, family) in doc.block_runs(block) {
                let run = body_style(settings, face, family, block.kind);
                shape(doc, engine, settings, run, range, &mut glyphs);
                hyphen16 = hyphen16.max(engine.hyphen(run).advance16);
            }
            // A heading's words move whole to the next line: cutting a title
            // reads worse than a ragged one.
            let hyphen = (if heading && hyphens == Hyphens::English { Hyphens::Soft } else { hyphens }, hyphen16);
            break_lines(&glyphs, (&doc.text, settings.letter_spacing), block.text.end, hyphen, width, indent, align, |range, natural16, gap16, hyphen, first| {
                let x = if first { indent } else { 0 };
                let room = width - x;
                let natural = natural16 / 16;
                let x = match align {
                    TextAlign::Center => x + (room - natural).max(0) / 2,
                    TextAlign::Right => x + (room - natural).max(0),
                    TextAlign::Left | TextAlign::Justify => x,
                };
                out.lines.push(Line {
                    block: bi as u32,
                    text: range,
                    left: left as i16,
                    width: width as i16,
                    x: x as i16,
                    baseline: 0,
                    height: line_h as i16,
                    gap16: gap16.clamp(0, i32::from(i16::MAX)) as i16,
                    hyphen,
                });
            });
        }

        // Place the block's lines. A heading moves to the next page when it
        // and the first line after it don't fit.
        let block_lines = out.lines.len() - first_line;
        let keep = if heading { block_lines as i32 * line_h + pending + lh } else { line_h };
        if y > 0 && y + space + keep > page_h {
            new_page(&mut out, first_line, &mut y);
        } else if y > 0 {
            y += space;
        }
        for i in first_line..out.lines.len() {
            if y > 0 && y + line_h > page_h {
                new_page(&mut out, i, &mut y);
            }
            out.lines[i].baseline = (y + baseline) as i16;
            y += line_h;
        }
    }
    out.lines.shrink_to_fit();
    out.pages.shrink_to_fit();
    out
}

fn new_page(out: &mut Layout, first_line: usize, y: &mut i32) {
    if out.pages.last() != Some(&(first_line as u32)) {
        out.pages.push(first_line as u32);
    }
    *y = 0;
}

/// What the character at `cluster` allows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    /// Break after it (dashes, slashes).
    BreakAfter,
    SoftHyphen,
    /// A zero-width break opportunity.
    ZeroWidthBreak,
    NewLine,
    Other,
}

fn class(text: &[u8], cluster: u32) -> Class {
    let rest = &text[cluster as usize..];
    match rest {
        [b' ', ..] => Class::Space,
        [b'\n', ..] => Class::NewLine,
        [b'-' | b'/', ..] => Class::BreakAfter,
        [0xC2, 0xAD, ..] => Class::SoftHyphen,
        // U+2013 en dash, U+2014 em dash, U+2026 ellipsis ("well…then").
        [0xE2, 0x80, 0x93 | 0x94 | 0xA6, ..] => Class::BreakAfter,
        // U+200B zero-width space.
        [0xE2, 0x80, 0x8B, ..] => Class::ZeroWidthBreak,
        _ => Class::Other,
    }
}

/// Where words may break with a hyphen at the end of a line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hyphens {
    /// Nowhere inside a word, soft hyphens included (Hyphenation off).
    Off,
    /// At the book's soft hyphens.
    Soft,
    /// At soft hyphens, and where the English patterns allow in a word that
    /// overflows the line and has none.
    English,
}

impl Hyphens {
    /// The Hyphenation setting, and patterns only for an English book.
    fn new(settings: &Settings, doc: &Doc) -> Self {
        match (settings.hyphenate, doc.english) {
            (false, _) => Hyphens::Off,
            (true, false) => Hyphens::Soft,
            (true, true) => Hyphens::English,
        }
    }
}

/// Greedy line breaking of one block's glyphs. `hyphen`: where words may
/// break, and the hyphen's width (1/16 px). `letter_spacing` is in the glyphs'
/// advances already; a line doesn't count the space after its last letter,
/// so its text ends at the edge. Calls `line` with each line's
/// byte range, natural width (1/16 px), justification gap, whether it ends in
/// an added hyphen, and whether it's the block's first line.
#[expect(clippy::too_many_arguments, reason = "one pass over the glyphs; the inputs are its line-breaking state")]
fn break_lines(
    glyphs: &[Glyph],
    (chapter, letter_spacing): (&str, u8),
    end: u32,
    (hyphens, hyphen16): (Hyphens, i32),
    width: i32,
    indent: i32,
    align: TextAlign,
    mut line: impl FnMut(Range<u32>, i32, i32, bool, bool),
) {
    let text = chapter.as_bytes();
    let n = glyphs.len();
    let cluster_end = |i: usize| if i < n { glyphs[i].cluster } else { end };
    // The letter spacing at the end of a line of glyphs `from..to`.
    let trailing16 = |from: usize, to: usize| spacing::trailing16(chapter, &glyphs[from..to], cluster_end(to), letter_spacing);
    let mut start = 0;
    let mut first = true;
    while start < n {
        let avail16 = (width - if first { indent } else { 0 }) * 16;
        // Best break so far: (end glyph, next start glyph, width16, hyphen).
        let mut best: Option<(usize, usize, i32, bool)> = None;
        let mut w16 = 0;
        let mut j = start;
        let mut forced = false;
        let (stop, next, natural16, hyphen) = loop {
            if j == n {
                break (n, n, w16, false);
            }
            let g = glyphs[j];
            match class(text, g.cluster) {
                Class::NewLine => {
                    forced = true;
                    break (j, j + 1, w16, false);
                }
                Class::Space => {
                    best = Some((j, j + 1, w16, false));
                    w16 += g.advance16;
                    j += 1;
                    continue;
                }
                Class::BreakAfter | Class::SoftHyphen | Class::ZeroWidthBreak | Class::Other => {}
            }
            if w16 + g.advance16 > avail16 && j > start && w16 + g.advance16 - trailing16(start, j + 1) > avail16 {
                // The word that overflows starts after the last break. Only
                // it is hyphenated, and not when the book's own soft hyphen
                // broke it.
                let word = best.map_or(start, |b| b.1);
                if hyphens == Hyphens::English && best.is_none_or(|b| !b.3) {
                    let before16 = w16 - glyphs[word..j].iter().map(|g| g.advance16).sum::<i32>();
                    if let Some((k, width16)) = pattern_break(glyphs, text, end, word, before16, avail16 - hyphen16) {
                        break (k, k, width16 + hyphen16, true);
                    }
                }
                match best {
                    Some(b) => break b,
                    // A word longer than the line: cut it where it overflows.
                    None => break (j, j, w16, false),
                }
            }
            w16 += g.advance16;
            match class(text, g.cluster) {
                Class::BreakAfter | Class::ZeroWidthBreak => best = Some((j + 1, j + 1, w16, false)),
                Class::SoftHyphen if hyphens != Hyphens::Off && w16 + hyphen16 <= avail16 => best = Some((j + 1, j + 1, w16 + hyphen16, true)),
                Class::Space | Class::SoftHyphen | Class::NewLine | Class::Other => {}
            }
            j += 1;
        };
        // Spaces never end a line or start the next one.
        let mut stop_trim = stop;
        let mut natural16 = natural16;
        while stop_trim > start && class(text, glyphs[stop_trim - 1].cluster) == Class::Space {
            stop_trim -= 1;
            natural16 -= glyphs[stop_trim].advance16;
        }
        // An added hyphen is the line's last letter, and has no space after it.
        if !hyphen {
            natural16 -= trailing16(start, stop_trim);
        }
        let mut next = next;
        while next < n && class(text, glyphs[next].cluster) == Class::Space {
            next += 1;
        }
        let last = next >= n || forced;
        let gap16 = if align == TextAlign::Justify && !last {
            let spaces = glyphs[start..stop_trim].iter().filter(|g| class(text, g.cluster) == Class::Space).count() as i32;
            if spaces > 0 { (avail16 - natural16).max(0) / spaces } else { 0 }
        } else {
            0
        };
        line(glyphs[start].cluster..cluster_end(stop_trim), natural16, gap16, hyphen, first);
        first = false;
        start = next.max(start + 1);
    }
}

/// The last place the English patterns let the word starting at glyph
/// `word` break with its first part fitting in `room16` (1/16 px, the
/// hyphen's width taken off), with `before16` of the line before the word.
/// Returns the glyph to break before and the line's width there. A place
/// inside a ligature or a mark's cluster has no glyph of its own and is
/// skipped.
fn pattern_break(glyphs: &[Glyph], text: &[u8], end: u32, word: usize, before16: i32, room16: i32) -> Option<(usize, i32)> {
    let in_word = |g: &Glyph| matches!(class(text, g.cluster), Class::Other | Class::SoftHyphen);
    let rest = glyphs.get(word..)?;
    // A line that starts inside a word (a word longer than a line, cut
    // before) gives the patterns the whole word, not its rest: the points
    // before the line are passed over below.
    let first = glyphs.get(..word)?.iter().rposition(|g| !in_word(g)).map_or(0, |i| i + 1);
    let from = glyphs.get(first)?.cluster;
    // The word runs to the next space, line break, dash or slash.
    let len = rest.iter().position(|g| !in_word(g)).unwrap_or(rest.len());
    let to = rest.get(len).map_or(end, |g| g.cluster);
    let s = core::str::from_utf8(text.get(from as usize..to as usize)?).ok()?;
    // Fits: an offset in the word is an offset in the chapter's text, which
    // `Glyph::cluster` holds as a u32.
    let mut points = hyphen::points(s).map(|at| from + at as u32).peekable();
    let mut width16 = before16;
    let mut found = None;
    for (k, g) in rest.get(..len)?.iter().enumerate() {
        while points.next_if(|&at| at < g.cluster).is_some() {}
        // Not before the first glyph: that's where the line starts.
        if points.next_if_eq(&g.cluster).is_some() && k > 0 {
            if width16 > room16 {
                break;
            }
            found = Some((word + k, width16));
        }
        width16 += g.advance16;
        if points.peek().is_none() || width16 > room16 {
            break;
        }
    }
    found
}

/// Draws `page` of `layout` with the text area at `area`.
pub fn draw_page<E: TextEngine, D: DrawTarget<Color = Gray4>>(
    doc: &Doc,
    layout: &Layout,
    page: usize,
    engine: &E,
    settings: &Settings,
    area: Rectangle,
    target: &mut D,
) -> Result<(), D::Error> {
    let text = doc.text.as_bytes();
    let mut glyphs = Vec::new();
    // A target clipped to some rows (a redraw under the menu) gets only the
    // lines that can ink them.
    let rows = target.bounding_box().rows();
    for line in layout.page(page) {
        let block = &doc.blocks[line.block as usize];
        let left = area.top_left.x + i32::from(line.left);
        let y = area.top_left.y + i32::from(line.baseline);
        if block.kind == BlockKind::Rule {
            let w = i32::from(line.width) / 3;
            let x = left + (i32::from(line.width) - w) / 2;
            let rule = Rectangle::new(Point::new(x, y - i32::from(line.height) / 2 + 2), Size::new(w as u32, 2));
            target.fill_solid(&rule, INK)?;
            continue;
        }
        let mut last_style = body_style(settings, Face::Regular, 0, block.kind);
        // The engine drops ink outside its band: twice the font size above
        // the baseline to once below.
        // Fits: the engine draws at most 80 px.
        let px = engine.metrics(last_style).size as i32;
        if y + px <= rows.start || y - 2 * px >= rows.end {
            continue;
        }
        let mut pen16 = (left + i32::from(line.x)) * 16;
        for (range, face, family) in doc.block_runs(block) {
            let start = range.start.max(line.text.start);
            let end = range.end.min(line.text.end);
            if start >= end {
                continue;
            }
            let style = body_style(settings, face, family, block.kind);
            last_style = style;
            glyphs.clear();
            shape(doc, engine, settings, style, start..end, &mut glyphs);
            for g in &glyphs {
                engine.draw(style, g, pen16, y, target)?;
                pen16 += g.advance16;
                if text[g.cluster as usize] == b' ' {
                    pen16 += i32::from(line.gap16);
                }
            }
        }
        if line.hyphen {
            let h = engine.hyphen(last_style);
            engine.draw(last_style, &h, pen16, y, target)?;
        }
        engine.flush(target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn indent_tenths_round_trip() {
        for t in INDENT_TENTHS {
            assert_eq!(tenths(sixteenths(t)), t, "{t}");
        }
        assert_eq!(tenths(Settings::default().indent), 14, "the design's 1.4 em");
        assert_eq!(sixteenths(14), 22);
    }

    use alloc::{format, string::String};

    use super::*;
    use crate::reader::{
        doc::DocBuilder,
        engine::FontEngine,
    };

    const AREA: Size = Size::new(604, 1108);

    fn para_doc(paragraphs: &[&str]) -> Doc {
        let mut b = DocBuilder::new();
        for p in paragraphs {
            b.start_block(Block::default());
            b.push_text(p);
        }
        b.finish()
    }

    fn line_width16(doc: &Doc, line: &Line) -> i32 {
        let mut glyphs = Vec::new();
        let style = Style { face: Face::Regular, size: 32, step: 0, family: 0 };
        FontEngine::builtin().shape(style, &doc.text[line.text.start as usize..line.text.end as usize], line.text.start, &mut glyphs);
        let spaces = glyphs.iter().filter(|g| doc.text.as_bytes()[g.cluster as usize] == b' ').count() as i32;
        glyphs.iter().map(|g| g.advance16).sum::<i32>() + spaces * i32::from(line.gap16)
    }

    #[test]
    fn lines_fit_and_justify_to_the_edge() {
        let text = "It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife. ".repeat(6);
        let doc = para_doc(&[&text]);
        let s = Settings::default();
        let l = layout(&doc, &FontEngine::builtin(), &s, AREA);
        assert!(l.lines.len() > 5);
        for (i, line) in l.lines.iter().enumerate() {
            let w = line_width16(&doc, line);
            assert!(w <= i32::from(line.width) * 16 + 16, "line {i} overflows: {w}");
            if i + 1 < l.lines.len() {
                // Justified lines reach the right edge within a pixel per space.
                assert!(w >= (i32::from(line.width) - 8) * 16, "line {i} short: {w}");
            }
            assert!(!doc.text[line.text.start as usize..line.text.end as usize].ends_with(' '));
        }
    }

    #[test]
    fn every_character_is_on_exactly_one_line() {
        let text = (0..400).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        let doc = para_doc(&[&text, "Short one.", &text]);
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), AREA);
        let mut seen = String::new();
        for line in &l.lines {
            if !seen.is_empty() {
                seen.push(' ');
            }
            seen.push_str(&doc.text[line.text.start as usize..line.text.end as usize]);
        }
        let expected = [text.as_str(), "Short one.", text.as_str()].join(" ");
        assert_eq!(seen, expected);
    }

    #[test]
    fn pages_hold_23_lines_and_offsets_map_back() {
        let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(200);
        let doc = para_doc(&[&text]);
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), AREA);
        assert!(l.page_count() > 3);
        assert_eq!(l.page(0).len(), 23);
        for line in l.page(0) {
            assert!(i32::from(line.baseline) < AREA.height as i32);
        }
        for p in 0..l.page_count() {
            assert_eq!(l.page_of(l.page_start(p)), p);
            assert_eq!(l.page_of(l.page_start(p) + 1), p);
        }
        assert_eq!(l.page_of(u32::MAX), l.page_count() - 1);
    }

    #[test]
    fn long_words_are_cut_and_soft_hyphens_break() {
        let doc = para_doc(&[&"x".repeat(200)]);
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), AREA);
        assert!(l.lines.len() > 1);
        assert_eq!(l.lines.iter().map(|li| li.text.len()).sum::<usize>(), 200);

        // A narrow column of hyphenatable words must break some at the soft
        // hyphen, and only there.
        let doc = para_doc(&["extra\u{AD}ordinarily ".repeat(30).as_str()]);
        let narrow = Size::new(420, 1108);
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), narrow);
        assert!(l.lines.iter().any(|li| li.hyphen));
        for line in &l.lines {
            let s = &doc.text[line.text.start as usize..line.text.end as usize];
            assert_eq!(line.hyphen, s.ends_with('\u{AD}'), "{s:?}");
        }
    }

    const LONG: &str = "Notwithstanding the extraordinarily uncharacteristic circumstances, the representatives of the international \
        telecommunications consortium acknowledged their responsibilities, including the institutionalization of misunderstandings. ";

    /// The lines' text joined back: with a space where a line broke at one.
    fn joined(doc: &Doc, l: &Layout) -> String {
        let mut out = String::new();
        let mut end = None;
        for line in &l.lines {
            if end.is_some_and(|e| e != line.text.start) {
                out.push(' ');
            }
            out.push_str(&doc.text[line.text.start as usize..line.text.end as usize]);
            end = Some(line.text.end);
        }
        out
    }

    #[test]
    fn english_words_hyphenate_where_they_overflow() {
        let engine = FontEngine::builtin();
        let mut doc = para_doc(&[&LONG.repeat(4)]);
        doc.english = true;
        let s = Settings::default();
        let l = layout(&doc, &engine, &s, AREA);
        let hyphen16 = engine.hyphen(Style { face: Face::Regular, size: 32, step: 0, family: 0 }).advance16;
        assert!(l.lines.iter().filter(|li| li.hyphen).count() >= 2);
        for (i, line) in l.lines.iter().enumerate() {
            let w = line_width16(&doc, line) + if line.hyphen { hyphen16 } else { 0 };
            assert!(w <= i32::from(line.width) * 16 + 16, "line {i} overflows: {w}");
            if i + 1 < l.lines.len() {
                assert!(w >= (i32::from(line.width) - 8) * 16, "line {i} isn't justified: {w}");
            }
            if line.hyphen {
                // Cut between two letters of one word.
                let before = doc.text[..line.text.end as usize].chars().next_back().unwrap();
                let after = doc.text[line.text.end as usize..].chars().next().unwrap();
                assert!(before.is_alphabetic() && after.is_alphabetic(), "line {i}: {before:?} | {after:?}");
            }
        }
        assert_eq!(joined(&doc, &l), LONG.repeat(4).trim_end(), "every character on one line");
        // Hyphenation leaves less room to spread over the spaces.
        let off = layout(&doc, &engine, &Settings { hyphenate: false, ..s }, AREA);
        assert!(off.lines.iter().all(|li| !li.hyphen));
        let gaps = |l: &Layout| l.lines.iter().map(|li| i32::from(li.gap16)).sum::<i32>();
        assert!(gaps(&l) < gaps(&off), "{} vs {}", gaps(&l), gaps(&off));
        // A book that isn't English (or doesn't say) gets no patterns.
        doc.english = false;
        assert!(layout(&doc, &engine, &s, AREA).lines.iter().all(|li| !li.hyphen));
    }

    #[test]
    fn hyphenation_off_ignores_soft_hyphens_and_patterns_leave_them_be() {
        let narrow = Size::new(420, 1108);
        let mut doc = para_doc(&["extra\u{AD}ordinarily ".repeat(30).as_str()]);
        let soft_breaks = |doc: &Doc, settings: &Settings| {
            let l = layout(doc, &FontEngine::builtin(), settings, narrow);
            for line in l.lines.iter().filter(|li| li.hyphen) {
                assert!(doc.text[..line.text.end as usize].ends_with('\u{AD}'), "only at the book's soft hyphens");
            }
            l.lines.iter().filter(|li| li.hyphen).count()
        };
        assert!(soft_breaks(&doc, &Settings::default()) > 0, "on: soft hyphens break");
        assert_eq!(soft_breaks(&doc, &Settings { hyphenate: false, ..Settings::default() }), 0, "off: they don't");
        // In English the book's soft hyphens still decide where its words break.
        doc.english = true;
        assert!(soft_breaks(&doc, &Settings::default()) > 0);
    }

    #[test]
    fn pattern_breaks_land_where_the_patterns_say() {
        let engine = FontEngine::builtin();
        let style = Style { face: Face::Regular, size: 32, step: 0, family: 0 };
        let width16 = |s: &str| {
            let mut g = Vec::new();
            engine.shape(style, s, 0, &mut g);
            g.iter().map(|g| g.advance16).sum::<i32>()
        };
        // Room for "exten-" but not "extens": ex-ten-sive breaks after "exten".
        let room = (width16("exten") + engine.hyphen(style).advance16) / 16 + 2;
        assert!(room * 16 < width16("extens"));
        let mut doc = para_doc(&["extensive"]);
        doc.english = true;
        let l = layout(&doc, &engine, &Settings::default(), Size::new(room as u32, 1108));
        let lines: Vec<(&str, bool)> = l.lines.iter().map(|li| (&doc.text[li.text.start as usize..li.text.end as usize], li.hyphen)).collect();
        assert_eq!(lines, [("exten", true), ("sive", false)]);
        // A word longer than a line breaks over several, each at a point the
        // patterns give for the whole word, never for the rest of it.
        let word = "Supercalifragilisticexpialidocious";
        let mut doc = para_doc(&[word]);
        doc.english = true;
        let l = layout(&doc, &engine, &Settings::default(), Size::new(200, 1108));
        assert!(l.lines.len() > 2, "{}", l.lines.len());
        let points: Vec<usize> = hyphen::points(word).collect();
        for line in l.lines.iter().filter(|li| li.hyphen) {
            assert!(points.contains(&(line.text.end as usize)), "{} not in {points:?}", line.text.end);
            assert!(line.text.start < line.text.end);
        }
        assert_eq!(joined(&doc, &l), word);
        // A word the book hyphenates itself gets no pattern breaks, on its
        // later lines either: there it's cut where it overflows.
        let word = "extra\u{AD}incomprehensibilitiesrepresentatives";
        let mut doc = para_doc(&[word]);
        doc.english = true;
        let l = layout(&doc, &engine, &Settings::default(), Size::new(200, 1108));
        assert!(l.lines[0].hyphen, "at the soft hyphen");
        for line in l.lines.iter().filter(|li| li.hyphen) {
            assert!(doc.text[..line.text.end as usize].ends_with('\u{AD}'), "{:?}", &doc.text[line.text.start as usize..line.text.end as usize]);
        }
    }

    #[test]
    fn headings_dont_take_pattern_hyphens() {
        let mut b = DocBuilder::new();
        b.start_block(Block { kind: BlockKind::Heading(1), ..Block::default() });
        b.push_text("Incomprehensibilities Notwithstanding Counterrevolutionary Telecommunications");
        let mut doc = b.finish();
        doc.english = true;
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), AREA);
        assert!(l.lines.len() > 1 && l.lines.iter().all(|li| !li.hyphen));
    }

    #[test]
    fn headings_keep_with_the_next_line_and_center() {
        let body = "Body text that goes on for a while. ".repeat(60);
        let mut b = DocBuilder::new();
        b.start_block(Block::default());
        b.push_text(&body);
        b.start_block(Block { kind: BlockKind::Heading(2), ..Block::default() });
        b.push_text("Chapter Two");
        b.start_block(Block::default());
        b.push_text(&body);
        let doc = b.finish();
        let l = layout(&doc, &FontEngine::builtin(), &Settings::default(), AREA);
        for p in 0..l.page_count() {
            let lines = l.page(p);
            let last = lines.last().unwrap();
            assert_ne!(doc.blocks[last.block as usize].kind, BlockKind::Heading(2), "heading ends page {p}");
        }
        let heading = l.lines.iter().find(|li| doc.blocks[li.block as usize].kind == BlockKind::Heading(2)).unwrap();
        assert!(heading.x > 100, "centered: {}", heading.x);
    }

    /// Where the last letter of `line` ends, from the text area's left edge,
    /// in 1/16 px, and the hyphen's if it has one.
    fn text_end16(doc: &Doc, line: &Line, settings: &Settings) -> i32 {
        let mut end16 = 0;
        line_glyphs(doc, line, &FontEngine::builtin(), settings, |g, pen16| {
            if g.advance16 != 0 {
                end16 = pen16 + g.advance16;
            }
        });
        end16
    }

    /// Hyphens of both kinds, Vietnamese, and faces that change inside words.
    fn spaced_doc() -> Doc {
        let mut b = DocBuilder::new();
        b.start_block(Block::default());
        b.push_text(&LONG.repeat(2));
        b.push_text("Uông Diểu nhìn ra cửa sổ, thấy những con số đếm ngược hiện lên trong võng mạc của mình. y\u{303}\u{323} ");
        b.push_text(&"extra\u{AD}ordi\u{AD}narily well-known offices—and ".repeat(6));
        for _ in 0..12 {
            b.set_face(Face::Bold);
            b.push_text("insti");
            b.set_face(Face::Italic);
            b.push_text("tutionalization ");
            b.set_face(Face::Regular);
            b.push_text("of it, ");
        }
        b.push_text(&"x".repeat(90));
        let mut doc = b.finish();
        doc.english = true;
        doc
    }

    #[test]
    fn spaced_lines_end_at_the_edge_whatever_their_last_letter() {
        let doc = spaced_doc();
        let engine = FontEngine::builtin();
        for size in [24, 32, 48] {
            let mut lines = Vec::new();
            for letter_spacing in LETTER_SPACINGS {
                for justify in [true, false] {
                    let s = Settings { size, letter_spacing, justify, ..Settings::default() };
                    let l = layout(&doc, &engine, &s, AREA);
                    assert!(l.lines.iter().any(|li| li.hyphen));
                    for (i, line) in l.lines.iter().enumerate() {
                        let what = format!("line {i} at {size} px, {letter_spacing} px apart");
                        let (end16, edge16) = (text_end16(&doc, line, &s), i32::from(line.width) * 16);
                        // A break inside a word drops the kerning over it,
                        // with no letter spacing too: 1.3 px at 48 px.
                        assert!(end16 <= edge16 + size as i32 / 2, "{what} overflows: {end16} of {edge16}");
                        let words = &doc.text[line.text.start as usize..line.text.end as usize];
                        if justify && i + 1 < l.lines.len() && words.contains(' ') {
                            // The rest that the spaces can't share evenly.
                            let rest16 = words.matches(' ').count() as i32 + 16;
                            assert!(end16 > edge16 - rest16, "{what} ends short: {end16} of {edge16}");
                        }
                    }
                    assert_eq!(l.lines.last().map(|li| li.text.end), Some(doc.text.len() as u32));
                    if justify {
                        lines.push(l.lines.len());
                    }
                }
            }
            assert!(lines.is_sorted() && lines[0] < lines[6], "more space, more lines: {lines:?}");
        }
    }

    #[test]
    fn a_line_has_room_for_its_last_letter_without_the_space_behind_it() {
        // As wide as the word: it fits, though the space behind its last
        // letter doesn't. A soft hyphen, a break and a space after it
        // change nothing.
        let s = Settings { letter_spacing: 6, indent: 0, ..Settings::default() };
        let engine = FontEngine::builtin();
        let style = Style { face: Face::Regular, size: 32, step: 0, family: 0 };
        let mut glyphs = Vec::new();
        engine.shape_apart(style, "minimum", 0, &mut glyphs);
        let width16 = glyphs.iter().map(|g| g.advance16).sum::<i32>() + 6 * 6 * 16;
        let width = Size::new(width16.unsigned_abs().div_ceil(16), 1108);
        for text in ["minimum", "minimum\u{AD}", "minimum\u{200B}", "minimum minimum", "minimum\u{AD} minimum"] {
            let doc = para_doc(&[text]);
            let l = layout(&doc, &engine, &s, width);
            assert_eq!(l.lines.len(), text.matches('u').count(), "{text:?}: {:?}", l.lines);
        }
        let narrow = Size::new(width.width - 1, 1108);
        assert_eq!(layout(&para_doc(&["minimum"]), &engine, &s, narrow).lines.len(), 2);
    }

    #[test]
    fn spaced_headings_are_centered_on_their_letters() {
        let mut b = DocBuilder::new();
        for align in [None, Some(TextAlign::Right)] {
            b.start_block(Block { kind: BlockKind::Heading(1), align, ..Block::default() });
            b.push_text("Chương một: The Office");
        }
        let doc = b.finish();
        for letter_spacing in LETTER_SPACINGS {
            let s = Settings { letter_spacing, ..Settings::default() };
            let l = layout(&doc, &FontEngine::builtin(), &s, AREA);
            let [center, right] = &l.lines[..] else { panic!("one line each") };
            let after = |line: &Line| i32::from(line.width) - text_end16(&doc, line, &s) / 16;
            assert!((after(center) - i32::from(center.x)).abs() <= 1, "{letter_spacing}: {} before, {} after", center.x, after(center));
            assert!((0..=1).contains(&after(right)), "{letter_spacing}: {} after", after(right));
        }
    }

    #[test]
    fn a_new_letter_spacing_keeps_the_glyphs_drawn_before() {
        /// Takes the ink and keeps none.
        struct Nowhere;
        impl OriginDimensions for Nowhere {
            fn size(&self) -> Size {
                Size::new(684, 1216)
            }
        }
        impl DrawTarget for Nowhere {
            type Color = Gray4;
            type Error = core::convert::Infallible;
            fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
                pixels.into_iter().for_each(drop);
                Ok(())
            }
        }
        // No ligatures in it, so every spacing draws the same glyphs.
        let doc = para_doc(&["It is a truth universally acknowledged, Tiếng Việt."]);
        let engine = FontEngine::builtin();
        let draw = |letter_spacing| {
            let s = Settings { letter_spacing, ..Settings::default() };
            let l = layout(&doc, &engine, &s, AREA);
            let Ok(()) = draw_page(&doc, &l, 0, &engine, &s, Rectangle::new(Point::new(40, 52), AREA), &mut Nowhere);
        };
        draw(0);
        let drawn = engine.rasterized();
        draw(2);
        let shaped = engine.shaped();
        draw(5);
        draw(0);
        assert_eq!(engine.shaped(), shaped, "another spacing shapes nothing again");
        if crate::glyphcache::IMPLEMENTED {
            assert_eq!(engine.rasterized(), drawn);
        }
    }

    #[test]
    fn lines_stay_small() {
        assert!(core::mem::size_of::<Line>() <= 28);
    }

    #[test]
    fn empty_doc_has_one_page() {
        let l = layout(&Doc::default(), &FontEngine::builtin(), &Settings::default(), AREA);
        assert_eq!(l.page_count(), 1);
        assert!(l.page(0).is_empty());
        assert_eq!(l.page_of(5), 0);
    }
}
