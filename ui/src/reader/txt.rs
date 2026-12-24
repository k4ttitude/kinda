//! Plain text books. The file is decoded once (UTF-8, UTF-16 with a byte
//! order mark, or Windows-1252 when it isn't valid UTF-8), line ends made
//! `\n`, and composed (NFC). It is split into paragraphs and cut into
//! chapters at chapter headings ("Chapter 3", "CHƯƠNG IV", "Part One", or a
//! numbered title such as "1. Biên giới" before a long paragraph), which
//! also make the table of contents. A book without headings is cut into
//! sections of about `SECTION` bytes, so no chapter is slow to lay out.
//!
//! Two paragraph styles are common: hard-wrapped (Project Gutenberg: lines
//! of about 70 characters, a blank line or an indent between paragraphs) and
//! one line per paragraph. `parse` tells them apart by line lengths.

use alloc::{string::String, vec, vec::Vec};
use core::ops::Range;

use crate::storage::{Storage, StorageError};

use super::{
    TocEntry,
    doc::{Block, BlockKind, Doc, DocBuilder},
    nfc,
};

/// Target size of a chapter without headings, in bytes.
const SECTION: usize = 64 << 10;
/// A chapter longer than this is split at the next paragraph, so it can run
/// over by one.
pub(super) const MAX_CHAPTER: usize = 128 << 10;
/// Longest line that can be a heading, in bytes.
const MAX_HEADING: usize = 80;
/// A numbered title ("1. Biên giới") counts as a heading only before a
/// paragraph at least this long, so numbered lists and contents pages don't.
const NUMBERED_BODY: usize = 200;

/// A parsed TXT book.
#[derive(Debug)]
pub struct Txt {
    text: String,
    /// Hard-wrapped: lines join into paragraphs until a blank or indented line.
    wrapped: bool,
    /// Each chapter's byte range in `text`.
    chapters: Vec<Range<u32>>,
    /// Where each heading paragraph starts in `text`, sorted.
    headings: Vec<u32>,
    toc: Vec<TocEntry>,
    /// The file's size and its last bytes, to know it again.
    size: u64,
    tail: Vec<u8>,
}

/// Bytes kept of a file's end.
const TAIL: usize = 1024;

impl Txt {
    /// Parses a TXT file, taking its bytes to avoid holding a second copy.
    pub fn parse(bytes: Vec<u8>) -> Self {
        let size = bytes.len() as u64;
        let tail = bytes.get(bytes.len().saturating_sub(TAIL)..).unwrap_or_default().to_vec();
        let text = decode(bytes);
        let wrapped = is_wrapped(&text);
        let mut chapters: Vec<Range<u32>> = Vec::new();
        let mut headings = Vec::new();
        let mut toc = Vec::new();
        let mut start = 0usize;
        let mut paras = paragraphs(&text, wrapped).peekable();
        while let Some(p) = paras.next() {
            let para = &text[p.clone()];
            let heading = match heading_kind(para) {
                Some(HeadingKind::Word) => true,
                Some(HeadingKind::Numbered) => {
                    paras.peek().is_some_and(|next| next.len() >= NUMBERED_BODY && heading_kind(&text[next.clone()]).is_none())
                }
                None => false,
            };
            let long = p.start - start >= MAX_CHAPTER || (toc.is_empty() && p.start - start >= SECTION);
            if p.start > start && (heading || long) {
                chapters.push(start as u32..p.start as u32);
                start = p.start;
            }
            if heading {
                headings.push(p.start as u32);
                toc.push(TocEntry { title: collapse(para), level: 0, chapter: chapters.len() as u32, offset: 0 });
            }
        }
        drop(paras);
        if start < text.len() || chapters.is_empty() {
            chapters.push(start as u32..text.len() as u32);
        }
        Self { text, wrapped, chapters, headings, toc, size, tail }
    }

    /// Whether the file at `path` has the size and the end this was parsed
    /// from.
    ///
    /// # Errors
    ///
    /// The card's error, `NotFound` if the file is gone.
    pub fn is_unchanged(&self, storage: &mut impl Storage, path: &str) -> Result<bool, StorageError> {
        if storage.size(path)? != self.size {
            return Ok(false);
        }
        let mut tail = vec![0; self.tail.len()];
        let n = storage.read_at(path, self.size.saturating_sub(tail.len() as u64), &mut tail)?;
        Ok(n == tail.len() && tail == self.tail)
    }

    pub fn chapter_count(&self) -> usize {
        self.chapters.len()
    }

