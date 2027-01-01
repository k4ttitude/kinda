//! Places in a book as KOReader writes them, and as Kinda does.
//!
//! KOReader's are XPointers into the book's own markup:
//! `/body/DocFragment[11]/body/div[1]/p[7]/text()[2].123` is character 123 of
//! the second piece of text in the seventh paragraph. Kinda's are a byte
//! offset in a chapter's text, which the parser cleaned up: no markup, no
//! repeated spaces, letters composed, list markers and picture descriptions
//! added. So neither can be worked out from the other alone. `Walk` goes
//! along while `epub::xhtml_doc` parses a chapter, and sees both at once.
//!
//! How KOReader counts is from reading its engine (koreader/crengine at
//! 2026-12, `lvtinydom.cpp`, `lvxml.cpp` and `epubfmt.cpp`):
//! - A `DocFragment` is an item of the spine, whatever it is.
//! - Elements count among siblings of their name, and pieces of text among
//!   siblings that are text. Counting starts at 1, and `[1]` may be left out.
//! - In a piece of text, a run of spaces, tabs and line ends is one
//!   character, entities are decoded, and nothing is composed: a Vietnamese
//!   letter written as a letter and two marks is three characters.
//! - Text of spaces only doesn't exist at a block's start and next to another
//!   block. It does between two inline elements.
//! - A point past the end of its text is no point at all, so what's sent
//!   must never be one.

use alloc::{format, string::String, vec::Vec};

use super::{doc::DocBuilder, nfc};

/// The longest XPointer read.
const MAX_LENGTH: usize = 2048;
/// The deepest path read. Books nest a dozen elements at most.
const MAX_STEPS: usize = 64;

/// One step of a path, below a fragment's `<body>`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// `p[7]`
    Element { name: String, index: u32 },
    /// `text()[2]`
    Text { index: u32 },
}

/// An XPointer, taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    /// Which item of the spine, from 1.
    pub fragment: u32,
    steps: Vec<Step>,
    /// After the last step: a character of a text, or a child of an element.
    point: u32,
}

impl Pointer {
    /// Takes `s` apart. `None` for anything else than a path through
    /// elements to an element or a text, which is all KOReader sends for an
    /// EPUB. Books opened long ago in KOReader can have steps through boxes
    /// its layout made up (`autoBoxing`); those aren't in the markup.
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() > MAX_LENGTH {
            return None;
        }
        let (path, point) = match s.rsplit_once('.') {
            Some((path, point)) => (path, number(point)?),
            None => (s, 0),
        };
        let mut steps = path.strip_prefix('/')?.split('/');
        if step(steps.next()?)? != ("body", 1) {
            return None;
        }
        let ("DocFragment", fragment) = step(steps.next()?)? else { return None };
        // The fragment alone is its start.
        if let Some(body) = steps.next()
            && step(body)? != ("body", 1)
        {
            return None;
        }
        let mut parsed = Vec::new();
        for s in steps {
            if parsed.len() == MAX_STEPS || matches!(parsed.last(), Some(Step::Text { .. })) {
                return None;
            }
            parsed.push(match step(s)? {
                ("text()", index) => Step::Text { index },
                ("autoBoxing" | "floatBox" | "inlineBox" | "tabularBox" | "pseudoElem", _) => return None,
                (name, index) => Step::Element { name: name.to_ascii_lowercase(), index },
            });
        }
        Some(Self { fragment, steps: parsed, point })
    }
}

/// `p[7]` as a name and its index, 1 if there's none.
fn step(s: &str) -> Option<(&str, u32)> {
    let (name, index) = match s.split_once('[') {
        Some((name, index)) => (name, number(index.strip_suffix(']')?)?),
        None => (s, 1),
    };
    let text = name == "text()";
    let fits = text || !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':'));
    (fits && index > 0).then_some((name, index))
}

fn number(s: &str) -> Option<u32> {
    // `parse` also takes a plus sign.
    s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok()).flatten()
}

