//! The CSS subset the reader follows: `text-align`, `font-style`,
//! `font-weight`, `text-indent`, margins and `display: none`, for rules
//! whose selector is a tag, a class, or both (`p`, `.indent`, `p.center`,
//! comma lists), plus `style` attributes. Selectors with combinators or
//! pseudo-classes are skipped: matching them loosely would restyle the
//! wrong paragraphs, and books style body text with simple class rules.
//! Fonts, sizes, colors and line heights are the reader's to set.

use alloc::{string::String, vec::Vec};

use super::doc::TextAlign;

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
}

impl Decl {
    /// `other` on top of `self`: its set values win.
    pub fn merge(&mut self, other: &Decl) {
        macro_rules! take {
            ($($f:ident),*) => { $(if other.$f.is_some() { self.$f = other.$f; })* };
        }
        take!(align, italic, bold, indent, margin_left, margin_right, margin_top, margin_bottom, hidden);
    }

    /// Parses declarations such as `text-align: center; margin: 0 1em`.
    pub fn parse(s: &str) -> Decl {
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
                _ => {}
            }
        }
        d
    }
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
}

impl Sheet {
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
            let decl = Decl::parse(body);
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
        let d = Decl::parse("text-align: center; font-style: italic; font-weight: 700; text-indent: 1.5em; margin: 0 10% 1em 2em");
        assert_eq!(d.align, Some(TextAlign::Center));
        assert_eq!((d.italic, d.bold), (Some(true), Some(true)));
        assert_eq!(d.indent, Some(24));
        assert_eq!((d.margin_top, d.margin_right, d.margin_bottom, d.margin_left), (Some(0), Some(30), Some(16), Some(32)));
        assert_eq!(Decl::parse("display:none").hidden, Some(true));
        assert_eq!(Decl::parse("font-weight: normal").bold, Some(false));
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
}