    /// Each chapter's size in bytes, for progress through the book.
    pub fn weights(&self) -> impl Iterator<Item = u32> + '_ {
        self.chapters.iter().map(|r| r.end - r.start)
    }

    pub fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    /// For tests that need contents a TXT can't give (two entries at one place).
    #[cfg(test)]
    pub(crate) fn toc_mut(&mut self) -> &mut Vec<TocEntry> {
        &mut self.toc
    }

    pub fn chapter(&self, index: usize) -> Doc {
        let Some(range) = self.chapters.get(index) else { return Doc::default() };
        let (start, end) = (range.start as usize, range.end as usize);
        let mut b = DocBuilder::new();
        for p in paragraphs(&self.text[start..end], self.wrapped) {
            let at = (start + p.start) as u32;
            let heading = self.headings.binary_search(&at).is_ok();
            let kind = if heading { BlockKind::Heading(2) } else { BlockKind::Paragraph };
            b.start_block(Block { kind, ..Block::default() });
            b.push_text(&self.text[start + p.start..start + p.end]);
        }
        b.finish()
    }
}

/// Decodes a text file to composed UTF-8 with `\n` line ends. Valid UTF-8
/// without combining marks or carriage returns is used as it is, no copy.
pub fn decode(bytes: Vec<u8>) -> String {
    let text = match bytes.as_slice() {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => e.as_bytes().iter().map(|&b| cp1252(b)).collect(),
        },
    };
    let text = if text.contains('\r') {
        // "\r\n" (Windows) and a lone "\r" (old Mac) both end a line.
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    };
    if nfc::has_marks(&text) {
        let mut composed = String::with_capacity(text.len());
        nfc::push_composed(&mut composed, &text);
        composed
    } else {
        text
    }
}
fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let words = bytes.as_chunks::<2>().0.iter().map(|&c| word(c));
    char::decode_utf16(words).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// Windows-1252, the usual encoding of old Western text files.
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

/// Hard-wrapped text has short lines that mostly continue on the next line.
fn is_wrapped(text: &str) -> bool {
    let (mut lines, mut bytes, mut continued) = (0usize, 0usize, 0usize);
    let mut prev_filled = false;
    for line in text.lines().take(4000) {
        let filled = !line.trim().is_empty();
        if filled {
            lines += 1;
            bytes += line.len();
            if prev_filled {
                continued += 1;
            }
        }
        prev_filled = filled;
    }
    lines > 0 && bytes / lines < 90 && continued * 2 > lines
}

/// Byte ranges of the paragraphs of `text`, trimmed. In wrapped text a
/// paragraph also ends before an indented line or a heading.
fn paragraphs(text: &str, wrapped: bool) -> impl Iterator<Item = Range<usize>> + '_ {
    let base = text.as_ptr() as usize;
    let mut lines = text.split('\n').peekable();
    core::iter::from_fn(move || {
        // Skip blank lines.
        let first = loop {
            let line = lines.next()?;
            if !line.trim().is_empty() {
                break line;
            }
        };
        let start = first.as_ptr() as usize - base;
        let mut end = start + first.len();
        if wrapped && heading_kind(first).is_none() {
            while let Some(next) = lines.peek() {
                let indented = next.starts_with([' ', '\t', '\u{3000}']);
                if next.trim().is_empty() || indented || heading_kind(next).is_some() {
                    break;
                }
                end = next.as_ptr() as usize - base + next.len();
                lines.next();
            }
        }
        let para = &text[start..end];
        let lead = para.len() - para.trim_start().len();
        Some(start + lead..start + para.trim_end().len())
    })
}

/// How a line looks like a heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeadingKind {
    /// "Chapter 3", "Part One: The Road", "Prologue".
    Word,
    /// "12. Biên giới Khoa học": counts only before a long paragraph.
    Numbered,
}

/// Words that start a chapter heading, lowercase. "hồi" is also "back
/// when", so like all of these it needs a number and nothing but a title
/// after it.
const HEADING_WORDS: [&str; 9] = ["chapter", "part", "book", "chương", "chuong", "phần", "quyển", "hồi", "volume"];
/// Headings that stand alone, lowercase.
const HEADING_ALONE: [&str; 6] = ["prologue", "epilogue", "lời mở đầu", "lời kết", "phụ lục", "lời nói đầu"];

/// `a` equals lowercase `lower`, ignoring case, without allocating.
fn eq_lower(a: &str, lower: &str) -> bool {
    a.chars().flat_map(char::to_lowercase).eq(lower.chars())
}