/// What a walk looks for.
enum Goal {
    /// The XPointer of this offset in the chapter's text.
    PointerOf { offset: u32, fragment: u32 },
    /// The offset of this place.
    OffsetOf(Pointer),
}

/// An open element.
struct Node {
    name: String,
    /// Which of its parent's children of that name it is.
    index: u32,
    block: bool,
    /// How many children of each name came so far.
    names: Vec<(String, u32)>,
    /// How many texts came so far that count, and how many children at all.
    texts: u32,
    children: u32,
    /// Nothing but blocks and spaces came since this element's start or its
    /// last block child, so text of spaces only doesn't count.
    edge: bool,
    /// A text of spaces only came, which counts if something inline follows.
    blank: bool,
    /// The goal's path leads through this element.
    on_path: bool,
}

impl Node {
    fn new(name: String, index: u32, block: bool, on_path: bool) -> Self {
        Self { name, index, block, names: Vec::new(), texts: 0, children: 0, edge: block, blank: false, on_path }
    }
}

/// The text being read.
struct Piece {
    /// Which of its parent's texts it is.
    index: u32,
    /// Characters so far, as KOReader counts them.
    chars: u32,
    /// The last one was a space.
    space: bool,
    /// The goal is in here.
    goal: bool,
    /// Where its last token ended, in memory: text right after that is the
    /// same piece (the tokenizer splits it at a stray `<`).
    end: usize,
}

/// Goes along with `xhtml_doc` and finds one place.
pub struct Walk {
    goal: Goal,
    /// The open elements from `<body>` on. Empty outside it.
    open: Vec<Node>,
    piece: Option<Piece>,
    /// The goal was passed: the next word is its place.
    next_word: bool,
    found: Option<Found>,
    /// The end of the last word, for a goal after all of them.
    last: Option<Found>,
}

/// What a walk found.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found {
    Pointer(String),
    Offset(u32),
}

impl Walk {
    /// Looks for the XPointer of `offset`, in the spine's item `fragment`.
    pub fn to_pointer(offset: u32, fragment: u32) -> Self {
        Self::new(Goal::PointerOf { offset, fragment })
    }

    /// Looks for the offset `pointer` names.
    pub fn to_offset(pointer: Pointer) -> Self {
        Self::new(Goal::OffsetOf(pointer))
    }

    fn new(goal: Goal) -> Self {
        Self { goal, open: Vec::new(), piece: None, next_word: false, found: None, last: None }
    }

    /// The XPointer, once the chapter is parsed. A chapter without text has
    /// only its start.
    pub fn pointer(self) -> Option<String> {
        let Goal::PointerOf { fragment, .. } = self.goal else { return None };
        match self.found.or(self.last) {
            Some(Found::Pointer(pointer)) => Some(pointer),
            Some(Found::Offset(_)) | None => Some(format!("/body/DocFragment[{fragment}]/body.0")),
        }
    }

    /// The offset, once the chapter is parsed, `None` if the chapter has no
    /// such place.
    pub fn offset(self) -> Option<u32> {
        match self.found {
            Some(Found::Offset(offset)) => Some(offset),
            Some(Found::Pointer(_)) => None,
            // Past the last word.
            None if self.next_word => match self.last {
                Some(Found::Offset(end)) => Some(end),
                Some(Found::Pointer(_)) | None => Some(0),
            },
            None => None,
        }
    }

