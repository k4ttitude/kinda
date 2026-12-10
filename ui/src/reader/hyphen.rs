//! Where a word may break with a hyphen, from the English (US) hyphenation
//! patterns: Knuth and Liang's TeX patterns with Kuiken's additions
//! (`hyph-en-us`), compiled into `hypher`. Layout asks once per full line,
//! about the word that overflows it, when it lays out a chapter; drawing
//! never asks.

use hypher::Lang;

/// The longest word, in bytes, the patterns take: `hypher` hyphenates
/// longer ones only with its `alloc` feature, and panics without it. A
/// longer word is cut where it overflows, as before.
const MAX_WORD: usize = hypher::MAX_INLINE_SIZE;

/// Byte offsets in `word` where English allows a hyphen, in order. Leading
/// and trailing punctuation ("(word),") is skipped; a word with anything but
/// letters inside (digits, apostrophes, a soft hyphen) or over `MAX_WORD`
/// bytes gives none. English keeps two letters before a break and three
/// after.
pub fn points(word: &str) -> impl Iterator<Item = usize> + '_ {
    let start = word.find(char::is_alphabetic).unwrap_or(word.len());
    let core = word[start..].trim_end_matches(|c: char| !c.is_alphabetic());
    let end = start + core.len();
    let usable = !core.is_empty() && core.len() <= MAX_WORD && core.chars().all(char::is_alphabetic);
    usable
        .then(|| hypher::hyphenate(core, Lang::English))
        .into_iter()
        .flatten()
        .scan(start, |at, syllable| {
            *at += syllable.len();
            Some(*at)
        })
        // The last syllable ends the word: no break there.
        .filter(move |&at| at < end)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn split(word: &str) -> Vec<&str> {
        let mut parts = Vec::new();
        let mut last = 0;
        for at in points(word) {
            parts.push(&word[last..at]);
            last = at;
        }
        parts.push(&word[last..]);
        parts
    }

    #[test]
    fn english_words_break_between_syllables() {
        assert_eq!(split("extensive"), ["ex", "ten", "sive"]);
        assert_eq!(split("hyphenation"), ["hy", "phen", "ation"]);
        assert_eq!(split("(Representatives),"), ["(Rep", "re", "sen", "ta", "tives),"], "punctuation stays on the ends");
        assert_eq!(split("the"), ["the"], "too short");
    }

    #[test]
    fn odd_words_dont_break_and_dont_panic() {
        for word in ["", "...", "don't", "B52s", "extra\u{AD}ordinary", "Việt", "ab", "\u{0}", "'''a'''"] {
            assert!(points(word).count() <= 1, "{word:?}: {:?}", split(word));
        }
        assert_eq!(points("don't").count(), 0);
        assert_eq!(points("extra\u{AD}ordinary").count(), 0, "the book's own hyphens decide");
        // Longer than the patterns take without allocating: no break, no panic.
        let long = "a".repeat(MAX_WORD + 1);
        assert_eq!(points(&long).count(), 0);
        assert!(points(&"pneumonoultramicroscopicsilicovolcanoconiosis"[..MAX_WORD]).count() > 3);
    }
}
