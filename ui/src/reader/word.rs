//! The word under a finger on the page shown, for the dictionary: which one
//! it is, where it stands, and how much room there is around it.
//!
//! All of it comes from the layout the page was drawn from. It runs when a
//! word is held, never on a page turn.

use alloc::vec::Vec;
use core::{convert::Infallible, ops::Range};

use embedded_graphics::{
    pixelcolor::Gray4,
    prelude::*,
    primitives::Rectangle,
};

use super::{Reader, layout, nfc};
use crate::{SCREEN_SIZE, gfx::{PAPER, inverted}};

/// How far past a line's text a finger still means its last word, in px.
const REACH_PX: i32 = 12;
/// The black around a marked word, left and right, in px.
const PAD_PX: i32 = 4;
/// The columns left out of a mark's corners, from its top or bottom row
/// inwards: the design's 4 px corner.
const CORNER: [i32; 3] = [3, 1, 1];
/// The most text taken for one word, in characters to each side of the finger.
const MAX_WORD: usize = 256;

/// A word on the page, as byte ranges of the chapter's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// With everything a hyphen joins: "well-known".
    pub whole: Range<u32>,
    /// The part under the finger: "known".
    pub part: Range<u32>,
}

/// Where a word stands on the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// A box on each line it's on, on screen.
    pub boxes: Vec<Rectangle>,
    /// The lines of the page it's on.
    pub lines: Range<usize>,
}

/// The rows free for a panel, on screen, with a word's lines and one more
/// line left visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// A panel at the top may end here.
    pub above: i32,
    /// A panel at the bottom may start here.
    pub below: i32,
}

/// Whether `c` belongs to a word, wherever it stands in it.
fn in_word(c: char) -> bool {
    c.is_alphanumeric() || nfc::is_mark(c) || matches!(c, '\'' | '’' | '\u{AD}' | '\u{200B}'..='\u{200D}') || is_hyphen(c)
}

const fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

/// The run of characters around byte `at` of `text` that `belongs` accepts,
/// without what isn't a letter or digit at its ends. `None` if that leaves
/// nothing.
fn run(text: &str, at: usize, belongs: impl Fn(char) -> bool) -> Option<Range<usize>> {
    let (before, after) = text.split_at_checked(at)?;
    let from = at - before.chars().rev().take_while(|&c| belongs(c)).take(MAX_WORD).map(char::len_utf8).sum::<usize>();
    let to = at + after.chars().take_while(|&c| belongs(c)).take(MAX_WORD).map(char::len_utf8).sum::<usize>();
    let word = text.get(from..to)?;
    let ends = |c: char| !c.is_alphanumeric() && !nfc::is_mark(c);
    let from = from + (word.len() - word.trim_start_matches(ends).len());
    let to = from + word.trim_matches(ends).len();
    (from < to).then_some(from..to)
}

/// A place in the word meant by the character at `at`: `at` itself, or if
/// that's punctuation, an edge of the word it touches. An opening quote right
/// before a letter means the word after it (`said—“It`); else the word before
/// comes first (`thing,”`), then the one after (`(“It`).
fn beside_word(text: &str, at: usize) -> Option<usize> {
    let (before, after) = text.split_at_checked(at)?;
    let letter = |c: char| c.is_alphanumeric() || nfc::is_mark(c);
    let mut next = after.chars();
    let opens = next.next().is_some_and(|c| !in_word(c) && !c.is_whitespace()) && next.as_str().starts_with(letter);
    if opens && !before.ends_with(letter) {
        return Some(text.len() - next.as_str().len());
    }
    if run(text, at, in_word).is_some() {
        return Some(at);
    }
    let punctuation = |c: char| !letter(c) && !c.is_whitespace();
    let before = before.trim_end_matches(punctuation);
    if before.ends_with(letter) {
        return Some(before.len());
    }
    let after = after.trim_start_matches(punctuation);
    after.starts_with(letter).then(|| text.len() - after.len())
}