    /// A start tag. `block`: what Kinda lays out as a block. `empty`: it has
    /// no end tag (`<br/>`, and `<br>`).
    pub fn start(&mut self, name: &str, block: bool, empty: bool) {
        self.end_piece();
        let name = name.rsplit_once(':').map_or(name, |(_, local)| local).to_ascii_lowercase();
        if self.open.is_empty() {
            if name == "body" && !empty {
                let on_path = matches!(self.goal, Goal::OffsetOf(_));
                self.open.push(Node::new(name, 1, true, on_path));
                self.check_element();
            }
            return;
        }
        if !block {
            self.count_blank();
        }
        let depth = self.open.len() - 1;
        let Some(parent) = self.open.last_mut() else { return };
        (parent.edge, parent.blank) = (block, false);
        let index = match parent.names.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => {
                *count += 1;
                *count
            }
            None => {
                parent.names.push((name.clone(), 1));
                1
            }
        };
        let child = parent.children;
        parent.children += 1;
        let on_path = parent.on_path;
        let mut matches = false;
        if on_path && let Goal::OffsetOf(pointer) = &self.goal {
            matches = matches!(pointer.steps.get(depth), Some(Step::Element { name: n, index: i }) if *n == name && *i == index);
            // A point of the element itself: before its child of that number.
            self.next_word |= pointer.steps.len() == depth && pointer.point == child;
        }
        self.open.push(Node::new(name.clone(), index, block, matches));
        self.check_element();
        if empty || is_void(&name) {
            self.end(&name);
        }
    }

    /// The element just opened may be the goal itself.
    fn check_element(&mut self) {
        if let Goal::OffsetOf(pointer) = &self.goal
            && self.open.last().is_some_and(|n| n.on_path)
            && pointer.steps.len() == self.open.len() - 1
            && pointer.point == 0
        {
            self.next_word = true;
        }
    }

    /// An end tag: closes up to the element it names. A stray one is ignored.
    pub fn end(&mut self, name: &str) {
        self.end_piece();
        let name = name.rsplit_once(':').map_or(name, |(_, local)| local);
        let Some(at) = self.open.iter().rposition(|n| n.name.eq_ignore_ascii_case(name)) else { return };
        for depth in (at..self.open.len()).rev() {
            let Some(node) = self.open.pop() else { return };
            // The point after an element's last child.
            if node.on_path
                && let Goal::OffsetOf(pointer) = &self.goal
                && pointer.steps.len() == depth
                && pointer.point == node.children
            {
                self.next_word = true;
            }
            if let Some(parent) = self.open.last_mut().filter(|_| node.block) {
                parent.edge = true;
            }
        }
    }

    /// Text, decoded, to go into `b` as `epub::push_text` puts it there.
    /// `raw` is the same text in the chapter's file.
    pub fn text(&mut self, b: &mut DocBuilder, text: &str, pre: bool, raw: &str) {
        let at = raw.as_ptr().addr();
        if self.piece.as_ref().is_some_and(|p| p.end != at) {
            // A comment in between: two texts.
            self.end_piece();
        }
        let mut text = text;
        if self.piece.is_none() {
            if pre && self.open.last().is_some_and(|n| n.name == "pre" && n.children == 0) {
                // HTML ignores a line end right after `<pre>`, and Kinda shows
                // none either, since no block is open yet.
                text = text.strip_prefix("\r\n").or_else(|| text.strip_prefix('\n')).unwrap_or(text);
            }
            if !pre && text.chars().all(is_space) {
                if let Some(parent) = self.open.last_mut().filter(|n| !n.edge) {
                    parent.blank = true;
                }
                b.push_text(text);
                return;
            }
            self.count_blank();
            self.start_piece();
        }
        if pre {
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    b.line_break();
                    self.count(1, false);
                }
                let line = line.strip_suffix('\r').unwrap_or(line);
                if !line.is_empty() {
                    b.push_raw(line);
                    self.word(b, line);
                }
            }
        } else {
            let mut rest = text;
            while let Some(first) = rest.chars().next() {
                let spaces = is_space(first);
                let end = rest.find(|c| is_space(c) != spaces).unwrap_or(rest.len());
                let (run, after) = rest.split_at(end);
                rest = after;
                b.push_text(run);
                if spaces {
                    let more = self.piece.as_ref().is_some_and(|p| p.space);
                    self.count(u32::from(!more), true);
                } else {
                    self.word(b, run);
                }
            }
        }
        if let Some(piece) = &mut self.piece {
            piece.end = at + raw.len();
        }
    }

    /// The text of spaces before something inline counts after all.
    fn count_blank(&mut self) {
        if self.open.last_mut().is_some_and(|n| core::mem::take(&mut n.blank)) {
            self.start_piece();
            self.count(1, true);
            self.end_piece();
        }
    }

    /// The next text of the open element.
    fn start_piece(&mut self) {
        let depth = self.open.len();
        let Some(parent) = self.open.last_mut() else { return };
        parent.texts += 1;
        parent.edge = false;
        let child = parent.children;
        parent.children += 1;
        let mut goal = false;
        if parent.on_path && let Goal::OffsetOf(pointer) = &self.goal {
            goal = pointer.steps.len() == depth && pointer.steps.last() == Some(&Step::Text { index: parent.texts });
            self.next_word |= pointer.steps.len() == depth - 1 && pointer.point == child;
        }
        self.piece = Some(Piece { index: parent.texts, chars: 0, space: false, goal, end: 0 });
    }

    /// The open text is over.
    fn end_piece(&mut self) {
        let Some(piece) = self.piece.take() else { return };
        if piece.goal
            && let Goal::OffsetOf(pointer) = &self.goal
            && self.found.is_none()
            && pointer.point <= piece.chars
        {
            // At its very end, or in the spaces there.
            self.next_word = true;
        }
    }

    fn count(&mut self, chars: u32, space: bool) {
        if let Some(piece) = &mut self.piece {
            piece.chars = piece.chars.saturating_add(chars);
            piece.space = space;
        }
    }

    /// `word` of the open text was just added to `b`.
    fn word(&mut self, b: &DocBuilder, word: &str) {
        // Fits: a chapter is a few MB at most, and its text shorter.
        let chars = word.chars().count() as u32;
        let first = self.piece.as_ref().map_or(0, |p| p.chars);
        self.count(chars, false);
        if self.found.is_some() {
            return;
        }
        // How it ended up in the chapter's text, composed.
        let mut composed = String::new();
        nfc::push_composed(&mut composed, word);
        let end = b.text_len();
        let start = end.saturating_sub(composed.len() as u32);
        match &self.goal {
            &Goal::PointerOf { offset, .. } => {
                if end > offset {
                    let into = chars_within(word, offset.saturating_sub(start));
                    self.found = self.pointer_here(first + into).map(Found::Pointer);
                } else {
                    self.last = self.pointer_here(first + chars).map(Found::Pointer);
                }
            }
            Goal::OffsetOf(pointer) => {
                let here = self.piece.as_ref().is_some_and(|p| p.goal);
                if self.next_word || here && pointer.point < first {
                    self.found = Some(Found::Offset(start));
                } else if here && pointer.point < first + chars {
                    self.found = Some(Found::Offset(start + bytes_before(word, pointer.point - first)));
                } else {
                    self.last = Some(Found::Offset(end));
                }
            }
        }
    }

    /// The XPointer of character `point` of the open text.
    fn pointer_here(&self, point: u32) -> Option<String> {
        let Goal::PointerOf { fragment, .. } = self.goal else { return None };
        let piece = self.piece.as_ref()?;
        let mut out = format!("/body/DocFragment[{fragment}]/body");
        // Always with the index, as KOReader writes them since August 2026.
        // Older ones read them as well.
        for node in self.open.get(1..)? {
            out.push_str(&format!("/{}[{}]", node.name, node.index));
        }
        out.push_str(&format!("/text()[{}].{point}", piece.index));
        Some(out)
    }
}

