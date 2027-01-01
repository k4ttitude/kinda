//! One chapter of a book, ready for layout: its text, composed (NFC), as
//! blocks (paragraphs, headings, list items) of runs in one face each. TXT
//! and EPUB both parse into this.

use alloc::{string::String, vec::Vec};
use core::ops::Range;

use super::nfc;

/// A typeface style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Regular,
    Italic,
    Bold,
    BoldItalic,
}

impl Face {
    /// Index into a font family's `[regular, italic, bold, bold italic]`.
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn new(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Face::Regular,
            (false, true) => Face::Italic,
            (true, false) => Face::Bold,
            (true, true) => Face::BoldItalic,
        }
    }

    pub const fn is_bold(self) -> bool {
        matches!(self, Face::Bold | Face::BoldItalic)
    }

    pub const fn is_italic(self) -> bool {
        matches!(self, Face::Italic | Face::BoldItalic)
    }
}

/// What a block is, which sets its spacing and size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockKind {
    #[default]
    Paragraph,
    /// A heading, level 1 (largest) to 6.
    Heading(u8),
    /// A list item; its marker ("•", "3.") starts its text.
    ListItem,
    /// A horizontal rule (`<hr>`): space with a short line.
    Rule,
}

/// Horizontal alignment of a block's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

/// One block: a byte range of `Doc::text` and how to lay it out. Lengths are
/// in 1/16 em of the body size, so they follow the font size setting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    /// Its text in `Doc::text`.
    pub text: Range<u32>,
    /// Its runs in `Doc::runs`.
    pub runs: Range<u32>,
    /// `None`: the reader's setting (justified or left).
    pub align: Option<TextAlign>,
    /// Extra left margin (quotes, lists, CSS `margin-left`), 1/16 em.
    pub margin_left: u16,
    /// Extra right margin, 1/16 em.
    pub margin_right: u16,
    /// First-line indent in 1/16 em; `None`: the reader's setting for
    /// paragraphs that follow a paragraph, no indent for anything else.
    pub indent: Option<i16>,
    /// Space above, in 1/16 line; the reader drops it at the top of a page.
    pub space_before: u16,
}

/// A run of text in one face, from `start` to the next run's start (or the
/// block's end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: u32,
    pub face: Face,
    /// The book's embedded font family (`css::FontFace::family`), or 0 for
    /// the reader's font.
    pub family: u8,
}

/// A chapter, laid out from `blocks` over `text`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub text: String,
    pub blocks: Vec<Block>,
    pub runs: Vec<Run>,
    /// Byte offsets of the element ids the contents point at (EPUB `#id`).
    pub anchors: Vec<(String, u32)>,
    /// Some text came from the book itself, not only image descriptions.
    pub has_text: bool,
    /// The book is in English (EPUB `dc:language`), so the English
    /// hyphenation patterns apply. A TXT doesn't say, so it gets none.
    pub english: bool,
}

impl Doc {
    /// Where element id `id` starts in the text, if the parser kept it.
    pub fn anchor(&self, id: &str) -> Option<u32> {
        self.anchors.iter().find(|(a, _)| a == id).map(|&(_, at)| at)
    }

    pub fn block_text(&self, block: &Block) -> &str {
        &self.text[block.text.start as usize..block.text.end as usize]
    }

    /// The runs of `block` as (byte range in `text`, face, font family).
    pub fn block_runs(&self, block: &Block) -> impl Iterator<Item = (Range<u32>, Face, u8)> + '_ {
        let runs = &self.runs[block.runs.start as usize..block.runs.end as usize];
        let end = block.text.end;
        runs.iter().enumerate().map(move |(i, run)| {
            let next = runs.get(i + 1).map_or(end, |r| r.start);
            (run.start..next, run.face, run.family)
        })
    }

}

/// The longest block, in bytes. A longer paragraph (a TXT file without line
/// breaks, a book in one `<p>`) continues in a new block at a space, so
/// shaping a block never needs more than about 200 KB of glyphs.
pub const MAX_BLOCK: usize = 16 << 10;

