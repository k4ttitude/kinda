//! Canonical composition (NFC) for the characters the reader font has.
//! Vietnamese text often arrives decomposed ("e" + U+0323 + U+0302 for "ệ"),
//! and the baked font draws composed letters far better than stacked marks.
//! `build.rs` bakes the composition pairs and combining classes from the
//! Unicode data; marks that don't compose stay, and the font draws them over
//! the letter before.

use alloc::string::String;

use crate::gfx::text::{COMPOSE, MARK_CLASS};

const MARKS: core::ops::RangeInclusive<u32> = 0x300..=0x36F;

/// The canonical combining class of `c`; 0 for anything but a combining mark.
fn class(c: char) -> u8 {
    let cp = c as u32;
    if MARKS.contains(&cp) { MARK_CLASS[(cp - 0x300) as usize] } else { 0 }
}

/// Whether `c` is a combining mark, which belongs to the letter before it.
pub fn is_mark(c: char) -> bool {
    MARKS.contains(&(c as u32))
}

fn compose(base: char, mark: char) -> Option<char> {
    let key = (base as u32, mark as u32);
    COMPOSE
        .binary_search_by(|&(b, m, _)| (b, m).cmp(&key))
        .ok()
        .and_then(|i| char::from_u32(COMPOSE[i].2))
}

/// Whether `s` may hold a combining mark (U+0300 to U+036F, UTF-8 lead
/// bytes 0xCC and 0xCD). Most text has none and skips composition.
#[inline]
pub fn has_marks(s: &str) -> bool {
    s.bytes().any(|b| b == 0xCC || b == 0xCD)
}

/// Appends `s` to `out`, composed: each run of combining marks is put in
/// canonical order, then composed into the letter before where the font has
/// the result.
pub fn push_composed(out: &mut String, s: &str) {
    if !has_marks(s) {
        out.push_str(s);
        return;
    }
    let mut chars = s.chars().peekable();
    // A base letter and the marks after it: at most a few, kept on the stack.
    let mut marks: [char; 8] = ['\0'; 8];
    while let Some(c) = chars.next() {
        let mut n = 0;
        while let Some(&m) = chars.peek() {
            if class(m) == 0 || n == marks.len() {
                break;
            }
            marks[n] = m;
            n += 1;
            chars.next();
        }
        if n == 0 {
            out.push(c);
            continue;
        }
        // Stable sort by class: canonical ordering.
        marks[..n].sort_by_key(|&m| class(m));
        let mut base = c;
        let mut last_kept_class = None;
        let mut kept: [char; 8] = ['\0'; 8];
        let mut k = 0;
        for &m in &marks[..n] {
            // A mark is blocked when a kept mark of the same or higher class
            // sits between it and the base.
            let blocked = last_kept_class.is_some_and(|lc| lc >= class(m));
            match (!blocked).then(|| compose(base, m)).flatten() {
                Some(composed) => base = composed,
                None => {
                    kept[k] = m;
                    k += 1;
                    last_kept_class = Some(class(m));
                }
            }
        }
        out.push(base);
        kept[..k].iter().for_each(|&m| out.push(m));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nfc(s: &str) -> String {
        let mut out = String::new();
        push_composed(&mut out, s);
        out
    }

    #[test]
    fn composes_vietnamese_in_any_mark_order() {
        assert_eq!(nfc("e\u{323}\u{302}"), "ệ");
        assert_eq!(nfc("e\u{302}\u{323}"), "ệ");
        assert_eq!(nfc("Tie\u{302}\u{301}ng Vie\u{323}\u{302}t"), "Tiếng Việt");
        assert_eq!(nfc("u\u{31b}\u{323}a"), "ựa");
        assert_eq!(nfc("A\u{306}\u{300}"), "Ằ");
    }

    #[test]
    fn leaves_composed_text_and_unknown_marks_alone() {
        assert_eq!(nfc("Tiếng Việt có dấu"), "Tiếng Việt có dấu");
        assert_eq!(nfc("plain"), "plain");
        // No "q" with a grave in the font: the mark stays after the letter.
        assert_eq!(nfc("q\u{300}x"), "q\u{300}x");
    }
}
