//! The CSS subset the reader follows: `text-align`, `font-style`,
//! `font-weight`, `text-indent`, margins and `display: none`, for rules
//! whose selector is a tag, a class, or both (`p`, `.indent`, `p.center`,
//! comma lists), plus `style` attributes. Selectors with combinators or
//! pseudo-classes are skipped: matching them loosely would restyle the
//! wrong paragraphs, and books style body text with simple class rules.
//! Sizes, colors and line heights are the reader's to set. Fonts too,
//! unless Book fonts is on: then `@font-face` rules name the book's own
//! faces, and `font-family` picks them (`FontFace`, `Decl::family`).

use alloc::{string::String, vec::Vec};

use super::doc::{Face, TextAlign};

/// The most embedded font families and faces a book's `@font-face` rules
/// may declare; later ones are ignored. A book uses a few (body, headings,
/// small caps), each in up to four faces.
pub const MAX_FAMILIES: usize = 15;
pub const MAX_FACES: usize = 32;

/// One `@font-face` rule Kinda can use: a face of an embedded family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFace {
    /// The family, from 1 (`Decl::family`).
    pub family: u8,
    pub face: Face,
    /// The font file's path in the zip.
    pub path: String,
}

/// The declarations the reader understands. Lengths in 1/16 em.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decl {
    pub align: Option<TextAlign>,
    pub italic: Option<bool>,
    pub bold: Option<bool>,
    pub indent: Option<i16>,
    pub margin_left: Option<u16>,
    pub margin_right: Option<u16>,
    pub margin_top: Option<u16>,
    pub margin_bottom: Option<u16>,
    pub hidden: Option<bool>,
    /// The embedded family `font-family` names first, from 1, or 0 when it
    /// names none (the reader's font).
    pub family: Option<u8>,
}

impl Decl {
    /// `other` on top of `self`: its set values win.
    pub fn merge(&mut self, other: &Decl) {
        macro_rules! take {
            ($($f:ident),*) => { $(if other.$f.is_some() { self.$f = other.$f; })* };
        }
        take!(align, italic, bold, indent, margin_left, margin_right, margin_top, margin_bottom, hidden, family);
    }

    /// Parses declarations such as `text-align: center; margin: 0 1em`.
    /// `families`: the embedded families' names, lowercase, for
    /// `font-family`.
    pub fn parse(s: &str, families: &[String]) -> Decl {
        let mut d = Decl::default();
        for item in s.split(';') {
            let Some((prop, value)) = item.split_once(':') else { continue };
            let prop = prop.trim();
            let value = value.trim().trim_end_matches("!important").trim();
            let lower = |v: &str| v.eq_ignore_ascii_case(value);
            match prop {
                "text-align" => {
                    d.align = match () {
                        _ if lower("center") => Some(TextAlign::Center),
                        _ if lower("right") || lower("end") => Some(TextAlign::Right),
                        _ if lower("left") || lower("start") => Some(TextAlign::Left),
                        _ if lower("justify") => Some(TextAlign::Justify),
                        _ => d.align,
                    }
                }
                "font-style" => d.italic = Some(lower("italic") || lower("oblique")),
                "font-weight" => {
                    d.bold = Some(lower("bold") || lower("bolder") || value.parse::<u16>().is_ok_and(|w| w >= 600));
                }
                "text-indent" => d.indent = length(value).map(|l| l.clamp(-160, 160) as i16),
                // Padding adds to the margin: both indent the text.
                "margin-left" | "padding-left" => {
                    d.margin_left = length(value).map(|l| positive(l).saturating_add(d.margin_left.unwrap_or(0)));
                }
                "margin-right" | "padding-right" => {
                    d.margin_right = length(value).map(|l| positive(l).saturating_add(d.margin_right.unwrap_or(0)));
                }
                "margin-top" => d.margin_top = length(value).map(positive),
                "margin-bottom" => d.margin_bottom = length(value).map(positive),
                "margin" => {
                    // 1 to 4 values: top, right, bottom, left.
                    let v: Vec<Option<u16>> = value.split_whitespace().map(|p| length(p).map(positive)).collect();
                    let (t, r, b, l) = match v.as_slice() {
                        [a] => (*a, *a, *a, *a),
                        [a, b] => (*a, *b, *a, *b),
                        [a, b, c] => (*a, *b, *c, *b),
                        [a, b, c, e, ..] => (*a, *b, *c, *e),
                        [] => (None, None, None, None),
                    };
                    (d.margin_top, d.margin_right, d.margin_bottom, d.margin_left) = (t, r, b, l);
                }
                "display" => d.hidden = Some(lower("none")),
                "font-family" if !lower("inherit") => {
                    let named = value.split(',').find_map(|name| families.iter().position(|f| f.eq_ignore_ascii_case(unquote(name))));
                    // Fits: at most `MAX_FAMILIES` families.
                    d.family = Some(named.map_or(0, |i| i as u8 + 1));
                }
                _ => {}
            }
        }
        d
    }
}

