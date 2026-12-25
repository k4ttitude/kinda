//! A dictionary entry as paragraphs to show: takes the fields of StarDict
//! data apart, and turns HTML, Pango, XDXF and plain text into one form.

use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

use crate::{
    gfx::text::{BOLD_30, REGULAR_30},
    reader::{nfc, xml},
};

/// The most text of one entry shown, in bytes: about 60 pages of the panel.
const MAX_TEXT: usize = 32 << 10;
/// The most paragraphs.
const MAX_PARAS: usize = 2000;
/// The deepest indent: a deeper list stays here.
const MAX_INDENT: u8 = 3;
/// A line of plain text this long goes on in the next one: such files are
/// wrapped at 70 to 80 characters.
const WRAPPED: usize = 50;

/// A typeface style of the entry's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Regular,
    Bold,
    Italic,
}

/// Some text in one face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub face: Face,
    /// Its place in `Text::text`.
    pub text: Range<usize>,
}

/// One paragraph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Para {
    /// A part of speech, or another entry's word: bold, and shown again on
    /// the next page.
    pub heading: bool,
    /// Goes with the paragraph before it: no space between.
    pub tight: bool,
    pub indent: u8,
    /// What stands left of the indent ("1", "•"), in `Text::text`.
    pub marker: Range<usize>,
    /// Its spans in `Text::spans`.
    pub spans: Range<usize>,
}

/// Entries, ready for layout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub spans: Vec<Span>,
    pub paras: Vec<Para>,
    /// How the word sounds, if the entry says it apart.
    pub phonetic: Option<String>,
    /// What the next text belongs to.
    face: Face,
    /// The paragraph text goes to; `None` until there is some.
    open: Option<Para>,
    /// How the next paragraph starts.
    next: Para,
    space: bool,
}

impl Text {
    /// Whether no more text fits.
    pub(super) fn full(&self) -> bool {
        self.text.len() >= MAX_TEXT || self.paras.len() >= MAX_PARAS
    }

    /// Ends the open paragraph; the next text starts one like `next`.
    fn start(&mut self, next: Para) {
        if let Some(mut para) = self.open.take() {
            para.spans.end = self.spans.len();
            self.paras.push(para);
        }
        self.space = false;
        self.next = next;
    }

    /// Adds `s` to the end of the text and says where it is, without what
    /// the panel's font can't show.
    fn store(&mut self, s: &str) -> Range<usize> {
        let from = self.text.len();
        for c in s.chars() {
            // One word can be the whole entry.
            if self.text.len() >= MAX_TEXT {
                break;
            }
            let shown = match c {
                '\u{2002}'..='\u{200A}' | '\u{202F}' => '\u{A0}',
                '\u{2010}' | '\u{2011}' => '-',
                '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' => continue,
                // A stress mark or an accent with no letter that has it: the
                // letter alone reads better than a "?" after it.
                c if REGULAR_30.index(c).is_none() && (nfc::is_mark(c) || c.is_control()) => continue,
                c => c,
            };
            self.text.push(shown);
        }
        from..self.text.len()
    }

    /// Adds text in the open face; white space collapses.
    fn push(&mut self, s: &str) {
        if self.full() {
            return;
        }
        let mut composed = String::new();
        nfc::push_composed(&mut composed, s);
        for (i, word) in composed.split(|c: char| c.is_ascii_whitespace()).enumerate() {
            self.space |= i > 0;
            if word.is_empty() {
                continue;
            }
            if self.open.is_none() {
                self.space = false;
                let from = self.spans.len();
                self.open = Some(Para { spans: from..from, ..core::mem::take(&mut self.next) });
            }
            let space = core::mem::take(&mut self.space);
            let from = self.text.len();
            if space {
                self.text.push(' ');
            }
            let end = self.store(word).end;
            let bold = self.face == Face::Bold || self.open.as_ref().is_some_and(|p| p.heading);
            // Only the regular font has the phonetic signs and the letters of
            // many languages.
            let shown = self.text.get(from..end).unwrap_or_default();
            let face = match (bold, self.face) {
                (true, _) if BOLD_30.has_all(shown) => Face::Bold,
                (true, _) => Face::Regular,
                (false, face) => face,
            };
            let first = self.open.as_ref().map_or(0, |p| p.spans.start);
            match self.spans.get_mut(first..).and_then(<[Span]>::last_mut) {
                Some(last) if last.face == face && last.text.end == from => last.text.end = end,
                _ => self.spans.push(Span { face, text: from..end }),
            }
            if self.full() {
                self.text.push('…');
                if let Some(last) = self.spans.last_mut() {
                    last.text.end = self.text.len();
                }
                return;
            }
        }
    }