fn heading_kind(line: &str) -> Option<HeadingKind> {
    let line = line.trim();
    let first = line.chars().next()?;
    if line.len() > MAX_HEADING {
        return None;
    }
    // Cheap rejection for most lines: the first letter of every heading word,
    // or a digit.
    let lead = first.to_lowercase().next().unwrap_or(first);
    if !matches!(lead, 'c' | 'p' | 'b' | 'q' | 'h' | 'v' | 'e' | 'l' | '0'..='9') {
        return None;
    }
    if lead.is_ascii_digit() {
        return numbered(line).then_some(HeadingKind::Numbered);
    }
    let trimmed = line.trim_end_matches(['.', ':']);
    if HEADING_ALONE.iter().any(|h| eq_lower(trimmed, h)) {
        return Some(HeadingKind::Word);
    }
    let word_end = line.find(|c: char| !c.is_alphabetic()).unwrap_or(line.len());
    let (word, rest) = line.split_at(word_end);
    if !HEADING_WORDS.iter().any(|h| eq_lower(word, h)) {
        return None;
    }
    let rest = rest.trim_start();
    let number_end = rest.find(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | ',' | '-' | '—' | '–')).unwrap_or(rest.len());
    let (number, after) = rest.split_at(number_end);
    // A lone "I" is a numeral only in an all-caps line ("PART I"), not in
    // "Part I think he lied."
    let caps = !line.chars().any(char::is_lowercase);
    if !is_number(number) || (number == "I" && !caps && !after.trim().is_empty()) {
        return None;
    }
    title_after(after).then_some(HeadingKind::Word)
}

/// What may follow a heading's number: nothing, or a separator and a title
/// that isn't a sentence ("Chapter 2: The Road", "CHAPTER I.").
fn title_after(after: &str) -> bool {
    let after = after.trim();
    if after.is_empty() || matches!(after, "." | ":") {
        return true;
    }
    let Some(title) = after.strip_prefix([':', '.', '-', '—', '–']) else { return false };
    let title = title.trim();
    !title.is_empty() && !title.ends_with([',', ';']) && title.chars().next().is_some_and(|c| !c.is_lowercase())
}

/// "12. Title": digits, a dot, then a capitalized title that isn't a
/// sentence.
fn numbered(line: &str) -> bool {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let Some(rest) = line[digits..].strip_prefix(". ") else { return false };
    let rest = rest.trim();
    digits <= 3
        && rest.chars().next().is_some_and(char::is_uppercase)
        && !rest.ends_with(['.', ',', ';', '?', '!'])
}

/// Words that count as chapter numbers, lowercase.
const NUMBER_WORDS: [&str; 34] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "first", "second",
    "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth", "last", "final", "một", "hai", "ba", "bốn",
    "năm", "sáu", "bảy", "tám", "chín", "mười",
];

/// A chapter number: digits, a roman numeral, or a number word.
fn is_number(token: &str) -> bool {
    !token.is_empty()
        && (token.bytes().all(|b| b.is_ascii_digit())
            || token.bytes().all(|b| b"ivxlcdmIVXLCDM".contains(&b))
            || NUMBER_WORDS.iter().any(|w| eq_lower(token, w)))
}

/// `s` with runs of whitespace as single spaces.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

#[cfg(test)]
mod tests {
    use alloc::{format, vec};

    use super::*;

    #[test]
    fn decodes_bom_utf16_and_cp1252() {
        assert_eq!(decode(b"\xEF\xBB\xBFhi".to_vec()), "hi");
        assert_eq!(decode(vec![0xFF, 0xFE, b'h', 0, 0xE9, 0]), "hé");
        assert_eq!(decode(vec![0xFE, 0xFF, 0, b'h', 0x1E, 0xC7]), "hệ");
        assert_eq!(decode(b"caf\xE9 \x93ok\x94".to_vec()), "café “ok”");
        assert_eq!(decode("Việt".as_bytes().to_vec()), "Việt");
    }

    #[test]
    fn hard_wrapped_lines_join_into_paragraphs() {
        let text = "This is a line that wraps\nonto the next one.\n\nSecond paragraph\nalso wraps here.\n\nThird is\nthree lines\nlong.\n";
        let txt = Txt::parse(text.as_bytes().to_vec());
        assert!(txt.wrapped);
        let doc = txt.chapter(0);
        let paras: Vec<&str> = doc.blocks.iter().map(|b| doc.block_text(b)).collect();
        assert_eq!(paras, ["This is a line that wraps onto the next one.", "Second paragraph also wraps here.", "Third is three lines long."]);
    }

    #[test]
    fn one_line_per_paragraph() {
        let long = "A paragraph written as one long line, as many Vietnamese text files are, without hard wraps at all here.";
        let text = format!("{long}\n{long}\n{long}\n");
        let txt = Txt::parse(text.as_bytes().to_vec());
        assert!(!txt.wrapped);
        assert_eq!(txt.chapter(0).blocks.len(), 3);
    }