/// `value` without surrounding whitespace and quotes.
fn unquote(value: &str) -> &str {
    let v = value.trim();
    let quoted = |q: char| v.strip_prefix(q).and_then(|v| v.strip_suffix(q));
    quoted('"').or_else(|| quoted('\'')).unwrap_or(v).trim()
}

fn positive(l: i32) -> u16 {
    l.clamp(0, 320) as u16
}

/// A length in 1/16 em. Percentages are of the page width, about 19 em at
/// the default size; px and pt assume a 16 px (12 pt) em, as browsers do.
fn length(v: &str) -> Option<i32> {
    let v = v.trim();
    let split = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(v.len());
    let (num, unit) = v.split_at(split);
    let n: f32 = num.parse().ok()?;
    let em = match unit.trim() {
        "em" | "rem" => n,
        "%" => n * 0.19,
        "px" => n / 16.0,
        "pt" => n / 12.0,
        "" if n == 0.0 => 0.0,
        _ => return None,
    };
    Some((em * 16.0) as i32)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selector {
    /// Lowercase tag, or empty for any.
    tag: String,
    classes: Vec<String>,
}

impl Selector {
    fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() || s.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~' | ':' | '[' | '#' | '*')) {
            return None;
        }
        let mut parts = s.split('.');
        let tag = parts.next()?.to_ascii_lowercase();
        let classes: Vec<String> = parts.map(String::from).collect();
        if classes.iter().any(String::is_empty) {
            return None;
        }
        Some(Self { tag, classes })
    }

    fn matches(&self, tag: &str, classes: &str) -> bool {
        (self.tag.is_empty() || self.tag.eq_ignore_ascii_case(tag))
            && self.classes.iter().all(|c| classes.split_whitespace().any(|k| k == c))
    }

    /// CSS specificity of a tag-and-classes selector.
    fn specificity(&self) -> u16 {
        self.classes.len() as u16 * 16 + u16::from(!self.tag.is_empty())
    }
}

/// The rules of a book's stylesheets.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    /// Sorted by specificity, then source order: later rules win.
    rules: Vec<(Selector, Decl)>,
    /// The embedded families with a usable face, lowercase; family `i + 1`.
    families: Vec<String>,
    faces: Vec<FontFace>,
}

impl Sheet {
    /// Adds the `@font-face` rules of a stylesheet. Call it for every
    /// stylesheet before `add`, so `font-family` finds a family whatever
    /// file declares it. `resolve` turns a `url()` into a zip path.
    pub fn add_font_faces(&mut self, css: &str, resolve: impl Fn(&str) -> String) {
        let css = strip_comments(css);
        let mut rest = css.as_str();
        while let Some(at) = rest.find("@font-face") {
            rest = &rest[at..];
            let Some(open) = rest.find('{') else { break };
            let Some(close) = rest[open..].find('}') else { break };
            let body = &rest[open + 1..open + close];
            rest = &rest[open + close + 1..];
            let (mut family, mut src, mut bold, mut italic) = ("", None, false, false);
            for item in body.split(';') {
                let Some((prop, value)) = item.split_once(':') else { continue };
                let value = value.trim();
                match prop.trim() {
                    "font-family" => family = unquote(value),
                    // A later `src` that names nothing usable keeps the earlier one.
                    "src" => src = font_url(value).or(src),
                    "font-weight" => bold = value.eq_ignore_ascii_case("bold") || leading_number(value).is_some_and(|w| w >= 600),
                    "font-style" => italic = value.eq_ignore_ascii_case("italic") || value.eq_ignore_ascii_case("oblique"),
                    _ => {}
                }
            }
            let Some(src) = src else { continue };
            if family.is_empty() || self.faces.len() >= MAX_FACES {
                continue;
            }
            let index = match self.families.iter().position(|f| f.eq_ignore_ascii_case(family)) {
                Some(i) => i,
                None if self.families.len() < MAX_FAMILIES => {
                    self.families.push(family.to_lowercase());
                    self.families.len() - 1
                }
                None => continue,
            };
            // Fits: at most `MAX_FAMILIES` families.
            let face = FontFace { family: index as u8 + 1, face: Face::new(bold, italic), path: resolve(src) };
            // The first rule for a face wins, as the first `src` a browser can load would.
            if !self.faces.iter().any(|f| (f.family, f.face) == (face.family, face.face)) {
                self.faces.push(face);
            }
        }
    }

