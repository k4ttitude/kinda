//! Lines and pages of an entry in the panel.

use alloc::vec::Vec;
use core::ops::Range;

use super::entry::{Face, Para, Text};
use crate::gfx::text::{BOLD_26, BOLD_30, Font, REGULAR_30};

/// A line of text: 30 px at 1.45, as in the mockups.
pub const LINE: i32 = 44;
/// A heading's line, with the space under it.
const HEADING: i32 = 46;
/// Space above a heading that isn't at a page's top.
const HEADING_GAP: i32 = 14;
/// Space between paragraphs.
const PARA_GAP: i32 = 14;
/// One level of indent: the room for a number.
const INDENT: i32 = 44;

/// The font of `face`. Italic is the regular one, leaned as it's drawn.
pub const fn font(face: Face, heading: bool) -> &'static Font {
    match face {
        Face::Bold if heading => &BOLD_26,
        Face::Bold => &BOLD_30,
        Face::Regular | Face::Italic => &REGULAR_30,
    }
}

/// A piece of a line in one face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// From the panel's text margin, px.
    pub x: i32,
    pub face: Face,
    pub text: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Space above it, unless it's the first of a page.
    pub gap: i32,
    pub height: i32,
    pub heading: bool,
    /// Where the marker goes, and what it is (empty: none).
    pub marker: (i32, Range<usize>),
    /// Its pieces in `Flow::pieces`.
    pub pieces: Range<usize>,
}

/// The lines of an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub lines: Vec<Line>,
    pub pieces: Vec<Piece>,
}

/// The lines of one page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// A heading from a page before, shown again: these lines go on under it.
    pub heading: Option<usize>,
    pub lines: Range<usize>,
}

/// A word, or the part of one in one face.
struct Atom {
    face: Face,
    text: Range<usize>,
    /// A space goes before it.
    space: bool,
}

/// The words of `para`.
fn atoms<'t>(text: &'t Text, para: &Para) -> impl Iterator<Item = Atom> + 't {
    let mut space = false;
    text.spans.get(para.spans.clone()).unwrap_or_default().iter().flat_map(move |span| {
        let s = text.text.get(span.text.clone()).unwrap_or_default();
        s.split_inclusive(' ').scan(span.text.start, move |at, word| {
            let from = *at;
            *at += word.len();
            let spaced = core::mem::replace(&mut space, word.ends_with(' '));
            let end = from + word.trim_end_matches(' ').len();
            Some(Atom { face: span.face, text: from..end, space: spaced })
        })
    })
}

impl Flow {
    /// Breaks `text` into lines of at most `width` px.
    pub fn new(text: &Text, width: i32) -> Self {
        let mut flow = Self::default();
        for para in &text.paras {
            flow.para(text, para, width);
        }
        flow
    }

    fn para(&mut self, text: &Text, para: &Para, width: i32) {
        let left = i32::from(para.indent) * INDENT;
        let width16 = (width - left) * 16;
        let height = if para.heading { HEADING } else { LINE };
        let gap = match para {
            Para { heading: true, .. } => PARA_GAP + HEADING_GAP,
            Para { tight: true, .. } => 0,
            Para { .. } => PARA_GAP,
        };
        let first = self.lines.len();
        let new_line = |flow: &mut Self| {
            let n = flow.pieces.len();
            let (gap, marker) = if flow.lines.len() == first { (gap, para.marker.clone()) } else { (0, 0..0) };
            flow.lines.push(Line { gap, height, heading: para.heading, marker: (left - INDENT, marker), pieces: n..n });
        };
        new_line(self);
        let mut x16 = 0;
        // A space at the end of one span belongs to the next one's word.
        let mut spaced = false;
        for atom in atoms(text, para) {
            let space = core::mem::take(&mut spaced) || atom.space;
            if atom.text.is_empty() {
                spaced = space;
                continue;
            }
            let font = font(atom.face, para.heading);
            let word = text.text.get(atom.text.clone()).unwrap_or_default();
            let space16 = if space && x16 > 0 { font.width16(" ") } else { 0 };
            let word16 = font.width16(word);
            if x16 > 0 && x16 + space16 + word16 > width16 {
                new_line(self);
                x16 = 0;
            } else if space16 > 0 {
                x16 += space16;
            }
            // A word longer than a line is cut where it overflows.
            let mut rest = atom.text.clone();
            loop {
                let s = text.text.get(rest.clone()).unwrap_or_default();
                let (fits, used16) = fitting(font, s, width16 - x16);
                self.piece(text, left, x16, atom.face, rest.start..rest.start + fits, space16 > 0);
                x16 += used16;
                rest.start += fits;
                if rest.is_empty() {
                    break;
                }
                new_line(self);
                x16 = 0;
            }
        }
    }

    /// Adds a word to the last line, in the piece before it if the face is
    /// the same: a piece is drawn as one string, spaces and all.
    fn piece(&mut self, text: &Text, left: i32, x16: i32, face: Face, at: Range<usize>, space: bool) {
        let Some(line) = self.lines.last_mut() else { return };
        let joins = |p: &Piece| p.face == face && text.text.get(p.text.end..at.start) == Some(if space { " " } else { "" });
        match self.pieces.last_mut() {
            Some(last) if !line.pieces.is_empty() && joins(last) => last.text.end = at.end,
            _ => {
                self.pieces.push(Piece { x: left + (x16 + 8) / 16, face, text: at });
                line.pieces.end = self.pieces.len();
            }
        }
    }

