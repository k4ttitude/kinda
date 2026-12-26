//! From the text on a page to the words to look for: what a book adds to a
//! word is taken off, and English endings lead back to the plain form.

use alloc::{format, string::String, vec::Vec};

use crate::reader::nfc;

/// The longest word worth looking for, in bytes.
const MAX_WORD: usize = 128;

/// `raw` as a dictionary writes it: composed (NFC), with plain apostrophes,
/// without soft hyphens and other invisible characters, and without the
/// punctuation around it.
pub(super) fn clean(raw: &str) -> String {
    let mut visible = String::new();
    for c in raw.chars() {
        match c {
            '\u{AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' => {}
            '’' | '‘' | 'ʼ' => visible.push('\''),
            '\u{2010}' | '\u{2011}' => visible.push('-'),
            c => visible.push(c),
        }
        if visible.len() > MAX_WORD {
            break;
        }
    }
    let mut out = String::new();
    nfc::push_composed(&mut out, visible.trim_matches(|c: char| !c.is_alphanumeric() && !nfc::is_mark(c)));
    out
}

/// The ways a dictionary may write `word`'s case, `word` first.
pub(super) fn cases(word: &str) -> Vec<String> {
    let lower = word.to_lowercase();
    let mut chars = lower.chars();
    let title = chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect());
    let mut out = Vec::from([String::from(word)]);
    for form in [lower, title] {
        if !out.contains(&form) {
            out.push(form);
        }
    }
    out
}

/// `word` without the English "'s" of a noun.
pub(super) fn without_possessive(word: &str) -> &str {
    word.strip_suffix("'s").or_else(|| word.strip_suffix("'S")).unwrap_or(word)
}

/// Whether `word`'s ending may be one of a verb or a plural ("asked",
/// "making", "books"). A word like that is looked up in its plain form too,
/// even if it has an entry of its own: "turned" has one, about a lathe. The
/// others aren't: "butter" isn't more "but", nor "apply" more "app".
pub(super) fn may_be_inflected(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    ["s", "ed", "ing"].iter().any(|ending| word.ends_with(ending))
}

/// The plain forms an English word may come from, the likeliest first:
/// "acknowledged" gives "acknowledge" before "acknowledg". Some are no words;
/// the dictionary tells. Empty for a word with other letters.
pub(super) fn plain_forms(word: &str) -> Vec<String> {
    /// The fewest letters left of a word: "thing" isn't "th" and an ending.
    const MIN_STEM: usize = 3;
    let word = word.to_ascii_lowercase();
    if !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut add = |stem: &str, end: &str| {
        let form = format!("{stem}{end}");
        if form.len() >= MIN_STEM && !out.contains(&form) {
            out.push(form);
        }
    };
    let stem = |ending: &str| word.strip_suffix(ending);
    // "tried" and "cities": two letters are enough before "ied" ("died").
    for ending in ["ies", "ied", "ier", "iest"] {
        if let Some(s) = stem(ending) {
            add(s, "y");
            add(s, "ie");
        }
    }
    if let Some(s) = stem("ily") {
        add(s, "y");
    }
    if let Some(s) = stem("ying").filter(|s| s.len() < MIN_STEM) {
        add(s, "ie");
    }
    if let Some(s) = stem("ves") {
        add(s, "f");
        add(s, "fe");
    }
    for ending in ["ing", "ed", "er", "est"] {
        let Some(s) = stem(ending).filter(|s| s.len() >= 2) else { continue };
        if let [.., a, b] = s.as_bytes()
            && a == b
        {
            // "stopped" is "stop"; "called" is "call".
            if !matches!(b, b'l' | b's' | b'f' | b'z') {
                add(&s[..s.len() - 1], "");
            }
            add(s, "");
            add(&s[..s.len() - 1], "");
        } else if s.len() >= MIN_STEM {
            // "acknowledged", "making": an e went before the ending, mostly
            // after these letters. "walked" lost none.
            let e_first = matches!(s.as_bytes(), [.., b'c' | b'e' | b'g' | b's' | b'u' | b'v' | b'z']) || short_vowel_then_consonant(s);
            add(s, if e_first { "e" } else { "" });
            add(s, if e_first { "" } else { "e" });
        } else if s.bytes().any(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')) && !s.ends_with('e') && !(ending == "ing" && s == "do") {
            // "used" and "dyed" lost an e. "thing" isn't "the", "need" isn't
            // "nee", "doing" isn't "doe".
            add(s, "e");
        }
    }
    if let Some(s) = stem("ly") {
        add(s, "");
        // "simply", "fully".
        add(s, "le");
        add(s, "l");
    }
    if let Some(s) = stem("es") {
        let hisses = ["s", "x", "z", "ch", "sh", "o"].iter().any(|end| s.ends_with(end));
        add(s, if hisses { "" } else { "e" });
        add(s, if hisses { "e" } else { "" });
    } else if let Some(s) = stem("s").filter(|s| !s.ends_with(['s', 'u', 'i'])) {
        add(s, "");
    }
    out
}