/// What KOReader takes for a space, and makes one of a run of.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Elements that have no content, so books leave their end tag out.
fn is_void(name: &str) -> bool {
    matches!(name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr")
}

/// The lengths of `word`'s letters with their marks, as (characters, bytes
/// once composed).
fn letters(word: &str) -> impl Iterator<Item = (u32, u32)> {
    let mut rest = word;
    let mut composed = String::new();
    core::iter::from_fn(move || {
        let end = rest.char_indices().skip(1).find(|&(_, c)| !nfc::is_mark(c)).map_or(rest.len(), |(i, _)| i);
        let (letter, after) = rest.split_at(end);
        rest = after;
        composed.clear();
        nfc::push_composed(&mut composed, letter);
        // Fits: a letter with its marks.
        (!letter.is_empty()).then(|| (letter.chars().count() as u32, composed.len() as u32))
    })
}

/// How many of `word`'s characters come before byte `at` of it composed.
/// Inside a letter: before that letter.
fn chars_within(word: &str, at: u32) -> u32 {
    let (mut chars, mut bytes) = (0, 0);
    for (c, b) in letters(word) {
        if bytes + b > at {
            break;
        }
        (chars, bytes) = (chars + c, bytes + b);
    }
    chars
}

/// The other way: the bytes of `word` composed before its character `at`.
fn bytes_before(word: &str, at: u32) -> u32 {
    let (mut chars, mut bytes) = (0, 0);
    for (c, b) in letters(word) {
        if chars + c > at {
            break;
        }
        (chars, bytes) = (chars + c, bytes + b);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Position,
            css::Sheet,
            epub::{Epub, xhtml_doc, xhtml_doc_with},
        },
        *,
    };
    use crate::storage::MemStorage;

    /// A chapter with most of what Kinda changes: a hidden note, a list with
    /// markers, a picture's description, line ends and runs of spaces, an
    /// entity, a comment, `pre`, and Vietnamese both composed and not.
    const CHAPTER: &str = "<html><head><title>No text</title></head>\n<body>\n  <div class=\"c\">\n    <h1>Chương  1</h1>\n\
        <p>Trăm năm\n   trong <i>cõi</i> <b>người</b> ta,</p>\n\
        <p>Vie\u{323}\u{302}t Nam &amp; the <!-- cut --> quick fox</p>\n\
        <p style=\"display:none\">hidden words</p>\n\
        <p><img src=\"a.png\" alt=\"A map\"/>After the map<br/>and a line</p>\n\
        <ol>\n<li>One</li>\n<li><p>Two</p></li>\n</ol>\n\
        loose text <em>in</em> the div\n\
        <pre>\nfirst line\n  second &lt;line&gt;\n</pre>\n\
        </div>\n<p>a < b, the last one</p>\n</body></html>";

    fn pointer_of(html: &str, offset: u32) -> String {
        let mut walk = Walk::to_pointer(offset, 3);
        xhtml_doc_with(html, &Sheet::default(), &[], Some(&mut walk));
        walk.pointer().expect("always one")
    }

    fn offset_of(html: &str, pointer: &str) -> Option<u32> {
        let mut walk = Walk::to_offset(Pointer::parse(pointer).unwrap_or_else(|| panic!("{pointer}")));
        xhtml_doc_with(html, &Sheet::default(), &[], Some(&mut walk));
        walk.offset()
    }

    /// Where `word` is in the chapter's text.
    fn at(html: &str, word: &str) -> u32 {
        let doc = xhtml_doc(html, &Sheet::default(), &[]);
        doc.text.find(word).unwrap_or_else(|| panic!("{word} in {}", doc.text)) as u32
    }

    /// Worked out by hand from KOReader's rules (see the module's comment).
    #[test]
    fn places_have_the_xpointers_koreader_gives_them() {
        for (word, path) in [
            ("Chương", "/div[1]/h1[1]/text()[1].0"),
            ("1", "/div[1]/h1[1]/text()[1].7"),
            ("trong", "/div[1]/p[1]/text()[1].9"),
            ("cõi", "/div[1]/p[1]/i[1]/text()[1].0"),
            // The space between `</i>` and `<b>` is a text of its own.
            ("người", "/div[1]/p[1]/b[1]/text()[1].0"),
            ("ta,", "/div[1]/p[1]/text()[3].1"),
            // Three characters for the letter.
            ("t Nam", "/div[1]/p[2]/text()[1].5"),
            ("&", "/div[1]/p[2]/text()[1].11"),
            // A comment ends a text. The space before the word stays.
            ("quick", "/div[1]/p[2]/text()[2].1"),
            // The hidden paragraph is the third.
            ("After", "/div[1]/p[4]/text()[1].0"),
            ("and a", "/div[1]/p[4]/text()[2].0"),
            ("One", "/div[1]/ol[1]/li[1]/text()[1].0"),
            ("Two", "/div[1]/ol[1]/li[2]/p[1]/text()[1].0"),
            // Spaces between blocks are no texts.
            ("loose", "/div[1]/text()[1].1"),
            ("the div", "/div[1]/text()[2].1"),
            ("first", "/div[1]/pre[1]/text()[1].0"),
            ("<line>", "/div[1]/pre[1]/text()[1].20"),
            ("b, the", "/p[1]/text()[1].4"),
        ] {
            let pointer = format!("/body/DocFragment[3]/body{path}");
            assert_eq!(pointer_of(CHAPTER, at(CHAPTER, word)), pointer, "{word}");
            assert_eq!(offset_of(CHAPTER, &pointer), Some(at(CHAPTER, word)), "{pointer}");
        }
    }

    /// Looking for a place mustn't change what's parsed, or its offsets
    /// would be another chapter's.
    #[test]
    fn a_walk_leaves_the_chapter_as_it_is() {
        for html in [CHAPTER, "<p>no body</p> text", "<body><p>open<p>never closed", ""] {
            let plain = xhtml_doc(html, &Sheet::default(), &[]);
            let mut walk = Walk::to_pointer(5, 1);
            assert_eq!(xhtml_doc_with(html, &Sheet::default(), &[], Some(&mut walk)), plain);
        }
    }

    /// Every letter of the chapter's own text goes there and back.
    #[test]
    fn every_place_comes_back_to_itself() {
        let doc = xhtml_doc(CHAPTER, &Sheet::default(), &[]);
        // What isn't in the markup leads to what follows it.
        let added: Vec<(usize, usize)> = ["[A map]", "1. ", "2. "].into_iter().filter_map(|a| doc.text.find(a).map(|i| (i, i + a.len()))).collect();
        for (i, c) in doc.text.char_indices() {
            let i_end = added.iter().find(|&&(from, to)| (from..to).contains(&i)).map_or(i, |&(_, to)| to);
            let back = offset_of(CHAPTER, &pointer_of(CHAPTER, i as u32));
            if c == ' ' || c == '\n' {
                // A space is one place with the word after it.
                assert!(back.is_some_and(|b| b as usize >= i && doc.text[i..b as usize].trim().is_empty()) || i_end != i, "{i} {back:?}");
            } else {
                assert_eq!(back, Some(i_end as u32), "{i} {c:?} {}", pointer_of(CHAPTER, i as u32));
            }
        }
        // Past the end: the end.
        let end = doc.text.len() as u32;
        assert_eq!(pointer_of(CHAPTER, end + 50), "/body/DocFragment[3]/body/p[1]/text()[1].19");
        assert_eq!(offset_of(CHAPTER, "/body/DocFragment[3]/body/p[1]/text()[1].19"), Some(end));
    }

    #[test]
    fn older_koreaders_leave_the_first_index_out() {
        for (pointer, word) in [
            ("/body/DocFragment[3]/body/div/h1/text().0", "Chương"),
            ("/body/DocFragment[3]/body/div/p[1]/i/text().1", "õi"),
            ("/body/DocFragment[3]/body/p/text().2", "< b"),
            ("/body/DocFragment[3]/body/div/p[2]", "Việt"),
            ("/body/DocFragment[3]/body/div/p[2].0", "Việt"),
            ("/body/DocFragment[3]/body/div/p[4]/img.0", "After"),
            ("/body/DocFragment[3]/body.0", "Chương"),
            ("/body/DocFragment[3]", "Chương"),
            // The hidden one: what comes after it.
            ("/body/DocFragment[3]/body/div/p[3]", "[A map]"),
            // The second child of the paragraph: `<i>`.
            ("/body/DocFragment[3]/body/div/p[1].1", "cõi"),
        ] {
            let found = offset_of(CHAPTER, pointer);
            // A picture's description comes before the next text of the book.
            let word = if word == "[A map]" { "After" } else { word };
            assert_eq!(found, Some(at(CHAPTER, word)), "{pointer}");
        }
    }

    #[test]
    fn places_the_chapter_doesnt_have_arent_found() {
        for pointer in [
            "/body/DocFragment[3]/body/div/p[9]/text().0",
            "/body/DocFragment[3]/body/div[2]/p[1]/text().0",
            "/body/DocFragment[3]/body/section/p[1]/text().0",
            "/body/DocFragment[3]/body/div/p[1]/text()[9].0",
            "/body/DocFragment[3]/body/div/p[1]/text()[1].999",
            "/body/DocFragment[3]/body/div/p[1].9",
        ] {
            assert_eq!(offset_of(CHAPTER, pointer), None, "{pointer}");
        }
    }

    #[test]
    fn what_isnt_an_xpointer_is_refused() {
        let deep = format!("/body/DocFragment[1]/body{}", "/div[1]".repeat(MAX_STEPS + 1));
        let long = format!("/body/DocFragment[1]/body/{}", "x".repeat(MAX_LENGTH));
        for bad in [
            "", "56", "/", "//", "/body", "/body/", "/html/DocFragment[1]/body", "/body/DocFragment[0]/body", "/body/DocFragment[-1]/body", "/body/DocFragment[+1]/body",
            "/body/DocFragment[99999999999]/body", "/body/DocFragment[1/body", "/body/DocFragment[1]/div", "/body/DocFragment[1]/body/p[]", "/body/DocFragment[1]/body//p",
            "/body/DocFragment[1]/body/text()[1]/p.0", "/body/DocFragment[1]/body/p[1].x", "/body/DocFragment[1]/body/p[1].-5", "/body/DocFragment[1]/body/autoBoxing[1]/p[1].0",
            "/body/DocFragment[1]/body/p<[1]", "#_doc_fragment_3_ a", "/body/DocFragment[1]/body/text()[0].1", &deep, &long,
        ] {
            assert_eq!(Pointer::parse(bad), None, "{bad}");
        }
        assert!(Pointer::parse("/body/DocFragment[1]/body/p[1]/text().4294967295").is_some());
    }

    /// Cut anywhere, a chapter still parses, and the walk with it.
    #[test]
    fn broken_chapters_never_panic() {
        for cut in (0..CHAPTER.len()).filter(|&i| CHAPTER.is_char_boundary(i)) {
            let html = &CHAPTER[..cut];
            pointer_of(html, cut as u32 / 3);
            offset_of(html, "/body/DocFragment[3]/body/div/p[4]/text()[2].3");
        }
        for html in ["</p></body></html>", "<body></i></b>x<p></div>y", "<body><body><p>x</p></body>y</body>z"] {
            assert!(pointer_of(html, 0).starts_with("/body/DocFragment[3]/body"));
            offset_of(html, "/body/DocFragment[3]/body/p/text().0");
        }
    }

    /// The spine's own numbers: a picture and an item outside the reading
    /// order count, though Kinda has no chapter for them.
    #[test]
    fn fragments_count_all_of_the_spine() {
        let bytes = spine_epub();
        let mut storage = MemStorage::with(&[("/s.epub", &bytes)]);
        let epub = Epub::open(&mut storage, "/s.epub").unwrap();
        assert_eq!(epub.chapter_count(), 2);
        for (chapter, fragment) in [(0, 2), (1, 5)] {
            let at = Position { chapter, offset: 4 };
            let pointer = epub.pointer(&mut storage, at).unwrap().unwrap();
            assert_eq!(pointer, format!("/body/DocFragment[{fragment}]/body/p[1]/text()[1].4"));
            assert_eq!(epub.find_pointer(&mut storage, &pointer).unwrap(), Some(at));
        }
        // The notes, outside the reading order, and a fragment there isn't.
        for pointer in ["/body/DocFragment[3]/body/p[1]/text()[1].4", "/body/DocFragment[6]/body.0", "nonsense"] {
            assert_eq!(epub.find_pointer(&mut storage, pointer).unwrap(), None, "{pointer}");
        }
        assert_eq!(epub.pointer(&mut storage, Position { chapter: 9, offset: 0 }).unwrap(), None);
    }

    /// Places all through the EPUBs in the folder `KINDA_BOOKS`, there and
    /// back. Writes each as `book<TAB>XPointer<TAB>the text there` to the file
    /// `KINDA_POINTERS`, for `tools/check_pointers.py`, which looks them up by
    /// KOReader's rules on its own.
    #[test]
    #[ignore = "needs books: KINDA_BOOKS=dir KINDA_POINTERS=out cargo test --release -p kinda-ui -- --ignored every_book"]
    fn every_book_comes_back_to_itself() {
        extern crate std;
        use std::io::Write as _;
        const APART: usize = 1500;
        let (dir, out) = (std::env::var("KINDA_BOOKS").expect("KINDA_BOOKS"), std::env::var("KINDA_POINTERS").expect("KINDA_POINTERS"));
        let mut out = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
        for entry in std::fs::read_dir(dir).unwrap() {
            let file = entry.unwrap().path();
            let mut storage = MemStorage::with(&[("/b.epub", &std::fs::read(&file).unwrap())]);
            let Ok(epub) = Epub::open(&mut storage, "/b.epub") else { continue };
            let (mut places, mut off) = (0, 0);
            for chapter in 0..epub.chapter_count() {
                let Ok(doc) = epub.chapter(&mut storage, chapter) else { continue };
                for i in (0..doc.text.len()).step_by(APART) {
                    let Some(i) = (i..doc.text.len()).find(|&i| doc.text.is_char_boundary(i) && doc.text[i..].starts_with(|c: char| c.is_alphanumeric())) else { continue };
                    let at = Position { chapter: chapter as u32, offset: i as u32 };
                    let pointer = epub.pointer(&mut storage, at).unwrap().unwrap();
                    places += 1;
                    off += usize::from(epub.find_pointer(&mut storage, &pointer).unwrap() != Some(at));
                    let text: String = doc.text[i..].chars().take(20).take_while(|&c| c != '\n').collect();
                    writeln!(out, "{}\t{pointer}\t{text}", file.display()).unwrap();
                }
            }
            std::println!("{places} places, {off} not back at themselves");
        }
    }

    /// An EPUB whose spine is: a picture, chapter one, notes (`linear="no"`),
    /// an item missing from the manifest (which doesn't count), a picture,
    /// and chapter two.
    fn spine_epub() -> Vec<u8> {
        let opf = r#"<package><manifest>
            <item id="c" href="c.png" media-type="image/png"/><item id="c2" href="c.png" media-type="image/png"/>
            <item id="one" href="1.xhtml" media-type="application/xhtml+xml"/><item id="two" href="2.xhtml" media-type="application/xhtml+xml"/>
            <item id="notes" href="n.xhtml" media-type="application/xhtml+xml"/></manifest>
            <spine><itemref idref="c"/><itemref idref="one"/><itemref idref="notes" linear="no"/><itemref idref="gone"/><itemref idref="c2"/><itemref idref="two"/></spine></package>"#;
        let chapter = b"<html><body><p>one two</p></body></html>";
        stored_zip(&[
            ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#),
            ("p.opf", opf.as_bytes()),
            ("1.xhtml", chapter),
            ("2.xhtml", chapter),
            ("n.xhtml", chapter),
        ])
    }

    /// A zip of `files`, not compressed.
    fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let crc = data.iter().fold(!0u32, |crc, &b| (0..8).fold(crc ^ u32::from(b), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())));
            let size = (data.len() as u32).to_le_bytes();
            let common = [&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &(!crc).to_le_bytes(), &size, &size, &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
            let at = (out.len() as u32).to_le_bytes();
            directory.extend([b"PK\x01\x02\x14\0", &common[..], &[0; 10], &at, name.as_bytes()].concat());
            out.extend([b"PK\x03\x04", &common[..], name.as_bytes(), data].concat());
        }
        let (count, at) = ((files.len() as u16).to_le_bytes(), (out.len() as u32).to_le_bytes());
        let size = (directory.len() as u32).to_le_bytes();
        out.extend(directory);
        out.extend([b"PK\x05\x06\0\0\0\0", &count[..], &count, &size, &at, &[0, 0]].concat());
        out
    }
}