impl Reader {
    /// The lines of the page and the rows each takes on screen.
    fn line_rows(&self) -> impl Iterator<Item = Range<i32>> + '_ {
        let top = self.area().top_left.y;
        self.layout.page(self.page).iter().map(move |line| {
            let rows = layout::line_rows(&self.doc, line, &*self.engine, &self.settings);
            rows.start + top..rows.end + top
        })
    }

    /// The word at `point` of the screen. A space between two words belongs
    /// to the nearer one, and punctuation to the word it touches; `None` past
    /// a line's text and between paragraphs.
    pub fn word_at(&self, point: Point) -> Option<Held> {
        let i = self.line_rows().position(|rows| rows.contains(&point.y))?;
        let line = self.layout.page(self.page).get(i)?;
        let x16 = (point.x - self.area().top_left.x) * 16;
        // The glyph whose middle is nearest, spaces aside.
        let mut nearest: Option<(i32, u32)> = None;
        layout::line_glyphs(&self.doc, line, &*self.engine, &self.settings, |g, pen16| {
            let blank = g.advance16 == 0 || self.doc.text.get(g.cluster as usize..).is_some_and(|t| t.starts_with(char::is_whitespace));
            let off = (pen16 - x16).max(x16 - pen16 - g.advance16).max(0);
            if !blank && nearest.is_none_or(|(best, _)| off < best) {
                nearest = Some((off, g.cluster));
            }
        });
        let (off, cluster) = nearest?;
        let widest_space = i32::from(line.gap16) + 16 * (REACH_PX + i32::from(self.settings.letter_spacing));
        if off > widest_space {
            return None;
        }
        let block = self.doc.blocks.get(line.block as usize)?;
        let text = self.doc.text.get(block.text.start as usize..block.text.end as usize)?;
        // The hyphen a break adds has the line's end, where the word goes on.
        let at = (cluster as usize).checked_sub(block.text.start as usize)?.min(text.len());
        let at = beside_word(text, at)?;
        let whole = run(text, at, in_word)?;
        let part = run(text, at, |c| in_word(c) && !is_hyphen(c)).unwrap_or_else(|| whole.clone());
        // Fits: the chapter's text is indexed with 32 bits.
        let range = |r: Range<usize>| r.start as u32 + block.text.start..r.end as u32 + block.text.start;
        Some(Held { whole: range(whole), part: range(part) })
    }

    /// The chapter's text in `range`.
    pub fn text(&self, range: &Range<u32>) -> &str {
        self.doc.text.get(range.start as usize..range.end as usize).unwrap_or_default()
    }

    /// Where the word `range` stands on the page. A word that goes on over
    /// the page's end has only its part here.
    pub fn marks(&self, range: &Range<u32>) -> Marks {
        let mut marks = Marks::default();
        let left = self.area().top_left.x;
        for (i, line) in self.layout.page(self.page).iter().enumerate() {
            if line.text.end <= range.start || line.text.start >= range.end {
                continue;
            }
            let mut ends: Option<(i32, i32)> = None;
            layout::line_glyphs(&self.doc, line, &*self.engine, &self.settings, |g, pen16| {
                if range.contains(&g.cluster) && g.cluster <= line.text.end {
                    let (from, to) = ends.unwrap_or((pen16, pen16));
                    ends = Some((from.min(pen16), to.max(pen16 + g.advance16)));
                }
            });
            let Some((from, to)) = ends else { continue };
            // No room on a side where a comma or a quote touches the word:
            // black would cut through it.
            let touches = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
            let before = self.doc.text.get(line.text.start as usize..range.start as usize).and_then(|t| t.chars().next_back());
            let after = self.doc.text.get(range.end as usize..line.text.end as usize).and_then(|t| t.chars().next());
            let pad = |touches: bool| if touches { 0 } else { PAD_PX };
            let (from, to) = (left + from.div_euclid(16) - pad(touches(before)), left + (to + 15).div_euclid(16) + pad(touches(after)));
            let (from, to) = (from.max(0), to.min(SCREEN_SIZE.width as i32));
            // `max(0)` makes the casts exact.
            let rows = layout::mark_rows(&self.doc, line, &*self.engine, &self.settings);
            let size = Size::new((to - from).max(0) as u32, rows.len() as u32);
            marks.boxes.push(Rectangle::new(Point::new(from, self.area().top_left.y + rows.start), size));
            marks.lines = if marks.lines.is_empty() { i..i + 1 } else { marks.lines.start..i + 1 };
        }
        marks
    }

    /// The room for a panel around the page's lines `lines`: those and one
    /// more toward the panel stay visible.
    pub fn room(&self, lines: &Range<usize>) -> Room {
        let mut room = Room { above: 0, below: SCREEN_SIZE.height as i32 };
        for (i, rows) in self.line_rows().enumerate() {
            if i + 1 == lines.start || i == lines.start && i == 0 {
                room.above = rows.start;
            }
            if i <= lines.end {
                room.below = rows.end;
            }
        }
        room
    }

    /// The row nearest to `y` where a panel's edge cuts no line of text: at
    /// `y`, or, inside a line, at that line's top (`up`) or bottom.
    pub fn free_edge(&self, y: i32, up: bool) -> i32 {
        self.line_rows().find(|rows| rows.start < y && y < rows.end).map_or(y, |rows| if up { rows.start } else { rows.end })
    }

    /// Draws the page again inside `boxes`, white on black.
    ///
    /// # Errors
    ///
    /// The target's.
    pub fn draw_marked<D: DrawTarget<Color = Gray4>>(&self, boxes: &[Rectangle], target: &mut D) -> Result<(), D::Error> {
        let mut to = To { target, result: Ok(()) };
        self.draw_inverted(boxes, &mut to);
        to.result
    }

    /// `draw_marked`, compiled once for all targets: drawing a page takes
    /// about 3 KB of code for each.
    fn draw_inverted(&self, boxes: &[Rectangle], to: &mut dyn Sink) {
        for &area in boxes {
            let mut inside = Inverted { to: &mut *to, area };
            let Ok(()) = inside.fill_solid(&area, PAPER);
            let Ok(()) = self.draw(&mut inside);
        }
    }
}