/// Builds a `Doc` from text pushed in reading order. Whitespace inside a
/// block collapses to single spaces, as HTML does, and text is composed.
#[derive(Default)]
pub struct DocBuilder {
    doc: Doc,
    /// The block being filled, if any text came since it started.
    open: Option<Block>,
    /// Style for the next block.
    next: Block,
    face: Face,
    family: u8,
    /// The last character pushed into the open block was a space.
    space: bool,
    /// Anchors waiting for the next text, which is where they point.
    anchors: Vec<String>,
    /// Text pushed now is an image description (`push_alt`).
    alt: bool,
}

impl DocBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets how the next block looks; ends the open block.
    pub fn start_block(&mut self, style: Block) {
        self.end_block();
        self.next = style;
    }

    /// The face of text pushed from now on.
    pub fn set_face(&mut self, face: Face) {
        self.face = face;
    }

    pub fn face(&self) -> Face {
        self.face
    }

    /// The font family of text pushed from now on (`Run::family`).
    pub fn set_family(&mut self, family: u8) {
        self.family = family;
    }

    /// Appends text, collapsing whitespace. Text before any `start_block`
    /// goes into a paragraph.
    pub fn push_text(&mut self, s: &str) {
        for (i, piece) in s.split(is_collapsible).enumerate() {
            if i > 0 {
                self.space = self.open.is_some() || self.space;
            }
            if !piece.is_empty() {
                match &self.open {
                    // The paragraph continues in a block just like it, but
                    // with no indent and no space above.
                    Some(open) if open.text.len() >= MAX_BLOCK => {
                        let cont = Block { indent: Some(0), space_before: 0, ..open.clone() };
                        let style = core::mem::replace(&mut self.next, cont);
                        self.end_block();
                        self.push_raw(piece);
                        self.next = style;
                    }
                    _ => self.push_raw(piece),
                }
            }
        }
    }

    /// Appends text as it is (no whitespace collapsing), such as one line of
    /// a TXT file.
    pub fn push_raw(&mut self, piece: &str) {
        let block = self.open.get_or_insert_with(|| {
            let start = self.doc.text.len() as u32;
            let runs = self.doc.runs.len() as u32;
            Block { text: start..start, runs: runs..runs, ..self.next.clone() }
        });
        if core::mem::take(&mut self.space) && block.text.end > block.text.start {
            self.doc.text.push(' ');
        }
        let start = self.doc.text.len() as u32;
        if self.doc.runs.len() as u32 == block.runs.start || self.doc.runs.last().is_none_or(|r| (r.face, r.family) != (self.face, self.family)) {
            self.doc.runs.push(Run { start, face: self.face, family: self.family });
        }
        for id in self.anchors.drain(..) {
            self.doc.anchors.push((id, start));
        }
        self.doc.has_text |= !self.alt;
        nfc::push_composed(&mut self.doc.text, piece);
        block.text.end = self.doc.text.len() as u32;
        block.runs.end = self.doc.runs.len() as u32;
    }

    /// Points anchor `id` at the next text pushed (after any space before it).
    pub fn anchor(&mut self, id: String) {
        self.anchors.push(id);
    }

    /// An image's description, inline: "[A map]" in italics. It doesn't
    /// count as the book's own text (`Doc::has_text`).
    pub fn push_alt(&mut self, alt: &str) {
        let face = self.face;
        self.face = Face::new(face.is_bold(), true);
        self.alt = true;
        self.push_text("[");
        self.push_raw(alt.trim());
        self.push_raw("]");
        self.alt = false;
        self.face = face;
    }

    /// A forced line break (`<br>`) inside the open block.
    pub fn line_break(&mut self) {
        if self.open.is_some() {
            self.space = false;
            self.push_raw("\n");
        }
    }

    /// How long the chapter's text is so far, in bytes.
    pub fn text_len(&self) -> u32 {
        // Fits: a chapter is a few MB at most (`MAX_CHAPTER`).
        self.doc.text.len() as u32
    }

    /// Ends the open block. Empty blocks are dropped, but the space they
    /// asked for carries over to the next block.
    pub fn end_block(&mut self) {
        self.space = false;
        if let Some(mut block) = self.open.take() {
            // Trailing whitespace and line breaks add nothing.
            let trimmed = self.doc.text.trim_end_matches([' ', '\n']).len() as u32;
            let trimmed = trimmed.max(block.text.start);
            self.doc.text.truncate(trimmed as usize);
            block.text.end = trimmed;
            // Runs that start at or after the end are empty.
            while block.runs.end > block.runs.start && self.doc.runs[block.runs.end as usize - 1].start >= trimmed {
                self.doc.runs.pop();
                block.runs.end -= 1;
            }
            if block.text.is_empty() {
                self.doc.runs.truncate(block.runs.start as usize);
            } else {
                self.doc.blocks.push(block);
            }
        }
    }

    /// A block with no text (a rule).
    pub fn push_empty(&mut self, kind: BlockKind, space_before: u16) {
        self.end_block();
        let at = self.doc.text.len() as u32;
        let runs = self.doc.runs.len() as u32;
        for id in self.anchors.drain(..) {
            self.doc.anchors.push((id, at));
        }
        self.doc.blocks.push(Block { kind, text: at..at, runs: runs..runs, space_before, ..Block::default() });
    }

    pub fn finish(mut self) -> Doc {
        self.end_block();
        // Anchors after the last text point at the end.
        let end = self.doc.text.len() as u32;
        self.doc.anchors.extend(self.anchors.drain(..).map(|id| (id, end)));
        self.doc
    }
}