    fn marker(&mut self, s: &str) -> Range<usize> {
        self.store(s)
    }

    /// A line in bold that names what comes after it.
    pub fn heading(&mut self, s: &str) {
        self.face = Face::Regular;
        self.start(Para { heading: true, ..Para::default() });
        self.push(s);
        self.start(Para::default());
    }

    /// Adds the entry `data` of `word`, whose fields are `types` (the
    /// dictionary's `sametypesequence`), or say their type themselves if
    /// that's empty.
    pub fn add(&mut self, data: &[u8], types: &str, word: &str) {
        self.face = Face::Regular;
        self.start(Para::default());
        for (kind, field) in Fields::new(data, types) {
            let field = String::from_utf8_lossy(field);
            match kind {
                b'h' | b'k' => self.markup(&field, false),
                b'g' | b'x' => self.markup(&field, true),
                b't' | b'y' => self.set_phonetic(&field),
                b'm' | b'l' | b'w' | b'n' => self.plain(&field, word),
                // Pictures, sounds and names of files.
                _ => {}
            }
            self.face = Face::Regular;
            self.start(Para::default());
        }
    }

    fn set_phonetic(&mut self, s: &str) {
        let s = s.trim().trim_matches(['/', '[', ']']);
        if !s.is_empty() && self.phonetic.is_none() {
            let mut composed = String::new();
            nfc::push_composed(&mut composed, s);
            let at = self.store(&format!("/{composed}/"));
            self.phonetic = self.text.get(at.clone()).map(String::from);
            self.text.truncate(at.start);
        }
    }

    /// HTML, or with `lines` a format whose line ends count (Pango, XDXF).
    /// Reads what tags it can and drops the others.
    fn markup(&mut self, src: &str, lines: bool) {
        let mut tags = Tags { lines, ..Tags::default() };
        let mut rest = src;
        while !rest.is_empty() && !self.full() {
            let tag = rest.find('<').filter(|&i| rest.as_bytes().get(i + 1).is_some_and(|b| b.is_ascii_alphabetic() || b"/!?".contains(b)));
            let Some(at) = tag else {
                // A "<" that starts no tag is text.
                let end = rest.find('<').map_or(rest.len(), |i| i + 1);
                let (text, after) = rest.split_at(end);
                tags.text(self, text);
                rest = after;
                continue;
            };
            let (text, after) = rest.split_at(at);
            tags.text(self, text);
            let close = if after.starts_with("<!--") { "-->" } else { ">" };
            let Some(end) = after.find(close) else { break };
            tags.tag(self, after.get(1..end).unwrap_or_default());
            rest = after.get(end + close.len()..).unwrap_or_default();
        }
    }

