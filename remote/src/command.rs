//! What a line asks for.

use alloc::string::String;
use core::fmt;

use embedded_graphics::prelude::Point;
use kinda_panel::drive::Close;
use kinda_ui::{Event, Key, SCREEN_SIZE, input::Swipe};

/// The longest USB drive session a line can ask for, in seconds.
const MAX_DRIVE_S: u16 = 3600;
/// The longest simulated pull, and the longest wait before it, in ms.
const MAX_CARD_MS: u32 = 600_000;

/// The longest gap between updates, in µs.
const MAX_GAP_US: u32 = 5_000_000;
/// The longest the panel's power chip can be made to stay silent, in ms.
const MAX_SILENT_MS: u32 = 600_000;

/// The commands, one per line, as `help` shows them.
pub const HELP: &[&str] = &[
    "tap X Y | hold X Y | release",
    "swipe left|right|up|down | pulldown | pullup",
    "key NAME | keyhold NAME (prev next volup voldown home boot power)",
    "open CHAPTER OFFSET PATH: open a book at a place (chapters from 0, bytes into its text)",
    "status: the screen, the open book's place and the settings that change draw times",
    "sandbox on|off: restart with test copies of the place, stats and settings, or without",
    "drive SECONDS: open the USB drive, write-protected, for this long at most",
    "card reset | card out MS [in MS]: the card forgets its state, or is gone for MS (starting in MS)",
    "lookup page|region|full [clean]: how closing the dictionary is driven, and whether the next page turn is a full refresh",
    "panel gap US | panel silent MS: hold each update until US (microseconds) after the last one ended (0: don't), or the panel's power chip answers nothing for MS",
    "help",
];

/// A command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// What a touch or a key would have caused.
    Input(Event),
    Open { chapter: u32, offset: u32, path: String },
    Status,
    Sandbox(bool),
    Drive { seconds: u16 },
    /// The card forgets its state, as without power for a moment.
    CardReset,
    CardOut { for_ms: u32, in_ms: u32 },
    /// How closing the dictionary is driven, and whether the first page
    /// turn after a lookup is a full refresh.
    Lookup { close: Close, clean: bool },
    /// Each panel update waits until this long after the last one ended.
    PanelGap { us: u32 },
    /// The panel's power chip answers nothing for this long.
    PanelSilent { ms: u32 },
    Help,
}

/// The number a line may start with, as in `#12 status`. Its answer repeats
/// it, so a late answer isn't taken for the next line's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tag(Option<u32>);

impl fmt::Display for Tag {
    /// With a space after it, or nothing: it goes before the answer.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.map_or(Ok(()), |n| write!(f, "#{n} "))
    }
}

/// Takes the number off `line`. One that can't be read stays, and is an
/// unknown command then.
pub fn tag(line: &str) -> (Tag, &str) {
    let (first, rest) = split(line);
    match first.strip_prefix('#').and_then(|n| n.parse().ok()) {
        Some(n) => (Tag(Some(n)), rest),
        None => (Tag(None), line),
    }
}

/// Why a line is no command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadCommand {
    Unknown,
    /// A word is missing, or there's one too many.
    Words,
    /// Not a number, or out of its range.
    Number,
    /// A name that isn't on the list.
    Name,
    /// A path that doesn't start with `/`.
    Path,
}

impl BadCommand {
    pub const fn text(self) -> &'static str {
        match self {
            BadCommand::Unknown => "unknown command, try help",
            BadCommand::Words => "a word is missing or too many",
            BadCommand::Number => "not a number, or out of range",
            BadCommand::Name => "unknown name, try help",
            BadCommand::Path => "a path starts with /",
        }
    }
}