    /// The height of all lines on one page.
    pub fn height(&self) -> i32 {
        self.lines.iter().enumerate().map(|(i, l)| l.height + if i == 0 { 0 } else { l.gap }).sum()
    }

    /// Splits the lines into pages of `height` px. A heading stays with the
    /// line after it, and is shown again where its text goes on.
    pub fn pages(&self, height: i32) -> Vec<Page> {
        let mut pages = Vec::new();
        let mut from = 0;
        let mut heading = None;
        while from < self.lines.len() {
            // Its own headings replace one from before.
            let repeated = heading.filter(|_| self.lines.get(from).is_some_and(|l| !l.heading));
            let repeated = repeated.filter(|_| height >= HEADING + LINE);
            let mut y = if repeated.is_some() { HEADING } else { 0 };
            let mut end = from;
            while let Some(line) = self.lines.get(end) {
                let gap = if end == from { 0 } else { line.gap };
                if y + gap + line.height > height {
                    break;
                }
                y += gap + line.height;
                end += 1;
            }
            // At least one line, even in a panel too low for it.
            end = end.max(from + 1);
            let heading_last = |end: usize| self.lines.get(end - 1).is_some_and(|l| l.heading);
            while end < self.lines.len() && end > from + 1 && heading_last(end) {
                end -= 1;
            }
            pages.push(Page { heading: repeated, lines: from..end });
            heading = (from..end).rev().find(|&i| self.lines.get(i).is_some_and(|l| l.heading)).or(heading);
            from = end;
        }
        pages
    }
}

/// The bytes of `s` that fit in `room16`, at least one character, and their
/// width. It looks no further than they go: a definition in Chinese is one
/// word of many lines.
fn fitting(font: &Font, s: &str, room16: i32) -> (usize, i32) {
    let mut used16 = 0;
    let mut prev = None;
    for (i, c) in s.char_indices() {
        let next16 = used16 + prev.map_or(0, |p| font.kern16(p, c)) + font.width16(c.encode_utf8(&mut [0; 4]));
        if next16 > room16 && i > 0 {
            return (i, used16);
        }
        used16 = next16;
        prev = Some(c);
    }
    (s.len(), used16)
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String};

    use super::*;

    const WIDTH: i32 = 616;

    fn text(html: &str) -> Text {
        let mut t = Text::default();
        t.add(html.as_bytes(), "h", "");
        t
    }

    fn shown(t: &Text, f: &Flow, lines: Range<usize>) -> Vec<String> {
        let line = |l: &Line| f.pieces[l.pieces.clone()].iter().map(|p| &t.text[p.text.clone()]).collect::<Vec<_>>().join("|");
        f.lines[lines].iter().map(line).collect()
    }

    #[test]
    fn lines_fit_and_lose_nothing() {
        let words = "To accept or admit that <i>something</i> is <b>true</b> and never to say other<i>wise</i>. ".repeat(20);
        let t = text(&format!("<ol><li>{words}</li></ol>{}", "x".repeat(300)));
        let f = Flow::new(&t, WIDTH);
        for l in &f.lines {
            let last = &f.pieces[l.pieces.end - 1];
            let end = last.x + font(last.face, false).width(&t.text[last.text.clone()]);
            assert!(end <= WIDTH + 2, "{end}: {:?}", &t.text[last.text.clone()]);
        }
        let all: String = f.pieces.iter().map(|p| &t.text[p.text.clone()]).collect();
        let squeeze = |s: &str| s.chars().filter(|c| *c != ' ').collect::<String>();
        assert_eq!(squeeze(&all), squeeze(t.text.trim_start_matches('1')));
        assert_eq!((f.lines[0].marker.0, f.pieces[0].x), (0, INDENT));
        // A word split between faces breaks as one or stays together.
        assert!(shown(&t, &f, 0..f.lines.len()).iter().all(|l| !l.starts_with(' ') && !l.ends_with(' ')));
    }

    #[test]
    fn pages_hold_every_line_once_and_repeat_the_heading() {
        let mut t = Text::default();
        t.heading("noun");
        t.add("<ol><li>one</li><li>two</li><li>three</li></ol>".as_bytes(), "h", "");
        t.heading("verb");
        t.add(b"four", "h", "");
        let f = Flow::new(&t, WIDTH);
        assert_eq!(f.pages(f.height()).len(), 1, "all of it fits its own height");
        assert!(f.pages(f.height() - 1).len() > 1);
        for height in (0..700).step_by(7) {
            let pages = f.pages(height);
            let mut next = 0;
            for p in &pages {
                assert_eq!(p.lines.start, next);
                next = p.lines.end;
                let used: i32 = p.lines.clone().map(|i| f.lines[i].height + if i == p.lines.start { 0 } else { f.lines[i].gap }).sum();
                let used = used + if p.heading.is_some() { HEADING } else { 0 };
                assert!(used <= height || p.lines.len() == 1, "{height}: {p:?}");
                let last = &f.lines[p.lines.end - 1];
                assert!(!last.heading || p.lines.len() == 1, "{height}: a heading ends {p:?}");
            }
            assert_eq!(next, f.lines.len());
        }
        let pages = f.pages(HEADING + 2 * LINE + PARA_GAP * 2);
        assert_eq!(pages[0], Page { heading: None, lines: 0..3 });
        assert_eq!(pages[1].heading, Some(0), "\"noun\" again over \"three\"");
        assert_eq!(Flow::default().pages(100), []);
    }
}