    /// Plain text: joins the lines a file was wrapped at, and finds numbered
    /// meanings, parts of speech and quoted examples, as `WordNet` files
    /// write them.
    fn plain(&mut self, src: &str, word: &str) {
        let mut item = Item::default();
        let mut wrapped = false;
        // The meaning before an example had a number.
        let mut numbered_item = false;
        for (i, line) in src.lines().enumerate() {
            let text = line.trim();
            if text.is_empty() {
                wrapped = false;
                continue;
            }
            // The entry often repeats its word on a line of its own.
            if i == 0 && text.eq_ignore_ascii_case(word) {
                continue;
            }
            // An example on a line of its own, as Open English WordNet has them.
            if let Some(example) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
                let indent = u8::from(numbered_item || !item.number.is_empty());
                numbered_item = indent > 0;
                self.item(&core::mem::take(&mut item));
                self.example(example, indent);
                wrapped = false;
                continue;
            }
            let (part, after) = part_of_speech(text);
            let number = numbered(after);
            if part.is_some() && (number.is_some() || after.is_empty()) || number.is_some() {
                self.item(&core::mem::take(&mut item));
                if let Some(part) = part {
                    self.heading(part);
                }
                let (number, after) = number.unwrap_or(("", after));
                numbered_item = false;
                item = Item { number: String::from(number), text: String::from(after) };
            } else if wrapped && !item.text.is_empty() {
                item.text.push(' ');
                item.text.push_str(text);
            } else {
                self.item(&core::mem::take(&mut item));
                item.text = String::from(text);
            }
            wrapped = line.chars().count() >= WRAPPED;
            if self.full() {
                return;
            }
        }
        self.item(&item);
    }

    /// One meaning of a plain text entry, its quoted examples on lines of
    /// their own.
    fn item(&mut self, item: &Item) {
        let marker = self.marker(&item.number);
        let indent = u8::from(!item.number.is_empty());
        self.start(Para { marker, indent, ..Para::default() });
        let mut rest = item.text.as_str();
        while !self.full()
            && let Some((before, quoted)) = before_example(rest)
        {
            let (example, after) = quoted.split_once('"').unwrap_or((quoted, ""));
            self.unlinked(before);
            self.example(example, indent);
            rest = after;
        }
        self.unlinked(rest.trim_start_matches([';', ',']));
    }

    /// An example under the meaning before it. More text goes on under it.
    fn example(&mut self, s: &str, indent: u8) {
        self.start(Para { indent, tight: true, ..Para::default() });
        self.face = Face::Italic;
        self.unlinked(s);
        self.face = Face::Regular;
        self.start(Para { indent, tight: true, ..Para::default() });
    }

    /// Text whose links to other entries stand in braces.
    fn unlinked(&mut self, s: &str) {
        for part in s.split(['{', '}']) {
            self.push(part);
        }
    }

    /// Whether there's anything to read.
    pub fn is_empty(&self) -> bool {
        self.paras.is_empty()
    }
}

/// A meaning of a plain text entry.
#[derive(Default)]
struct Item {
    number: String,
    text: String,
}

/// Splits `s` at the first quote that starts an example (`; "` or `: "`), in
/// one pass.
fn before_example(s: &str) -> Option<(&str, &str)> {
    s.match_indices('"').find_map(|(i, _)| {
        let (before, quoted) = s.split_at_checked(i)?;
        let before = before.strip_suffix("; ").or_else(|| before.strip_suffix(": "))?;
        Some((before, quoted.get(1..)?))
    })
}

/// A part of speech at the start of a line, and what follows it.
fn part_of_speech(line: &str) -> (Option<&'static str>, &str) {
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    // "v.", or "[v]".
    let name = match first.trim_matches(['[', ']', '.']) {
        "n" | "noun" => "noun",
        "v" | "verb" => "verb",
        "adj" | "a" | "s" | "adjective" => "adjective",
        "adv" | "r" | "adverb" => "adverb",
        "conj" | "conjunction" => "conjunction",
        "prep" | "preposition" => "preposition",
        _ => return (None, line),
    };
    (Some(name), rest.trim_start())
}

/// The number of a meaning ("2:", "2.", "2)") and what follows it. A colon
/// alone starts the only meaning of a word.
fn numbered(line: &str) -> Option<(&str, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = line.split_at_checked(digits)?;
    let mut rest = rest.chars();
    let end = rest.next()?;
    let rest = rest.as_str();
    let ends = if number.is_empty() { end == ':' } else { matches!(end, ':' | '.' | ')') };
    (digits <= 3 && ends && rest.starts_with(' ')).then(|| (number, rest.trim_start()))
}