/// Whether `s` ends in one vowel and one consonant ("mak", "hop"), as words
/// that lose an e do.
fn short_vowel_then_consonant(s: &str) -> bool {
    let vowel = |b: &u8| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u');
    matches!(s.as_bytes(), [.., a, b, c] if !vowel(a) && vowel(b) && !vowel(c) && !matches!(c, b'w' | b'x' | b'y'))
}

/// How many letters differ between `a` and `b`: added, missing, changed or
/// swapped with their neighbour. `None` for more than `max`, or for words
/// longer than 32 letters.
pub(super) fn distance(a: &[char], b: &[char], max: usize) -> Option<usize> {
    const MAX_LEN: usize = 32;
    if a.len().abs_diff(b.len()) > max || a.len() > MAX_LEN || b.len() > MAX_LEN {
        return None;
    }
    // Rows of the usual table: the one before the last, the last, this one.
    let mut before = [0usize; MAX_LEN + 1];
    let mut last: [usize; MAX_LEN + 1] = core::array::from_fn(|i| i);
    for (i, &x) in a.iter().enumerate() {
        let mut row = [0; MAX_LEN + 1];
        row[0] = i + 1;
        let mut least = row[0];
        for (j, &y) in b.iter().enumerate() {
            let changed = last[j] + usize::from(x != y);
            let mut cost = changed.min(last[j + 1] + 1).min(row[j] + 1);
            if i > 0 && j > 0 && a[i - 1] == y && b[j - 1] == x {
                cost = cost.min(before[j - 1] + 1);
            }
            row[j + 1] = cost;
            least = least.min(cost);
        }
        if least > max {
            return None;
        }
        (before, last) = (last, row);
    }
    Some(last[b.len()]).filter(|&d| d <= max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_off_what_a_book_adds() {
        for (raw, word) in [
            ("“acknowledged,”", "acknowledged"),
            ("ac\u{AD}knowl\u{AD}edged", "acknowledged"),
            ("don’t", "don't"),
            ("(well\u{2011}known)", "well-known"),
            ("e\u{323}\u{302}", "ệ"),
            ("Việt", "Việt"),
            ("—…", ""),
            ("", ""),
        ] {
            assert_eq!(clean(raw), word, "{raw:?}");
        }
        assert!(clean(&"x".repeat(10_000)).len() <= MAX_WORD + 4);
        assert_eq!(cases("ĐẸP"), ["ĐẸP", "đẹp", "Đẹp"]);
        assert_eq!(cases("apple"), ["apple", "Apple"]);
        assert_eq!(cases(""), [""]);
        assert_eq!((without_possessive("Bennet's"), without_possessive("its")), ("Bennet", "its"));
    }

    #[test]
    fn english_endings_lead_to_the_plain_form() {
        for (word, plain) in [
            ("acknowledged", "acknowledge"), ("Walked", "walk"), ("stopped", "stop"), ("called", "call"), ("tried", "try"), ("died", "die"),
            ("making", "make"), ("running", "run"), ("walking", "walk"), ("lying", "lie"), ("falling", "fall"),
            ("cities", "city"), ("boxes", "box"), ("churches", "church"), ("houses", "house"), ("books", "book"), ("wolves", "wolf"), ("knives", "knife"),
            ("happily", "happy"), ("quickly", "quick"), ("simply", "simple"), ("fully", "full"),
            ("bigger", "big"), ("happiest", "happy"), ("larger", "large"), ("tallest", "tall"), ("agreed", "agree"), ("used", "use"),
        ] {
            let forms = plain_forms(word);
            assert!(forms.iter().take(3).any(|f| f == plain), "{word}: {forms:?}");
        }
        for word in ["thing", "bed", "this", "glass", "bus", "a", "", "đẹp", "red"] {
            let forms = plain_forms(word);
            assert!(forms.iter().all(|f| f.len() >= 3) && !forms.iter().any(|f| f == word), "{word}: {forms:?}");
        }
        for word in ["this", "thing", "need", "seed", "being", "doing", "bring"] {
            assert_eq!(plain_forms(word), Vec::<String>::new(), "{word}");
        }
        for (word, plain) in [("used", "use"), ("dyed", "dye"), ("owed", "owe"), ("suing", "sue")] {
            assert_eq!(plain_forms(word), [plain], "{word}");
        }
    }

    #[test]
    fn only_verb_and_plural_endings_ask_for_the_plain_form_too() {
        for word in ["asked", "Making", "books", "cities", "KNIVES"] {
            assert!(may_be_inflected(word), "{word}");
        }
        for word in ["butter", "number", "tallest", "apply", "quickly", "left", ""] {
            assert!(!may_be_inflected(word), "{word}");
        }
    }

    #[test]
    fn counts_letters_that_differ() {
        let d = |a: &str, b: &str| distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2);
        assert_eq!(d("bennet", "bonnet"), Some(1));
        assert_eq!(d("bennet", "benet"), Some(1));
        assert_eq!(d("recieve", "receive"), Some(1), "two letters swapped");
        assert_eq!((d("same", "same"), d("", ""), d("", "ab")), (Some(0), Some(0), Some(2)));
        assert_eq!((d("kitten", "sitting"), d("a", "abcd")), (None, None));
        assert_eq!(d(&"x".repeat(33), &"x".repeat(33)), None);
    }
}
