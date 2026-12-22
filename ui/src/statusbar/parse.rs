//! The config's text format: `FromStr` parses it, `Display` prints it back.
//! The format itself is described at the top of `tests.rs`.

use core::{fmt, str::FromStr};

use alloc::{format, vec::Vec};

use super::{BarConfig, Config, Item, ParseError, TextSize};

/// How much of a bad line, word or item an error quotes. The longest valid
/// item, `progress_bar(normal/track/100%)`, is 31 characters.
const EXCERPT_CHARS: usize = 32;

impl FromStr for Config {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut top = None;
        let mut bottom = None;
        for (i, raw) in s.lines().enumerate() {
            let line_no = i.saturating_add(1);
            let at = |why: fmt::Arguments<'_>| ParseError { message: format!("line {line_no}: {why}") };
            let line = raw.split_once('#').map_or(raw, |(line, _comment)| line).trim();
            if line.is_empty() {
                continue;
            }
            let Some((name, words)) = line.split_once(':') else {
                let line = Excerpt(line);
                return Err(at(format_args!("{line} has no colon: a line is `top:` or `bottom:`")));
            };
            let name = name.trim();
            let bar = match name {
                "top" => &mut top,
                "bottom" => &mut bottom,
                other => {
                    let other = Excerpt(other);
                    return Err(at(format_args!("unknown setting {other}: a line is `top:` or `bottom:`")));
                }
            };
            if bar.is_some() {
                return Err(at(format_args!("{name:?} appears twice")));
            }
            *bar = Some(BarConfig::parse_words(words).map_err(|e| at(format_args!("{e}")))?);
        }
        Ok(Config { top: top.unwrap_or_default(), bottom: bottom.unwrap_or_default() })
    }
}

impl BarConfig {
    /// The `key=value` words after `top:` or `bottom:`. Errors name the word
    /// but not the line; the caller adds it.
    fn parse_words(words: &str) -> Result<Self, ParseError> {
        let mut set = Words::default();
        for word in words.split_whitespace() {
            let bad = |why: fmt::Arguments<'_>| ParseError { message: format!("{}: {why}", Excerpt(word)) };
            let Some((key, value)) = word.split_once('=') else {
                return Err(bad(format_args!("not a setting, write key=value")));
            };
            let first = match key {
                "shown" => {
                    let shown = on_off(value).ok_or_else(|| bad(format_args!("shown is on or off")))?;
                    set.shown.replace(shown).is_none()
                }
                "size" => {
                    let size = value.parse().map_err(|_| bad(format_args!("size is small, medium or large")))?;
                    set.size.replace(size).is_none()
                }
                "separators" => {
                    let separators = on_off(value).ok_or_else(|| bad(format_args!("separators is on or off")))?;
                    set.separators.replace(separators).is_none()
                }
                "left" => set.left.replace(items(key, value)?).is_none(),
                "center" => {
                    let center = items(key, value)?;
                    if center.iter().any(|item| matches!(item, Item::ProgressBar(_))) {
                        return Err(bad(format_args!("progress_bar goes in the left or right slot only")));
                    }
                    set.center.replace(center).is_none()
                }
                "right" => set.right.replace(items(key, value)?).is_none(),
                other => return Err(bad(format_args!("unknown bar setting {}", Excerpt(other)))),
            };
            if !first {
                return Err(bad(format_args!("{key:?} is set twice")));
            }
        }
        let default = BarConfig::default();
        Ok(BarConfig {
            shown: set.shown.unwrap_or(default.shown),
            text_size: set.size.unwrap_or(default.text_size),
            separators: set.separators.unwrap_or(default.separators),
            left: set.left.unwrap_or_default(),
            center: set.center.unwrap_or_default(),
            right: set.right.unwrap_or_default(),
        })
    }
}

/// What one bar line sets; `None` for what it leaves out. `Option::replace`
/// returns the old value, so a `Some` back means the key came twice.
#[derive(Default)]
struct Words {
    shown: Option<bool>,
    size: Option<TextSize>,
    separators: Option<bool>,
    left: Option<Vec<Item>>,
    center: Option<Vec<Item>>,
    right: Option<Vec<Item>>,
}