/// Open tags while markup is read.
#[derive(Default)]
struct Tags {
    lines: bool,
    bold: u32,
    italic: u32,
    /// Inside a tag whose text isn't shown: how many are open.
    hidden: u32,
    /// The open lists: the last number used, or `None` for bullets.
    lists: Vec<Option<u32>>,
    phonetic: Option<String>,
}

impl Tags {
    fn text(&mut self, out: &mut Text, raw: &str) {
        if self.hidden > 0 || raw.is_empty() {
            return;
        }
        let text = xml::decoded(raw);
        if let Some(phonetic) = &mut self.phonetic {
            phonetic.push_str(&text);
            return;
        }
        out.face = match (self.bold > 0, self.italic > 0) {
            (true, _) => Face::Bold,
            (false, true) => Face::Italic,
            (false, false) => Face::Regular,
        };
        if !self.lines {
            return out.push(&text);
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.block(out, false);
            }
            out.push(line);
        }
    }

    /// The indent of the open lists.
    fn indent(&self) -> u8 {
        u8::try_from(self.lists.len()).unwrap_or(MAX_INDENT).min(MAX_INDENT)
    }

    /// Starts a paragraph, unless one that waits for its text has a marker.
    fn block(&self, out: &mut Text, tight: bool) {
        if out.open.is_some() || out.next.marker.is_empty() {
            out.start(Para { indent: self.indent(), tight, ..Para::default() });
        }
    }

    fn tag(&mut self, out: &mut Text, tag: &str) {
        let (closes, tag) = tag.strip_prefix('/').map_or((false, tag), |t| (true, t));
        let name = tag.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("").to_ascii_lowercase();
        let empty = tag.ends_with('/');
        let count = |n: &mut u32| *n = if closes { n.saturating_sub(1) } else { n.saturating_add(u32::from(!empty)) };
        match name.as_str() {
            // The word again, and links to sounds and pictures.
            "style" | "script" | "head" | "title" | "rref" => count(&mut self.hidden),
            "k" if self.lines => count(&mut self.hidden),
            "tr" if self.lines => {
                if !closes {
                    self.phonetic = Some(String::new());
                } else if let Some(phonetic) = self.phonetic.take() {
                    out.set_phonetic(&phonetic);
                }
            }
            "b" | "strong" => count(&mut self.bold),
            "i" | "em" | "cite" | "abr" => count(&mut self.italic),
            "ex" => {
                self.block(out, true);
                count(&mut self.italic);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => out.start(Para { heading: !closes, ..Para::default() }),
            "br" => self.block(out, true),
            "p" | "div" | "blockquote" | "dl" | "dt" | "table" | "tr" | "hr" | "def" | "article" | "section" => self.block(out, false),
            "dd" => {
                self.block(out, true);
                if !closes && out.next.marker.is_empty() {
                    out.next.indent = self.indent().max(1);
                }
            }
            "td" | "th" => out.space = true,
            "ol" | "ul" => {
                if closes {
                    self.lists.pop();
                } else if self.lists.len() < 32 {
                    self.lists.push((name == "ol").then_some(0));
                }
                self.block(out, false);
            }
            "li" => {
                out.start(Para { indent: self.indent(), ..Para::default() });
                if !closes {
                    let marker = match self.lists.last_mut() {
                        Some(Some(n)) => {
                            *n = n.saturating_add(1);
                            format!("{n}")
                        }
                        Some(None) | None => String::from("•"),
                    };
                    out.next.marker = out.marker(&marker);
                    out.next.indent = out.next.indent.max(1);
                }
            }
            _ => {}
        }
    }
}

/// The fields of an entry's data, with their types.
struct Fields<'a> {
    data: &'a [u8],
    types: core::slice::Iter<'a, u8>,
    /// The types come from the dictionary, not from the data.
    same: bool,
}