/// Reads `line`.
pub fn parse(line: &str) -> Result<Command, BadCommand> {
    let (name, rest) = split(line);
    // Its path may hold spaces, so its words aren't counted.
    if name == "open" {
        let (chapter, rest) = split(rest);
        let (offset, path) = split(rest);
        if path.is_empty() {
            return Err(BadCommand::Words);
        }
        if !path.starts_with('/') {
            return Err(BadCommand::Path);
        }
        return Ok(Command::Open { chapter: number(chapter, u32::MAX)?, offset: number(offset, u32::MAX)?, path: String::from(path) });
    }
    let mut words = rest.split_ascii_whitespace();
    let mut word = || words.next().ok_or(BadCommand::Words);
    let command = match name {
        "tap" => Command::Input(Event::Tap(point(word()?, word()?)?)),
        "hold" => Command::Input(Event::LongPress(point(word()?, word()?)?)),
        "release" => Command::Input(Event::LongPressEnd),
        "swipe" => Command::Input(Event::Swipe(match word()? {
            "left" => Swipe::Left,
            "right" => Swipe::Right,
            "up" => Swipe::Up,
            "down" => Swipe::Down,
            _ => return Err(BadCommand::Name),
        })),
        "pulldown" => Command::Input(Event::PullDown),
        "pullup" => Command::Input(Event::PullUp),
        "key" => Command::Input(Event::Key(key(word()?)?)),
        "keyhold" => Command::Input(Event::KeyHold(key(word()?)?)),
        "status" => Command::Status,
        "sandbox" => Command::Sandbox(match word()? {
            "on" => true,
            "off" => false,
            _ => return Err(BadCommand::Name),
        }),
        // Fits: the range ends at `MAX_DRIVE_S`.
        "drive" => Command::Drive { seconds: number(word()?, u32::from(MAX_DRIVE_S))? as u16 },
        "card" => match word()? {
            "reset" => Command::CardReset,
            "out" => {
                let for_ms = number(word()?, MAX_CARD_MS)?;
                let in_ms = match words.next() {
                    None => 0,
                    Some("in") => number(words.next().ok_or(BadCommand::Words)?, MAX_CARD_MS)?,
                    Some(_) => return Err(BadCommand::Words),
                };
                Command::CardOut { for_ms, in_ms }
            }
            _ => return Err(BadCommand::Name),
        },
        "lookup" => {
            let close = match word()? {
                "page" => Close::Page,
                "region" => Close::Region,
                "full" => Close::Full,
                _ => return Err(BadCommand::Name),
            };
            let clean = match words.next() {
                None => false,
                Some("clean") => true,
                Some(_) => return Err(BadCommand::Name),
            };
            Command::Lookup { close, clean }
        }
        "panel" => match word()? {
            "gap" => Command::PanelGap { us: number(word()?, MAX_GAP_US)? },
            "silent" => Command::PanelSilent { ms: number(word()?, MAX_SILENT_MS)? },
            _ => return Err(BadCommand::Name),
        },
        "help" => Command::Help,
        _ => return Err(BadCommand::Unknown),
    };
    if words.next().is_some() { Err(BadCommand::Words) } else { Ok(command) }
}

/// The first word, and what follows it.
fn split(line: &str) -> (&str, &str) {
    let line = line.trim_ascii();
    line.split_once(|c: char| c.is_ascii_whitespace()).map_or((line, ""), |(word, rest)| (word, rest.trim_ascii_start()))
}

/// A number from 0 to `max`.
fn number(word: &str, max: u32) -> Result<u32, BadCommand> {
    word.parse().ok().filter(|&n| n <= max).ok_or(BadCommand::Number)
}

/// A point on the screen.
fn point(x: &str, y: &str) -> Result<Point, BadCommand> {
    let (x, y) = (number(x, SCREEN_SIZE.width - 1)?, number(y, SCREEN_SIZE.height - 1)?);
    // Fits: below the screen's size.
    Ok(Point::new(x as i32, y as i32))
}

fn key(name: &str) -> Result<Key, BadCommand> {
    Ok(match name {
        "prev" => Key::Prev,
        "next" => Key::Next,
        "volup" => Key::VolumeUp,
        "voldown" => Key::VolumeDown,
        "home" => Key::Home,
        "boot" => Key::Boot,
        "power" => Key::Power,
        _ => return Err(BadCommand::Name),
    })
}

#[cfg(test)]
mod tests {
    use alloc::{format, vec::Vec};

    use super::*;

    #[test]
    fn every_input_has_a_line() {
        for (line, event) in [
            ("tap 0 0", Event::Tap(Point::new(0, 0))),
            ("tap 683 1215", Event::Tap(Point::new(683, 1215))),
            ("  hold   342\t600 ", Event::LongPress(Point::new(342, 600))),
            ("release", Event::LongPressEnd),
            ("swipe left", Event::Swipe(Swipe::Left)),
            ("swipe right", Event::Swipe(Swipe::Right)),
            ("swipe up", Event::Swipe(Swipe::Up)),
            ("swipe down", Event::Swipe(Swipe::Down)),
            ("pulldown", Event::PullDown),
            ("pullup", Event::PullUp),
        ] {
            assert_eq!(parse(line), Ok(Command::Input(event)), "{line}");
        }
        let names = ["prev", "next", "volup", "voldown", "home", "boot", "power"];
        let keys: Vec<Key> = names
            .iter()
            .map(|name| {
                let Ok(Command::Input(Event::Key(k))) = parse(&format!("key {name}")) else { panic!("{name}") };
                assert_eq!(parse(&format!("keyhold {name}")), Ok(Command::Input(Event::KeyHold(k))));
                k
            })
            .collect();
        assert!(Key::ALL.iter().all(|k| keys.contains(k)), "every key has a name");
    }