/// Where a marked word's pixels go.
trait Sink {
    fn pixels(&mut self, pixels: &[Pixel<Gray4>]);
    fn fill(&mut self, area: &Rectangle, color: Gray4);
}

/// A target, until its first error.
struct To<'t, D: DrawTarget> {
    target: &'t mut D,
    result: Result<(), D::Error>,
}

impl<D: DrawTarget<Color = Gray4>> Sink for To<'_, D> {
    fn pixels(&mut self, pixels: &[Pixel<Gray4>]) {
        if self.result.is_ok() {
            self.result = self.target.draw_iter(pixels.iter().copied());
        }
    }

    fn fill(&mut self, area: &Rectangle, color: Gray4) {
        if self.result.is_ok() {
            self.result = self.target.fill_solid(area, color);
        }
    }
}

/// Swaps black and white, and every gray between, inside `area` with its
/// corners cut, and draws nothing outside it. So a marked word is exactly
/// the page's own ink, its gray edges too.
struct Inverted<'t> {
    to: &'t mut dyn Sink,
    area: Rectangle,
}

/// How many columns the corners cut from row `y` of `area`, on each side.
fn cut(area: &Rectangle, y: i32) -> i32 {
    let rows = area.rows();
    let from_edge = (y - rows.start).min(rows.end - 1 - y);
    usize::try_from(from_edge).ok().and_then(|i| CORNER.get(i)).copied().unwrap_or(0)
}

impl Dimensions for Inverted<'_> {
    /// The full width: the text engine counts columns from the screen's edge.
    fn bounding_box(&self) -> Rectangle {
        let size = Size::new(SCREEN_SIZE.width, self.area.size.height);
        Rectangle::new(Point::new(0, self.area.top_left.y), size)
    }
}