impl<'a> Fields<'a> {
    fn new(data: &'a [u8], types: &'a str) -> Self {
        Self { data, types: types.as_bytes().iter(), same: !types.is_empty() }
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u8, &'a [u8]);

    /// Damaged data ends early, or gives what's left as the last field.
    fn next(&mut self) -> Option<Self::Item> {
        let kind = if self.same {
            *self.types.next()?
        } else {
            let (&kind, rest) = self.data.split_first()?;
            self.data = rest;
            kind
        };
        // With the dictionary's types, the last field runs to the end.
        let last = self.same && self.types.len() == 0;
        let (field, rest) = if last {
            (self.data, &[][..])
        } else if kind.is_ascii_uppercase() {
            let (size, rest) = self.data.split_first_chunk::<4>()?;
            // Fits: a usize has 32 bits at least.
            rest.split_at_checked(u32::from_be_bytes(*size) as usize).unwrap_or((rest, &[]))
        } else {
            let end = self.data.iter().position(|&b| b == 0).unwrap_or(self.data.len());
            (self.data.get(..end)?, self.data.get(end + 1..).unwrap_or_default())
        };
        self.data = rest;
        Some((kind, field))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The paragraphs, one a line: "#" heading, ">" per indent, the marker,
    /// "+" tight, "*bold*" and "_italic_".
    pub fn dump(t: &Text) -> String {
        let mut out = String::new();
        for p in &t.paras {
            out.push_str(if p.heading { "# " } else { "" });
            out.push_str(&">".repeat(usize::from(p.indent)));
            if !p.marker.is_empty() {
                out.push_str(&format!("[{}]", &t.text[p.marker.clone()]));
            }
            out.push_str(if p.tight { "+" } else { "" });
            for s in &t.spans[p.spans.clone()] {
                let mark = match s.face {
                    Face::Regular => "",
                    Face::Bold if p.heading => "",
                    Face::Bold => "*",
                    Face::Italic => "_",
                };
                out.push_str(&format!("{mark}{}{mark}", &t.text[s.text.clone()]));
            }
            out.push('\n');
        }
        out
    }

    fn of(data: &str, types: &str) -> Text {
        let mut t = Text::default();
        t.add(data.as_bytes(), types, "word");
        t
    }

    #[test]
    fn html_becomes_paragraphs() {
        let t = of("<style>b{}</style><b>verb</b><ol><li>To <i>accept</i>\n  that &amp; more.<br/><i>She did.</i></li><li>Second<ul><li>inner</li></ul></li></ol><p>End 1 < 2", "h");
        assert_eq!(dump(&t), "*verb*\n>[1]To_ accept_ that & more.\n>+_She did._\n>[2]Second\n>>[•]inner\nEnd 1 < 2\n");
        // Broken markup never hides the text before it.
        assert_eq!(dump(&of("a </b></i></ol> b <i unclosed", "h")), "a\nb\n");
        assert_eq!(dump(&of("<!-- <b>no</b> -->yes", "h")), "yes\n");
    }

    #[test]
    fn xdxf_and_pango_keep_their_lines() {
        let t = of("<k>word</k>\n<tr>wɜːd</tr>\n<b>1.</b> a unit\n<ex>in a word</ex>", "x");
        assert_eq!(t.phonetic.as_deref(), Some("/wɜːd/"));
        assert_eq!(dump(&t), "*1.* a unit\n+_in a word_\n");
        assert_eq!(dump(&of("<b>one</b>\ntwo", "g")), "*one*\ntwo\n");
    }

    #[test]
    fn plain_text_like_wordnet_gets_its_meanings() {
        let src = "word\n     n 1: a unit of language that native speakers can identify; \"words\n          are the blocks\"; \"he hardly said ten words\"\n     2: a brief statement [syn: {Son}, {Logos}]\n     v : put into words or an expression";
        assert_eq!(
            dump(&of(src, "m")),
            "# noun\n>[1]a unit of language that native speakers can identify\n>+_words are the blocks_\n>+_he hardly said ten words_\n>[2]a brief statement [syn: Son, Logos]\n# verb\nput into words or an expression\n"
        );
        assert_eq!(dump(&of("n 1: a unit: \"first one\"; \"second one\"", "m")), "# noun\n>[1]a unit\n>+_first one_\n>+_second one_\n");
        assert_eq!(dump(&of("first line\nsecond line\n\n1) one\n2) two", "m")), "first line\nsecond line\n>[1]one\n>[2]two\n");
    }

    #[test]
    fn open_english_wordnet_gets_its_examples() {
        // The layout its `scripts/stardict.py` writes: nothing is wrapped.
        let src = "[v]\n1. declare to be true or admit the existence or reality or truth of (synonyms: admit)\n   \"He admitted his errors\"\n   \"She acknowledged that she might have forgotten\"\n2. report the receipt of something at length, in one long line (synonyms: receipt)\n[adj]\n1. recognized";
        assert_eq!(
            dump(&of(src, "m")),
            "# verb\n>[1]declare to be true or admit the existence or reality or truth of (synonyms: admit)\n>+_He admitted his errors_\n>+_She acknowledged that she might have forgotten_\n>[2]report the receipt of something at length, in one long line (synonyms: receipt)\n# adjective\n>[1]recognized\n"
        );
        assert_eq!(dump(&of("\"quoted\"", "m")), "+_quoted_\n");
    }

    #[test]
    fn fields_come_from_the_dictionary_or_the_data() {
        let t = of("wɜːd\0a unit", "tm");
        assert_eq!((t.phonetic.as_deref(), dump(&t)), (Some("/wɜːd/"), "a unit\n".into()));
        let t = of("twɜːd\0W\0\0\0\u{3}abcma unit\0hand <b>more</b>\0", "");
        assert_eq!((t.phonetic.as_deref(), dump(&t)), (Some("/wɜːd/"), "a unit\nand* more*\n".into()));
        // Sizes past the end, no zero, unknown types.
        for data in ["W\u{7f}\u{7f}\u{7f}\u{7f}abc", "W", "m", "zabc", ""] {
            assert_eq!(dump(&of(data, "")), "", "{data:?}");
        }
        assert_eq!(dump(&of("mno end", "")), "no end\n");
    }

    #[test]
    fn long_entries_are_cut_and_garbage_never_panics() {
        let t = of(&"word ".repeat(100_000), "m");
        assert!(t.text.len() < MAX_TEXT + 200 && t.text.ends_with('…'));
        assert!(of(&"x".repeat(100_000), "m").text.len() < MAX_TEXT + 200, "one word");
        assert!(of(&": \"\"".repeat(16_000), "m").paras.len() <= MAX_PARAS + 3);
        assert!(of(&"<li>a".repeat(50_000), "h").paras.len() <= MAX_PARAS + 1);
        let pieces = ["<", ">", "</", "<li>", "<ol>", "</ol>", "&", "&#x110000;", "<b", "é", "\u{301}", "\"", "; \"", "1:", "\n", "n ", " ", "\0", "<!--", "{", "<tr>", "</tr>", "<dd>"];
        let mut seed = 7u32;
        for round in 0..5000 {
            let mut s = String::new();
            for _ in 0..seed % 24 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push_str(pieces[(seed >> 8) as usize % pieces.len()]);
            }
            seed = seed.wrapping_add(round);
            for types in ["h", "x", "m", "tg", ""] {
                let t = of(&s, types);
                assert!(t.spans.iter().all(|s| t.text.get(s.text.clone()).is_some()), "{s:?}");
            }
        }
    }

    #[test]
    fn letters_the_font_lacks_lose_only_their_marks() {
        // Bold has no phonetic signs: that word is regular.
        assert_eq!(dump(&of("<b>say wɜːd now</b>", "h")), "*say* wɜːd* now*\n");
        assert_eq!(dump(&of("e\u{323}\u{302} x\u{333}y a\u{200B}b", "m")), "ệ xy ab\n");
    }
}