    /// The `@font-face` faces of families some rule's `font-family` uses:
    /// the only ones worth loading.
    pub fn used_faces(&self) -> impl Iterator<Item = &FontFace> {
        self.faces.iter().filter(|f| self.rules.iter().any(|(_, d)| d.family == Some(f.family)))
    }

    /// Parses a `style` attribute, with this sheet's families.
    pub fn decl(&self, style: &str) -> Decl {
        Decl::parse(style, &self.families)
    }

    /// Adds the rules of a stylesheet.
    pub fn add(&mut self, css: &str) {
        let css = strip_comments(css);
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let mut selectors = &rest[..open];
            // `@charset "…";`, `@import …;`, `@namespace …;` end in ";", not
            // a block: drop them so the rule after keeps its selector.
            while selectors.trim_start().starts_with('@')
                && let Some(semi) = selectors.find(';')
            {
                selectors = &selectors[semi + 1..];
            }
            let Some(close) = rest[open..].find('}') else { break };
            let body = &rest[open + 1..open + close];
            rest = &rest[open + close + 1..];
            if selectors.trim_start().starts_with('@') {
                // @media and friends: skip the block, including nested rules.
                if let Some(end) = rest.find('}') {
                    if !body.contains('{') {
                        continue;
                    }
                    rest = &rest[end + 1..];
                }
                continue;
            }
            let decl = Decl::parse(body, &self.families);
            if decl == Decl::default() {
                continue;
            }
            for sel in selectors.split(',').filter_map(Selector::parse) {
                self.rules.push((sel, decl));
            }
        }
        // Stable: equal specificity keeps source order.
        self.rules.sort_by_key(|(sel, _)| sel.specificity());
    }

    /// The declarations for an element.
    pub fn style(&self, tag: &str, classes: &str) -> Decl {
        let mut d = Decl::default();
        for (sel, decl) in &self.rules {
            if sel.matches(tag, classes) {
                d.merge(decl);
            }
        }
        d
    }
}

/// The font file in an `@font-face` `src`: the first `url()` Kinda can
/// read, TTF or OTF. A `format()` hint decides when there is one, else the
/// file's extension; WOFF, WOFF2, EOT, SVG and inline `data:` are skipped.
fn font_url(src: &str) -> Option<&str> {
    src.split("url(").skip(1).find_map(|entry| {
        let (url, rest) = entry.split_once(')')?;
        let url = unquote(url);
        let lower = url.to_ascii_lowercase();
        // The format hint belongs to this entry: up to the next comma.
        let rest = rest.split(',').next().unwrap_or("");
        let format = rest.split_once("format(").and_then(|(_, f)| f.split(')').next()).map(|f| unquote(f).to_ascii_lowercase());
        let readable = match format.as_deref() {
            Some(f) => matches!(f, "truetype" | "opentype"),
            None => {
                let path = lower.split(['?', '#']).next().unwrap_or("");
                !path.is_empty() && !lower.starts_with("data:") && !path.ends_with(".woff") && !path.ends_with(".woff2") && !path.ends_with(".eot") && !path.ends_with(".svg")
            }
        };
        readable.then_some(url)
    })
}