    #[test]
    fn headings_cut_chapters_and_make_the_toc() {
        let body = "Some text that is long enough to be a paragraph of a book chapter, and then some more words.\n";
        let text = format!(
            "Title Page\n\nCHAPTER I.\n\n{body}\nChapter 2: The Road\n\n{body}\nChương 3\n\n{body}\nBook keeping is dull.\n"
        );
        let txt = Txt::parse(text.as_bytes().to_vec());
        let titles: Vec<&str> = txt.toc().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["CHAPTER I.", "Chapter 2: The Road", "Chương 3"]);
        assert_eq!(txt.chapter_count(), 4, "front matter plus three chapters");
        assert_eq!(txt.toc()[0].chapter, 1);
        let doc = txt.chapter(1);
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading(2));
        assert_eq!(doc.block_text(&doc.blocks[0]), "CHAPTER I.");
        assert_eq!(txt.weights().map(|w| w as usize).sum::<usize>(), txt.text.len());
    }

    #[test]
    fn books_without_headings_get_sections() {
        let para = "word ".repeat(200);
        let text = vec![para.as_str(); 200].join("\n\n");
        let txt = Txt::parse(text.as_bytes().to_vec());
        assert!(txt.toc().is_empty());
        assert!(txt.chapter_count() >= text.len() / SECTION);
        assert!(txt.weights().all(|w| (w as usize) < SECTION + 2 * para.len()));
    }

    #[test]
    fn carriage_returns_and_indents_end_lines_and_paragraphs() {
        assert_eq!(decode(b"a\r\nb\rc".to_vec()), "a\nb\nc");
        // Old Mac line ends: three paragraphs, not one.
        let text = "First line of a paragraph\rcontinues here\rand here.\r\rSecond one\rwraps too\rlike that.\r\rThird\rends\rhere.\r";
        assert_eq!(Txt::parse(text.as_bytes().to_vec()).chapter(0).blocks.len(), 3);
        // Wrapped text that marks paragraphs with an indent, no blank lines.
        let text = "  The first paragraph is\nwrapped over lines.\n  The second is\nwrapped as well.\n  A third\nends it here.\n";
        let txt = Txt::parse(text.as_bytes().to_vec());
        assert!(txt.wrapped);
        assert_eq!(txt.chapter(0).blocks.len(), 3);
    }

    #[test]
    fn heading_lookalikes_are_text() {
        for line in ["Part I think he lied.", "Hồi 1975, tôi mới mười tuổi.", "Book keeping is dull.", "Chapter and verse, he said", "part of it"] {
            assert_eq!(heading_kind(line), None, "{line}");
        }
        for line in ["CHAPTER I.", "Chapter 2: The Road", "PART I", "Part One", "Chương 12", "Hồi 3 - Gặp lại", "Prologue", "Lời mở đầu"] {
            assert_eq!(heading_kind(line), Some(HeadingKind::Word), "{line}");
        }
        assert_eq!(heading_kind("1. Biên giới Khoa học"), Some(HeadingKind::Numbered));
        assert_eq!(heading_kind("3. Then we left."), None);
    }

    #[test]
    fn numbered_titles_before_long_paragraphs_are_chapters() {
        let body = "Một đoạn văn dài kể về những gì đã xảy ra trong chương này, với đủ chữ để không thể là một dòng mục lục ngắn. ".repeat(3);
        // A contents list (numbered lines in a row) first, then real chapters.
        let text = format!("1. Biên giới Khoa học\n2. Bi a\n3. Xạ thủ\n\n1. Biên giới Khoa học\n{body}\n2. Bi a\n{body}\n");
        let txt = Txt::parse(text.as_bytes().to_vec());
        let titles: Vec<&str> = txt.toc().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["1. Biên giới Khoa học", "2. Bi a"]);
    }

    #[test]
    fn decomposed_headings_are_found_and_composed() {
        let text = "CHU\u{31b}O\u{31b}NG 1\n\nNo\u{301}i ve\u{300} chuye\u{323}\u{302}n cu\u{303}.\n";
        let txt = Txt::parse(text.as_bytes().to_vec());
        assert_eq!(txt.toc().len(), 1);
        assert_eq!(txt.toc()[0].title, "CHƯƠNG 1");
    }

    #[test]
    fn empty_file_has_one_empty_chapter() {
        let txt = Txt::parse(Vec::new());
        assert_eq!(txt.chapter_count(), 1);
        assert!(txt.chapter(0).blocks.is_empty());
    }
}