fn on_off(value: &str) -> Option<bool> {
    match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// A slot's comma-separated items. The list grows only by items that
/// parsed, so its size follows the config, never a length read from it.
/// Errors name the slot and the bad item.
fn items(slot: &str, value: &str) -> Result<Vec<Item>, ParseError> {
    value
        .split(',')
        .map(|name| {
            if name.is_empty() {
                return Err(ParseError { message: format!("{slot}={}: an empty item, items are joined by single commas", Excerpt(value)) });
            }
            // An item longer than any valid one is unknown; checked first
            // so the error doesn't copy all of it.
            if name.chars().nth(EXCERPT_CHARS).is_some() {
                return Err(ParseError { message: format!("{slot}: unknown item {}", Excerpt(name)) });
            }
            name.parse().map_err(|e| ParseError { message: format!("{slot}: {e}") })
        })
        .collect()
}

/// Quotes at most `EXCERPT_CHARS` characters of a bad part of the config,
/// with `...` when it's cut, so an error stays short however long the input.
struct Excerpt<'a>(&'a str);

impl fmt::Display for Excerpt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.char_indices().nth(EXCERPT_CHARS) {
            Some((cut, _)) => write!(f, "{:?}...", self.0.get(..cut).unwrap_or_default()),
            None => write!(f, "{:?}", self.0),
        }
    }
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, bar) in [("top", &self.top), ("bottom", &self.bottom)] {
            // The default bar holds empty `Vec`s, which don't allocate.
            if *bar != BarConfig::default() {
                writeln!(f, "{name}:{bar}")?;
            }
        }
        Ok(())
    }
}

/// A bar line's words, each after a space, defaults left out.
impl fmt::Display for BarConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let default = BarConfig::default();
        if self.shown != default.shown {
            f.write_str(" shown=off")?;
        }
        if self.text_size != default.text_size {
            write!(f, " size={}", self.text_size)?;
        }
        if self.separators != default.separators {
            f.write_str(" separators=on")?;
        }
        for (key, items) in [("left", &self.left), ("center", &self.center), ("right", &self.right)] {
            let mut items = items.iter();
            let Some(first) = items.next() else { continue };
            write!(f, " {key}={first}")?;
            for item in items {
                write!(f, ",{item}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for TextSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TextSize::Small => "small",
            TextSize::Medium => "medium",
            TextSize::Large => "large",
        })
    }
}

impl FromStr for TextSize {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "small" => Ok(TextSize::Small),
            "medium" => Ok(TextSize::Medium),
            "large" => Ok(TextSize::Large),
            other => Err(ParseError { message: format!("invalid size {other:?}") }),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use alloc::string::{String, ToString};

    use super::*;

    #[test]
    fn garbage_truncated_and_oversized_input_is_an_error_not_a_panic() {
        for bad in [
            "top",
            "top: left",
            "top: left=clock,",
            "top: left=,clock",
            "top: =clock",
            "top: left==clock",
            "top: size=small=large",
            ":",
            "top: left=progress_bar(",
            "\u{0}\u{ffff}",
            "top: left=clöck",
            "top: left=clock\r\nbottom",
        ] {
            assert!(bad.parse::<Config>().is_err(), "{bad:?} should not parse");
        }
        // A long slot with one bad item at the end: an error that names it,
        // and stays short.
        let mut long = String::from("top: left=");
        for _ in 0..10_000 {
            long.push_str("clock,");
        }
        long.push_str("clok");
        let msg = long.parse::<Config>().expect_err("a bad item").to_string();
        assert!(msg.contains("line 1") && msg.contains("clok") && msg.len() < 200, "{msg}");
        // One huge word or item is quoted cut, not whole.
        let huge = "x".repeat(100_000);
        for config in [format!("top: left={huge}"), format!("top: {huge}"), format!("{huge}: on"), huge] {
            let msg = config.parse::<Config>().expect_err("bad").to_string();
            assert!(msg.contains("line 1") && msg.len() < 200, "{}", msg.len());
        }
    }

    #[test]
    fn crlf_line_ends_and_comments_after_words_parse() {
        let crlf: Config = "top: left=clock\r\nbottom: right=page # pages\r\n".parse().expect("parses");
        let lf: Config = "top: left=clock\nbottom: right=page\n".parse().expect("parses");
        assert_eq!(crlf, lf);
    }
}
