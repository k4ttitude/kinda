//! A forgiving XML and XHTML tokenizer for EPUB files: tags, attributes and
//! text, with comments, processing instructions and doctypes skipped. It
//! never fails: books in the wild have stray `&`, HTML entities without a
//! DTD, and unclosed tags, and a strict parser would refuse them.

use alloc::string::String;

/// One piece of markup. Text is raw: decode it with `decode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    /// `<name attrs>` or `<name attrs/>`.
    Start { name: &'a str, attrs: Attrs<'a>, empty: bool },
    End { name: &'a str },
    Text(&'a str),
    /// `<![CDATA[...]]>`: text that needs no decoding.
    CData(&'a str),
}

/// The raw attribute part of a start tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attrs<'a>(&'a str);

impl<'a> Attrs<'a> {
    /// The raw value of attribute `name` (exact, prefix included), not
    /// decoded. Attribute names are matched case-insensitively.
    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v)
    }

    /// Every (name, raw value) pair.
    pub fn iter(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let mut rest = self.0;
        core::iter::from_fn(move || {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() {
                return None;
            }
            let name_end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
            let name = &rest[..name_end];
            rest = rest[name_end..].trim_start();
            let Some(after_eq) = rest.strip_prefix('=') else {
                // An attribute without a value (HTML style).
                return Some((name, ""));
            };
            rest = after_eq.trim_start();
            let value = match rest.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &rest[1..];
                    let end = body.find(q).unwrap_or(body.len());
                    rest = body.get(end + 1..).unwrap_or("");
                    &body[..end]
                }
                _ => {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    let v = &rest[..end];
                    rest = &rest[end..];
                    v
                }
            };
            Some((name, value))
        })
    }
}

/// The part of a tag or attribute name after its namespace prefix
/// (`dc:title` → `title`).
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

/// Iterates the tokens of `s`.
pub struct Tokenizer<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Tokenizer<'a> {
    pub fn new(s: &'a str) -> Self {
        Self { s, pos: 0 }
    }

    /// Skips to the end tag that closes an element named `name` just
    /// started (for `<head>`, `<script>`, `<style>`), counting nesting.
    /// Returns the raw text in between.
    pub fn skip_element(&mut self, name: &str) -> &'a str {
        let start = self.pos;
        let mut depth = 1;
        let mut end = self.s.len();
        while let Some((at, token)) = self.next_with_pos() {
            match token {
                Token::Start { name: n, empty: false, .. } if n.eq_ignore_ascii_case(name) => depth += 1,
                Token::End { name: n } if n.eq_ignore_ascii_case(name) => {
                    depth -= 1;
                    if depth == 0 {
                        end = at;
                        break;
                    }
                }
                Token::Start { .. } | Token::End { .. } | Token::Text(_) | Token::CData(_) => {}
            }
        }
        &self.s[start..end]
    }

    fn next_with_pos(&mut self) -> Option<(usize, Token<'a>)> {
        let at = self.pos;
        self.next().map(|t| (at, t))
    }
}

impl<'a> Iterator for Tokenizer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = &self.s[self.pos..];
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.pos += end;
                return Some(Token::Text(&rest[..end]));
            }
            // Markup starts with a letter, "/", "!" or "?" after the "<";
            // anything else ("a < b", "<3") is text.
            if !rest.as_bytes().get(1).is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?' | b'_')) {
                self.pos += 1;
                // A part of `s`, as all text is: `xpointer::Walk` tells by
                // its place whether it goes on from the text before.
                return Some(Token::Text(&rest[..1]));
            }
            // Comments, CDATA, doctypes and processing instructions.
            for (open, close, keep) in [("<!--", "-->", false), ("<![CDATA[", "]]>", true), ("<!", ">", false), ("<?", "?>", false)] {
                if let Some(body) = rest.strip_prefix(open) {
                    let end = body.find(close).unwrap_or(body.len());
                    self.pos += open.len() + (end + close.len()).min(body.len());
                    if keep {
                        return Some(Token::CData(&body[..end]));
                    }
                    break;
                }
            }
            if self.pos != self.s.len() - rest.len() {
                continue;
            }
            // A tag: find its end outside quoted attribute values.
            let bytes = rest.as_bytes();
            let mut quote = 0u8;
            let mut end = None;
            for (i, &b) in bytes.iter().enumerate().skip(1) {
                match (quote, b) {
                    (0, b'"' | b'\'') => quote = b,
                    (q, b) if q != 0 && b == q => quote = 0,
                    (0, b'>') => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                // A lone "<" at the end: treat the rest as text.
                self.pos = self.s.len();
                return Some(Token::Text(rest));
            };
            self.pos += end + 1;
            let inner = &rest[1..end];
            if let Some(name) = inner.strip_prefix('/') {
                return Some(Token::End { name: name.trim() });
            }
            let empty = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
            return Some(Token::Start { name: &inner[..name_end], attrs: Attrs(&inner[name_end..]), empty });
        }
    }
}