/// HTML's collapsible whitespace (not the no-break space).
fn is_collapsible(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_collapses_and_blocks_split() {
        let mut b = DocBuilder::new();
        b.push_text("  Hello \n  world ");
        b.start_block(Block { kind: BlockKind::Heading(2), ..Block::default() });
        b.push_text("Title");
        let doc = b.finish();
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.block_text(&doc.blocks[0]), "Hello world");
        assert_eq!(doc.block_text(&doc.blocks[1]), "Title");
        assert_eq!(doc.blocks[1].kind, BlockKind::Heading(2));
    }

    #[test]
    fn faces_make_runs() {
        let mut b = DocBuilder::new();
        b.push_text("a ");
        b.set_face(Face::Italic);
        b.push_text("b");
        b.set_face(Face::Regular);
        b.push_text(" c");
        let doc = b.finish();
        let runs: Vec<_> = doc.block_runs(&doc.blocks[0]).map(|(r, f, _)| (&doc.text[r.start as usize..r.end as usize], f)).collect();
        // The space between runs ends the run before it.
        assert_eq!(runs, [("a ", Face::Regular), ("b ", Face::Italic), ("c", Face::Regular)]);
    }

    #[test]
    fn empty_blocks_vanish_and_text_is_composed() {
        let mut b = DocBuilder::new();
        b.start_block(Block::default());
        b.push_text("   ");
        b.start_block(Block::default());
        b.push_text("Vie\u{323}\u{302}t");
        let doc = b.finish();
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.block_text(&doc.blocks[0]), "Việt");
    }

    #[test]
    fn huge_paragraphs_split_at_a_space() {
        let mut b = DocBuilder::new();
        b.start_block(Block { indent: Some(8), ..Block::default() });
        b.push_text(&"word ".repeat(10_000));
        let doc = b.finish();
        assert!(doc.blocks.len() > 2);
        for block in &doc.blocks {
            assert!(block.text.len() <= MAX_BLOCK + 8);
        }
        assert_eq!(doc.blocks[0].indent, Some(8));
        assert_eq!(doc.blocks[1].indent, Some(0), "a continuation has no indent");
        let joined: alloc::vec::Vec<&str> = doc.blocks.iter().map(|b| doc.block_text(b)).collect();
        assert_eq!(joined.join(" "), "word ".repeat(10_000).trim_end());
    }
}