impl DrawTarget for Inverted<'_> {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        /// Pixels passed on at a time, so not every one takes a call.
        const RUN: usize = 32;
        let (area, columns) = (self.area, self.area.columns());
        let mut run = [Pixel(Point::zero(), PAPER); RUN];
        let mut n = 0;
        for Pixel(p, color) in pixels {
            let cut = cut(&area, p.y);
            if !area.contains(p) || p.x < columns.start + cut || p.x >= columns.end - cut {
                continue;
            }
            if let Some(slot) = run.get_mut(n) {
                *slot = Pixel(p, Gray4::new(inverted(color.luma())));
                n += 1;
            }
            if n == RUN {
                self.to.pixels(&run);
                n = 0;
            }
        }
        self.to.pixels(run.get(..n).unwrap_or_default());
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Infallible> {
        let area = area.intersection(&self.area);
        for y in area.rows() {
            let cut = cut(&self.area, y);
            let row = Rectangle::new(Point::new(self.area.top_left.x + cut, y), Size::new(self.area.size.width.saturating_sub(2 * cut.unsigned_abs()), 1));
            self.to.fill(&row.intersection(&area), Gray4::new(inverted(color.luma())));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, format, rc::Rc, vec};

    use super::*;
    use crate::{
        gfx::INK,
        reader::{engine::FontEngine, layout::Settings},
        storage::MemStorage,
    };

    fn open(text: &str, settings: Settings) -> Reader {
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        Reader::open(&mut s, "/b.txt", settings, Rc::new(FontEngine::builtin())).unwrap()
    }

    /// The middle of a word's box on the page.
    fn middle(r: &Reader, word: &str) -> Point {
        let from = r.doc.text.find(word).unwrap() as u32;
        r.marks(&(from..from + word.len() as u32)).boxes[0].center()
    }

    fn held(r: &Reader, p: Point) -> Option<(&str, &str)> {
        r.word_at(p).map(|h| (r.text(&h.whole), r.text(&h.part)))
    }

    const TEXT: &str = "“It is a truth,” universally acknowledged—that don’t matter; Ông Việt’s well-known things, 1984.\n\nShort one.";

    #[test]
    fn every_word_is_found_where_it_stands() {
        let r = open(TEXT, Settings::default());
        for word in ["It", "truth", "universally", "acknowledged", "that", "don’t", "Ông", "Việt’s", "things", "1984", "Short"] {
            assert_eq!(held(&r, middle(&r, word)), Some((word, word)));
        }
        assert_eq!(held(&r, middle(&r, "known")), Some(("well-known", "known")));
        assert_eq!(held(&r, middle(&r, "well")), Some(("well-known", "well")));
        let box_of = |word: &str| {
            let from = r.doc.text.find(word).unwrap() as u32;
            r.marks(&(from..from + word.len() as u32)).boxes[0]
        };
        assert!(box_of("truth").columns().end <= box_of(",").columns().start + 1, "the comma stays outside");
        // The comma after a word is the word's; the space after it too.
        let truth = r.marks(&{
            let from = r.doc.text.find("truth").unwrap() as u32;
            from..from + 5
        });
        let edge = truth.boxes[0].bottom_right().unwrap();
        assert_eq!(held(&r, Point::new(edge.x + 1, edge.y - 5)).map(|h| h.0), Some("truth"));
    }

    #[test]
    fn spaced_words_are_found_and_marked_without_the_space_behind_them() {
        for (size, letter_spacing) in [(24, 1), (32, 6), (64, 6)] {
            let r = open(TEXT, Settings { size, letter_spacing, justify: false, ..Settings::default() });
            for word in ["It", "truth", "that", "don’t", "Ông", "Việt’s", "1984", "Short"] {
                assert_eq!(held(&r, middle(&r, word)), Some((word, word)), "{size} px, {letter_spacing} apart");
            }
            let marks = |word: &str| {
                let from = r.doc.text.find(word).unwrap() as u32;
                r.marks(&(from..from + word.len() as u32)).boxes[0]
            };
            // "Short" starts at the margin and "one" ends before a full
            // stop: as much black before the S as after the t.
            let (short, one) = (marks("Short"), marks("one"));
            let mut pens = Vec::new();
            let line = r.layout.page(0).last().unwrap();
            layout::line_glyphs(&r.doc, line, &*r.engine, &r.settings, |g, pen16| pens.push((pen16, pen16 + g.advance16)));
            let left = r.area().top_left.x;
            assert_eq!(short.columns(), left + pens[0].0 / 16 - PAD_PX..left + (pens[4].1 + 15) / 16 + PAD_PX);
            // Every place between the two is one word's or the other's.
            for x in short.columns().end..one.columns().start {
                assert!(held(&r, Point::new(x, one.center().y)).is_some(), "nothing at {x}, {size} px");
            }
        }
    }

    #[test]
    fn blank_space_holds_no_word() {
        let r = open(TEXT, Settings::default());
        let short = middle(&r, "one");
        for p in [Point::new(600, short.y), Point::new(342, 1000), Point::new(342, 10), Point::new(-5, -5), Point::new(0, short.y)] {
            assert_eq!(held(&r, p), None, "{p:?}");
        }
        assert_eq!(held(&open("—— ……", Settings::default()), Point::new(80, 80)), None, "nothing to look up");
        assert_eq!(held(&open("", Settings::default()), Point::new(80, 80)), None);
    }

    /// Holding a quote or a full stop beside a word means that word, however
    /// many of them stand together.
    #[test]
    fn punctuation_belongs_to_the_word_beside_it() {
        let text = "“Teaching is one thing,” she said. ‘Not it,’ he said (“twice.”) then * alone";
        for size in [24, 32, 64] {
            let r = open(text, Settings { size, ..Settings::default() });
            for (mark, word) in [("“Teach", "Teaching"), (",”", "thing"), ("” she", "thing"), ("‘Not", "Not"), ("’ he", "it"), ("(“", "twice"), ("“twice", "twice"), (".”)", "twice"), ("”) then", "twice"), (") then", "twice")] {
                let from = r.doc.text.find(mark).unwrap() as u32;
                let first = mark.chars().next().unwrap().len_utf8() as u32;
                let at = r.marks(&(from..from + first)).boxes[0].center();
                assert_eq!(held(&r, at).map(|h| h.0), Some(word), "{size} px, {mark}");
            }
        }
        let r = open(text, Settings::default());
        assert_eq!(held(&r, middle(&r, "*")), None, "a lone mark touches no word");
    }

    /// Between two words, a quote is the one's it opens, also at the start of
    /// a line whose dash stayed on the line above.
    #[test]
    fn an_opening_quote_belongs_to_the_word_after_it() {
        for (text, mark, word) in [("he said—“It is", "“", "It"), ("he said--“It is", "“", "It"), ("he said…‘Not it", "‘", "Not"), ("one/(other)", "(", "other"), ("“twice.”)—he", "”", "twice"), ("“twice.”)—he", ")", "twice"), ("he said—“It is", "—", "said")] {
            let r = open(text, Settings::default());
            assert_eq!(held(&r, middle(&r, mark)).map(|h| h.0), Some(word), "{mark} in {text}");
        }
        let r = open(&(0..60).map(|i| format!("{} said—“It ", "x".repeat(i % 7 + 1))).collect::<alloc::string::String>(), Settings::default());
        let page = r.layout.page(0);
        let starts = page.iter().filter(|l| r.doc.text[l.text.start as usize..].starts_with('“')).count();
        assert!(starts > 0, "no line starts with a quote");
        let end = page.last().unwrap().text.end as usize;
        for (i, quote) in r.doc.text[..end].match_indices('“') {
            let at = r.marks(&(i as u32..(i + quote.len()) as u32)).boxes[0].center();
            assert_eq!(held(&r, at).map(|h| h.0), Some("It"));
        }
    }

    #[test]
    fn a_word_on_two_lines_is_one_word_with_two_marks() {
        let r = open(&"extra\u{AD}ordinarily ".repeat(40), Settings::default());
        let lines = r.layout.page(0);
        let i = lines.iter().position(|l| l.hyphen).unwrap();
        let at = Point::new(600, r.line_rows().nth(i).unwrap().start + 20);
        let word = r.word_at(at).unwrap().whole;
        assert_eq!(r.text(&word), "extra\u{AD}ordinarily");
        let marks = r.marks(&word);
        assert_eq!((marks.boxes.len(), marks.lines), (2, i..i + 2));
        // The mark takes in the hyphen: it ends at the text's right edge.
        assert!((marks.boxes[0].columns().end - 644 - PAD_PX).abs() <= 2, "{:?}", marks.boxes[0]);
        assert_eq!(held(&r, marks.boxes[1].center()).map(|h| h.0), Some("extra\u{AD}ordinarily"));
        // Over a page's end only this page's part is marked.
        let cut = Range { start: r.layout.page(0).last().unwrap().text.end - 3, end: r.layout.page(0).last().unwrap().text.end + 9 };
        assert_eq!(r.marks(&cut).boxes.len(), 1);
    }

    /// The whole screen's pixels.
    struct Screen(Box<[u8]>);

    impl OriginDimensions for Screen {
        fn size(&self) -> Size {
            SCREEN_SIZE
        }
    }

    impl DrawTarget for Screen {
        type Color = Gray4;
        type Error = Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
            for Pixel(p, c) in pixels {
                if self.bounding_box().contains(p) {
                    self.0[p.y as usize * 684 + p.x as usize] = c.luma();
                }
            }
            Ok(())
        }
    }

    #[test]
    fn a_mark_is_the_page_inverted_and_nothing_else_changes() {
        let r = open(&"It is a truth universally acknowledged. ".repeat(30), Settings::default());
        let mut page = Screen(vec![15; 684 * 1216].into());
        let Ok(()) = r.draw(&mut page);
        let boxes = r.marks(&r.word_at(Point::new(342, 400)).unwrap().whole).boxes;
        let mut marked = Screen(page.0.clone());
        let Ok(()) = r.draw_marked(&boxes, &mut marked);
        let area = boxes[0];
        for (i, (&was, &is)) in page.0.iter().zip(&marked.0).enumerate() {
            let p = Point::new((i % 684) as i32, (i / 684) as i32);
            let inside = area.contains(p) && area.columns().start + cut(&area, p.y) <= p.x && p.x < area.columns().end - cut(&area, p.y);
            assert_eq!(is, if inside { inverted(was) } else { was }, "{p:?}");
        }
        assert!(marked.0.contains(&INK.luma()));
    }

    #[test]
    fn there_is_room_for_a_panel_at_every_size_and_spacing() {
        let text = "Of some one or other of their daughters, my dear. ".repeat(200);
        for size in (24..=64).step_by(4) {
            for line_height in (120..=200).step_by(10) {
                let r = open(&text, Settings { size, line_height, ..Settings::default() });
                let rows: Vec<Range<i32>> = r.line_rows().collect();
                for (i, line) in rows.iter().enumerate() {
                    let lines = i..i + 1;
                    let room = r.room(&lines);
                    let (above, below) = (room.above, 1216 - room.below);
                    assert!(above.max(below) >= 400, "{size} px, {line_height}%, line {i}: {room:?}");
                    // The word's line and one more stay visible.
                    assert!(i == 0 || room.above == rows[i - 1].start);
                    assert!(i + 1 == rows.len() || room.below == rows[i + 1].end);
                    assert!(room.above <= line.start && room.below >= line.end);
                }
                for y in (0..1216).step_by(5) {
                    for up in [true, false] {
                        let edge = r.free_edge(y, up);
                        assert!(rows.iter().all(|l| edge <= l.start || edge >= l.end), "{edge} cuts a line");
                        assert!(if up { edge <= y } else { edge >= y });
                    }
                }
            }
        }
    }

    #[test]
    fn garbage_points_and_ranges_never_panic() {
        let r = open(&format!("{} {}", "x".repeat(3000), TEXT), Settings::default());
        for x in (-50..750).step_by(37) {
            for y in (-50..1300).step_by(23) {
                if let Some(h) = r.word_at(Point::new(x, y)) {
                    assert!(!r.text(&h.whole).is_empty() && !r.text(&h.part).is_empty());
                    r.room(&r.marks(&h.whole).lines);
                }
            }
        }
        #[expect(clippy::reversed_empty_ranges, reason = "a range that makes no sense is the point")]
        for range in [0..0, 5..1, u32::MAX - 1..u32::MAX] {
            assert_eq!(r.marks(&range), Marks::default());
            assert_eq!(r.text(&range), "");
        }
    }
}