/// The number a value starts with (`700`, `400 700` for a variable font).
fn leading_number(value: &str) -> Option<u16> {
    value.split_whitespace().next()?.parse().ok()
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_declarations() {
        let d = Decl::parse("text-align: center; font-style: italic; font-weight: 700; text-indent: 1.5em; margin: 0 10% 1em 2em", &[]);
        assert_eq!(d.align, Some(TextAlign::Center));
        assert_eq!((d.italic, d.bold), (Some(true), Some(true)));
        assert_eq!(d.indent, Some(24));
        assert_eq!((d.margin_top, d.margin_right, d.margin_bottom, d.margin_left), (Some(0), Some(30), Some(16), Some(32)));
        assert_eq!(Decl::parse("display:none", &[]).hidden, Some(true));
        assert_eq!(Decl::parse("font-weight: normal", &[]).bold, Some(false));
    }

    #[test]
    fn simple_selectors_match_by_specificity_and_order() {
        let mut sheet = Sheet::default();
        sheet.add(
            "/* body */ p { text-indent: 0; margin: 0 }\n.indent { text-indent: 1.2em }\np.center01 { text-align: center }\n\
             div p { text-align: right }\n@media amzn-kf8 { p { text-indent: 3em } }\np:first-child { font-style: italic }\n",
        );
        let mut ns = Sheet::default();
        ns.add("@charset \"utf-8\";\n@namespace epub \"http://www.idpf.org/2007/ops\";\nbody { text-align: justify }");
        assert_eq!(ns.style("body", "").align, Some(TextAlign::Justify), "@ statements don't eat the next rule");
        assert_eq!(sheet.style("p", "").indent, Some(0));
        assert_eq!(sheet.style("p", "indent").indent, Some(19));
        assert_eq!(sheet.style("P", "x center01").align, Some(TextAlign::Center));
        assert_eq!(sheet.style("p", "").align, None, "descendant selectors are skipped");
        assert_eq!(sheet.style("p", "").italic, None, "pseudo-classes are skipped");
        assert_eq!(sheet.style("div", "indent").indent, Some(19));
    }

    fn faces(css: &str) -> Sheet {
        let mut sheet = Sheet::default();
        sheet.add_font_faces(css, |href| alloc::format!("OEBPS/{href}"));
        sheet.add(css);
        sheet
    }

    #[test]
    fn font_faces_name_families_and_faces() {
        let sheet = faces(
            r#"@font-face { font-family: "Book Serif"; src: url(fonts/a.woff2) format("woff2"), url('fonts/a.ttf') format("truetype") }
            @font-face { font-family: 'book serif'; font-weight: bold; font-style: italic; src: url(fonts/bi.otf) }
            @font-face { font-family: Caps; font-weight: 700; src: local("Caps"), url( fonts/caps.ttf ) }
            @font-face { font-family: Unused; src: url(fonts/u.ttf) }
            @font-face { font-family: WebOnly; src: url(fonts/w.woff) }
            @font-face { src: url(fonts/nameless.ttf) }
            body { font-family: "Book Serif", serif } h1 { font-family: Georgia, Caps } .plain { font-family: serif } .same { font-family: inherit }"#,
        );
        let mut used: Vec<(u8, Face, &str)> = sheet.used_faces().map(|f| (f.family, f.face, f.path.as_str())).collect();
        used.sort_by_key(|&(family, face, _)| (family, face.index()));
        assert_eq!(used, [(1, Face::Regular, "OEBPS/fonts/a.ttf"), (1, Face::BoldItalic, "OEBPS/fonts/bi.otf"), (2, Face::Bold, "OEBPS/fonts/caps.ttf")]);
        assert_eq!(sheet.style("body", "").family, Some(1));
        assert_eq!(sheet.style("h1", "").family, Some(2), "the first family the book embeds");
        assert_eq!(sheet.style("p", "plain").family, Some(0), "the reader's font");
        assert_eq!(sheet.style("p", "same").family, None);
        assert_eq!(sheet.decl("font-family: 'BOOK SERIF'").family, Some(1));
        assert_eq!(Sheet::default().decl("font-family: x").family, Some(0));
    }

    #[test]
    fn src_picks_a_file_kinda_can_read() {
        let pick = |src| font_url(src);
        assert_eq!(pick(r#"url(a.eot?#iefix) format("embedded-opentype"), url(a.woff) format("woff"), url(a.ttf) format("truetype")"#), Some("a.ttf"));
        assert_eq!(pick(r#"url(a.eot?#iefix), url("font") format('woff'), url(b) format("opentype")"#), Some("b"), "a hint wins over the extension");
        assert_eq!(pick("url(data:font/ttf;base64,AAAA), url(c.otf)"), Some("c.otf"));
        assert_eq!(pick("local(X), url(d.svg#x), url(d.TTF)"), Some("d.TTF"));
        assert_eq!(pick("url(e.woff2)"), None);
        let sheet = faces("@font-face { font-family: F; src: url(f.ttf); src: local(F) } p { font-family: F }");
        assert_eq!(sheet.used_faces().count(), 1, "a later src without a file keeps the first");
    }

    #[test]
    fn broken_font_faces_are_skipped_and_capped() {
        // Truncated, unclosed and garbage rules: no panic, nothing usable.
        for css in ["@font-face", "@font-face {", "@font-face { font-family: X; src: url(", "@font-face { src: url() } }}}", "@font-face{;;:;:}", "\u{0}@font-face {\u{FFFF}"] {
            let sheet = faces(css);
            assert!(sheet.faces.is_empty(), "{css:?}");
        }
        let many: String = (0..100).map(|i| alloc::format!("@font-face {{ font-family: F{i}; src: url(f{i}.ttf) }} ")).collect();
        let sheet = faces(&many);
        assert_eq!(sheet.families.len(), MAX_FAMILIES);
        let weights: String = (1..=9)
            .flat_map(|w| ["normal", "italic"].map(|s| alloc::format!("@font-face {{ font-family: F; font-weight: {w}00; font-style: {s}; src: url({w}{s}.ttf) }}")))
            .collect();
        let sheet = faces(&weights);
        assert_eq!(sheet.faces.len(), 4, "one rule per face: {:?}", sheet.faces);
        assert_eq!(sheet.faces[0].path, "OEBPS/1normal.ttf");
    }
}