    #[test]
    fn the_other_commands() {
        let path = "/books/Dune (Frank Herbert), Tập 1.epub";
        assert_eq!(parse(&format!("open 3 1200 {path}")), Ok(Command::Open { chapter: 3, offset: 1200, path: path.into() }));
        assert_eq!(parse("status"), Ok(Command::Status));
        assert_eq!((parse("sandbox on"), parse("sandbox off")), (Ok(Command::Sandbox(true)), Ok(Command::Sandbox(false))));
        assert_eq!(parse("drive 40"), Ok(Command::Drive { seconds: 40 }));
        assert_eq!(parse("card reset"), Ok(Command::CardReset));
        assert_eq!(parse("card out 9000"), Ok(Command::CardOut { for_ms: 9000, in_ms: 0 }));
        assert_eq!(parse("card out 9000 in 500"), Ok(Command::CardOut { for_ms: 9000, in_ms: 500 }));
        assert_eq!(parse("lookup page"), Ok(Command::Lookup { close: Close::Page, clean: false }));
        assert_eq!(parse("lookup region clean"), Ok(Command::Lookup { close: Close::Region, clean: true }));
        assert_eq!(parse("lookup full"), Ok(Command::Lookup { close: Close::Full, clean: false }));
        assert_eq!(parse("panel gap 218500"), Ok(Command::PanelGap { us: 218_500 }));
        assert_eq!(parse("panel silent 9000"), Ok(Command::PanelSilent { ms: 9000 }));
        assert_eq!(parse("help"), Ok(Command::Help));
        // The first word of each help line is a command.
        for line in HELP {
            let name = split(line).0.trim_end_matches(':');
            assert_ne!(parse(name), Err(BadCommand::Unknown), "{name}");
        }
    }

    #[test]
    fn an_answer_repeats_the_lines_number() {
        let answer = |line| {
            let (tag, rest) = tag(line);
            format!("{tag}{rest}")
        };
        assert_eq!(answer("#12  tap 1 2"), "#12 tap 1 2");
        assert_eq!(tag("#12 tap 1 2"), (Tag(Some(12)), "tap 1 2"));
        assert_eq!(tag("#7"), (Tag(Some(7)), ""));
        for line in ["status", "", "#", "#x status", "#-1 status", "#4294967296 status", "# 1 status"] {
            assert_eq!(tag(line), (Tag(None), line));
            assert_eq!(answer(line), line);
        }
        assert_eq!(parse("#x status"), Err(BadCommand::Unknown));
    }

    #[test]
    fn a_bad_line_says_why() {
        use BadCommand::{Name, Number, Path, Unknown, Words};
        for (line, why) in [
            ("", Unknown), ("tapp 1 2", Unknown), ("TAP 1 2", Unknown), ("\u{0}\u{1}", Unknown),
            ("tap", Words), ("tap 1", Words), ("tap 1 2 3", Words), ("status now", Words), ("key", Words), ("open", Words), ("open 1 2", Words),
            ("card", Words), ("card out", Words), ("card out 5 in", Words), ("card out 5 6", Words), ("card out 5 in 6 7", Words),
            ("tap 684 0", Number), ("tap 0 1216", Number), ("tap -1 0", Number), ("tap 1.5 2", Number), ("tap 99999999999 0", Number),
            ("drive 3601", Number), ("drive x", Number), ("card out 600001", Number), ("open x 0 /a", Number),
            ("panel", Words), ("panel gap", Words), ("panel gap 5000001", Number), ("panel silent 600001", Number), ("panel off", Name),
            ("lookup", Words), ("lookup page clean now", Words), ("lookup du", Name), ("lookup page dirty", Name), ("key enter", Name), ("swipe north", Name), ("sandbox maybe", Name), ("card in", Name),
            ("open 0 0 books/a.epub", Path),
        ] {
            assert_eq!(parse(line), Err(why), "{line:?}");
        }
    }

    #[test]
    fn garbage_never_panics() {
        let mut seed = 0x9E37_79B9u32;
        let words = ["tap", "hold", "open", "card", "out", "in", "drive", "key", "é", "\u{7f}", "/", "-", "4294967296", "0", "\t"];
        for _ in 0..20_000 {
            let mut line = String::new();
            for _ in 0..seed % 6 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                line.push_str(words[(seed >> 8) as usize % words.len()]);
                line.push(' ');
            }
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if let Ok(Command::Open { path, .. }) = parse(&line) {
                assert!(path.starts_with('/'));
            }
        }
    }
}