/// Appends `raw` to `out` with entities decoded: the XML five, numeric
/// references, and the HTML entities books use. Unknown entities stay as
/// they are.
pub fn decode(raw: &str, out: &mut String) {
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace() || c == '<').map(|i| i + 1);
        let decoded = match end {
            Some(e) if rest.as_bytes()[e] == b';' => entity(&rest[1..e]).map(|c| (c, e + 1)),
            _ => None,
        };
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

/// `raw` decoded, as a new string.
pub fn decoded(raw: &str) -> String {
    let mut s = String::with_capacity(raw.len());
    decode(raw, &mut s);
    s
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        // NUL is never text.
        return char::from_u32(code).filter(|&c| c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "shy" => '\u{AD}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "zwsp" => '\u{200B}',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "dagger" => '†',
        "Dagger" => '‡',
        "prime" => '′',
        "Prime" => '″',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "sect" => '§',
        "para" => '¶',
        "times" => '×',
        "divide" => '÷',
        "minus" => '−',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "iexcl" => '¡',
        "iquest" => '¿',
        "eacute" => 'é',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "aacute" => 'á',
        "agrave" => 'à',
        "acirc" => 'â',
        "auml" => 'ä',
        "aring" => 'å',
        "atilde" => 'ã',
        "iacute" => 'í',
        "igrave" => 'ì',
        "icirc" => 'î',
        "iuml" => 'ï',
        "oacute" => 'ó',
        "ograve" => 'ò',
        "ocirc" => 'ô',
        "ouml" => 'ö',
        "otilde" => 'õ',
        "oslash" => 'ø',
        "uacute" => 'ú',
        "ugrave" => 'ù',
        "ucirc" => 'û',
        "uuml" => 'ü',
        "ccedil" => 'ç',
        "ntilde" => 'ñ',
        "szlig" => 'ß',
        "aelig" => 'æ',
        "oelig" => 'œ',
        "Eacute" => 'É',
        "Agrave" => 'À',
        "Ccedil" => 'Ç',
        "AElig" => 'Æ',
        "OElig" => 'Œ',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn tokenizes_tags_text_and_skips_the_rest() {
        let s = r#"<?xml version="1.0"?><!DOCTYPE html><!-- c --><p class="a b" id='x'>Hi <br/>there</p><![CDATA[<raw>]]>"#;
        let tokens: Vec<Token> = Tokenizer::new(s).collect();
        assert_eq!(tokens.len(), 6, "{tokens:?}");
        let Token::Start { name, attrs, empty } = tokens[0] else { panic!() };
        assert_eq!((name, empty), ("p", false));
        assert_eq!(attrs.get("class"), Some("a b"));
        assert_eq!(attrs.get("ID"), Some("x"));
        assert_eq!(tokens[1], Token::Text("Hi "));
        assert!(matches!(tokens[2], Token::Start { name: "br", empty: true, .. }));
        assert_eq!(tokens[4], Token::End { name: "p" });
        assert_eq!(tokens[5], Token::CData("<raw>"));
    }

    #[test]
    fn quoted_gt_and_broken_markup_survive() {
        let tokens: Vec<Token> = Tokenizer::new(r#"<a title="1 > 0">x</a> 3 < 4 <"#).collect();
        let Token::Start { attrs, .. } = tokens[0] else { panic!() };
        assert_eq!(attrs.get("title"), Some("1 > 0"));
        let text = |s: &str| -> String {
            Tokenizer::new(s).filter_map(|t| if let Token::Text(s) = t { Some(s) } else { None }).collect()
        };
        assert_eq!(text(r#"<a title="1 > 0">x</a> 3 < 4 <"#), "x 3 < 4 <");
        // A stray "<" doesn't eat the end tag or the text after it.
        let tokens: Vec<Token> = Tokenizer::new("<p>a < b</p><p>it's <3 'ok'</p>").collect();
        assert_eq!(tokens.iter().filter(|t| matches!(t, Token::End { name: "p" })).count(), 2, "{tokens:?}");
        assert_eq!(text("<p>it's <3 'ok'</p>"), "it's <3 'ok'");
    }

    #[test]
    fn skip_element_counts_nesting() {
        let mut t = Tokenizer::new("<div>a<div>b</div>c</div>after");
        assert!(matches!(t.next(), Some(Token::Start { name: "div", .. })));
        assert_eq!(t.skip_element("div"), "a<div>b</div>c");
        assert_eq!(t.next(), Some(Token::Text("after")));
    }

    #[test]
    fn decodes_entities_and_keeps_unknown_ones() {
        assert_eq!(decoded("a &amp; b&nbsp;&#8212;&#x1EC7; &bogus; AT&T &"), "a & b\u{A0}—ệ &bogus; AT&T &");
        assert_eq!(decoded("x&#0;y"), "x&#0;y");
        assert_eq!(local("dc:title"), "title");
        assert_eq!(local("p"), "p");
    }
}
