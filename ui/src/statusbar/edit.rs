//! Changing a parsed config from the settings screens, and keeping it on
//! the card. The settings screen reads a config through the accessors here
//! and changes it only through `Config::apply`, which refuses what the
//! config format can't hold, so a saved config always parses again.

use alloc::{string::String, vec, vec::Vec};
use core::fmt::Write as _;

use super::{BarConfig, Config, DEFAULT, Item, MaxWidth, ProgressBarStyle, TextSize, Thickness};
use crate::storage::{Storage, StorageError};

#[cfg(test)]
mod tests;

/// Where the config is kept, in the format `Config` parses and prints.
const PATH: &str = "/.kinda/statusbar.conf";
/// The first line of the file. It also keeps the file of a config with
/// nothing in it from being empty, which is how a damaged one looks.
const FILE_HEADER: &str = "# Kinda status bar";
/// Where a file that didn't load whole goes before it's replaced: a typo in
/// a hand-written line, or an item from newer firmware, must not cost the
/// user the line.
const BAD_PATH: &str = "/.kinda/statusbar.conf.bad";
/// The most of such a file that is kept. No one wrote more by hand.
const MAX_BAD_BYTES: usize = 64 * 1024;
/// Six full slots of the longest item print to under 1300 bytes. Anything
/// far bigger isn't ours, and isn't read.
const MAX_FILE_BYTES: u64 = 4096;

/// The most items the settings put in one slot, so a slot's list and its
/// Add row fit one screen. The panel has room for about four.
pub const MAX_SLOT_ITEMS: usize = 7;
const _: () = assert!(MAX_SLOT_ITEMS == 7, "`strings::SLOT_FULL_NOTE` says 7");

/// Every item, in the order the settings offer them.
const ITEMS: [Item; 14] = [
    Item::Clock,
    Item::Date,
    Item::Battery,
    Item::BatteryIcon,
    Item::BatteryPercent,
    Item::BookTitle,
    Item::ChapterTitle,
    Item::PageInChapter,
    Item::Page,
    Item::BookPercent,
    Item::ChapterPercent,
    Item::ChapterTimeLeft,
    Item::BookTimeLeft,
    Item::ProgressBar(ProgressBarStyle { thickness: Thickness::Normal, track: false, max_width: MaxWidth::Full }),
];

/// One of the two bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

impl Edge {
    pub const ALL: [Edge; 2] = [Edge::Top, Edge::Bottom];
}

/// A slot's place in its bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Center,
    Right,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Left, Place::Center, Place::Right];
}

/// One of the six slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotId {
    pub edge: Edge,
    pub place: Place,
}

/// Which way an item moves in its slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    Left,
    Right,
}

/// One change to a config. An item is named by its place in the slot,
/// counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Shown(Edge, bool),
    TextSize(Edge, TextSize),
    Separators(Edge, bool),
    /// Puts an item at the slot's end.
    Add(SlotId, Item),
    Remove(SlotId, u8),
    /// Swaps an item with its neighbour.
    Move(SlotId, u8, Toward),
    /// Restyles a progress bar.
    Style(SlotId, u8, ProgressBarStyle),
}

/// What can change in a bar by itself. The values are bits of `Changes`.
#[derive(Clone, Copy)]
enum Part {
    Shown = 1,
    TextSize = 1 << 1,
    Separators = 1 << 2,
    Left = 1 << 3,
    Center = 1 << 4,
    Right = 1 << 5,
}

impl From<Place> for Part {
    fn from(place: Place) -> Self {
        match place {
            Place::Left => Part::Left,
            Place::Center => Part::Center,
            Place::Right => Part::Right,
        }
    }
}

/// Which parts of a config changed since it was saved: bits of `Part` for
/// each bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    top: u8,
    bottom: u8,
}

impl Changes {
    #[must_use]
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// Notes what `edit` changes.
    pub fn note(&mut self, edit: Edit) {
        let (edge, part) = match edit {
            Edit::Shown(edge, _) => (edge, Part::Shown),
            Edit::TextSize(edge, _) => (edge, Part::TextSize),
            Edit::Separators(edge, _) => (edge, Part::Separators),
            Edit::Add(slot, _) | Edit::Remove(slot, _) | Edit::Move(slot, ..) | Edit::Style(slot, ..) => (slot.edge, slot.place.into()),
        };
        // The discriminants are single bits below 1 << 6: they fit a u8.
        match edge {
            Edge::Top => self.top |= part as u8,
            Edge::Bottom => self.bottom |= part as u8,
        }
    }

    fn has(self, edge: Edge, part: Part) -> bool {
        let bits = match edge {
            Edge::Top => self.top,
            Edge::Bottom => self.bottom,
        };
        bits & part as u8 != 0
    }
}

impl ProgressBarStyle {
    #[must_use]
    pub const fn thickness(self) -> Thickness {
        self.thickness
    }

    /// Whether the unread part draws too, in gray.
    #[must_use]
    pub const fn track(self) -> bool {
        self.track
    }

    /// The widest the bar gets.
    #[must_use]
    pub const fn max_width(self) -> MaxWidth {
        self.max_width
    }

    #[must_use]
    pub const fn with_max_width(self, max_width: MaxWidth) -> Self {
        Self { max_width, ..self }
    }

    #[must_use]
    pub const fn with_thickness(self, thickness: Thickness) -> Self {
        Self { thickness, ..self }
    }

    #[must_use]
    pub const fn with_track(self, track: bool) -> Self {
        Self { track, ..self }
    }
}

impl Item {
    /// Whether the config format takes this item at `place`: a progress bar
    /// has no width of its own, so the center slot can't hold one.
    const fn fits(self, place: Place) -> bool {
        !matches!((self, place), (Item::ProgressBar(_), Place::Center))
    }

    /// The same item, whatever a progress bar's style.
    fn same_kind(self, other: Item) -> bool {
        core::mem::discriminant(&self) == core::mem::discriminant(&other)
    }
}

impl BarConfig {
    /// Whether the bar draws. A hidden bar keeps its items.
    #[must_use]
    pub const fn shown(&self) -> bool {
        self.shown
    }

    #[must_use]
    pub const fn text_size(&self) -> TextSize {
        self.text_size
    }

    /// Whether lines separate the bar's slots.
    #[must_use]
    pub const fn separators(&self) -> bool {
        self.separators
    }

    /// The items of one slot, left to right.
    #[must_use]
    pub fn items(&self, place: Place) -> &[Item] {
        match place {
            Place::Left => &self.left,
            Place::Center => &self.center,
            Place::Right => &self.right,
        }
    }

    fn items_mut(&mut self, place: Place) -> &mut Vec<Item> {
        match place {
            Place::Left => &mut self.left,
            Place::Center => &mut self.center,
            Place::Right => &mut self.right,
        }
    }
}

/// What `Config::load` found.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub config: Config,
    /// `config` holds every setting in the file (comments aren't kept). If
    /// not, `Config::keep_bad` has to run before a save.
    pub whole: bool,
}

impl Default for Config {
    /// The config Kinda starts with, `io::DEFAULT`.
    fn default() -> Self {
        // `DEFAULT` parses (the engine's tests check it); two empty bars
        // stand in so there's nothing to panic on.
        DEFAULT.parse().unwrap_or(Self { top: BarConfig::default(), bottom: BarConfig::default() })
    }
}

impl Config {
    #[must_use]
    pub const fn bar(&self, edge: Edge) -> &BarConfig {
        match edge {
            Edge::Top => &self.top,
            Edge::Bottom => &self.bottom,
        }
    }

    const fn bar_mut(&mut self, edge: Edge) -> &mut BarConfig {
        match edge {
            Edge::Top => &mut self.top,
            Edge::Bottom => &mut self.bottom,
        }
    }

    /// The items of one slot, left to right.
    #[must_use]
    pub fn items(&self, slot: SlotId) -> &[Item] {
        self.bar(slot.edge).items(slot.place)
    }

    /// What can still go in `slot`: every item the slot takes and doesn't
    /// hold yet, or nothing when it's full.
    pub fn offered(&self, slot: SlotId) -> impl Iterator<Item = Item> + '_ {
        let held = self.items(slot);
        ITEMS.into_iter().filter(move |item| held.len() < MAX_SLOT_ITEMS && item.fits(slot.place) && !held.iter().any(|h| h.same_kind(*item)))
    }

    /// Makes one change. `false` if it changes nothing: the value was
    /// already set, there's no such item, the item is at the end it moves
    /// toward, or the slot doesn't take the item.
    #[must_use]
    pub fn apply(&mut self, edit: Edit) -> bool {
        match edit {
            Edit::Shown(edge, shown) => replace(&mut self.bar_mut(edge).shown, shown),
            Edit::TextSize(edge, size) => replace(&mut self.bar_mut(edge).text_size, size),
            Edit::Separators(edge, on) => replace(&mut self.bar_mut(edge).separators, on),
            Edit::Add(slot, item) => {
                let offered = self.offered(slot).any(|o| o.same_kind(item));
                if offered {
                    self.bar_mut(slot.edge).items_mut(slot.place).push(item);
                }
                offered
            }
            Edit::Remove(slot, index) => {
                let items = self.bar_mut(slot.edge).items_mut(slot.place);
                let index = usize::from(index);
                let held = index < items.len();
                if held {
                    items.remove(index);
                }
                held
            }
            Edit::Move(slot, index, toward) => {
                let items = self.bar_mut(slot.edge).items_mut(slot.place);
                let from = usize::from(index);
                let to = match toward {
                    Toward::Left => from.checked_sub(1),
                    Toward::Right => from.checked_add(1),
                };
                let Some(to) = to.filter(|&to| from.max(to) < items.len()) else { return false };
                items.swap(from, to);
                true
            }
            Edit::Style(slot, index, style) => match self.bar_mut(slot.edge).items_mut(slot.place).get_mut(usize::from(index)) {
                Some(Item::ProgressBar(old)) => replace(old, style),
                Some(_) | None => false,
            },
        }
    }

    /// Takes everything from `card` but the parts in `changes`, which stay:
    /// for a config read late, after the user already changed something.
    pub fn merge(&mut self, card: Config, changes: Changes) {
        let Config { top, bottom } = card;
        for (edge, card) in [(Edge::Top, top), (Edge::Bottom, bottom)] {
            let bar = self.bar_mut(edge);
            // Every field by name, so a new one fails the build here.
            let BarConfig { shown, text_size, separators, left, center, right } = card;
            keep(changes.has(edge, Part::Shown), &mut bar.shown, shown);
            keep(changes.has(edge, Part::TextSize), &mut bar.text_size, text_size);
            keep(changes.has(edge, Part::Separators), &mut bar.separators, separators);
            keep(changes.has(edge, Part::Left), &mut bar.left, left);
            keep(changes.has(edge, Part::Center), &mut bar.center, center);
            keep(changes.has(edge, Part::Right), &mut bar.right, right);
        }
    }

    /// The config on the card. No file gives the default. In a damaged one
    /// each bar loads by itself: a bar line that doesn't parse gives that
    /// bar's default and leaves the other alone. Loading writes nothing.
    ///
    /// # Errors
    ///
    /// The card's error: the file may be fine, so don't save over it.
    pub fn load(storage: &mut impl Storage) -> Result<Loaded, StorageError> {
        let default = |whole| Loaded { config: Self::default(), whole };
        match storage.size(PATH) {
            Ok(size) if size > MAX_FILE_BYTES => return Ok(default(false)),
            Ok(_) => {}
            Err(StorageError::NotFound) => return Ok(default(true)),
            Err(e) => return Err(e),
        }
        match storage.read(PATH) {
            // Lossy: a damaged byte spoils its own line, not the file.
            Ok(data) => Ok(Self::parse_each_bar(&String::from_utf8_lossy(&data))),
            Err(StorageError::NotFound) => Ok(default(true)),
            Err(e) => Err(e),
        }
    }

    /// Copies a file that didn't load whole to `statusbar.conf.bad`, for
    /// the user to repair; only the latest one is kept. Call it before the first `save` over that file,
    /// and don't save if it fails.
    ///
    /// # Errors
    ///
    /// The card's error, from the read or the write.
    pub fn keep_bad(storage: &mut impl Storage) -> Result<(), StorageError> {
        let size = usize::try_from(storage.size(PATH)?).unwrap_or(usize::MAX).min(MAX_BAD_BYTES);
        let mut data = vec![0; size];
        let mut read = 0;
        while let Some(rest) = data.get_mut(read..).filter(|rest| !rest.is_empty()) {
            match storage.read_at(PATH, read as u64, rest)? {
                0 => break,
                n => read = read.saturating_add(n),
            }
        }
        data.truncate(read);
        storage.write(BAD_PATH, &data)
    }

    /// Writes the config to the card, whole or not at all (`Storage::write`).
    ///
    /// # Errors
    ///
    /// The card's error; the old file stays then.
    pub fn save(&self, storage: &mut impl Storage) -> Result<(), StorageError> {
        let mut text = String::new();
        write!(text, "{FILE_HEADER}\n{self}").map_err(|_| StorageError::Io)?;
        storage.write(PATH, text.as_bytes())
    }

    fn parse_each_bar(text: &str) -> Loaded {
        // `save` always writes a header line: an empty file is a lost one,
        // with nothing in it to keep.
        if text.trim().is_empty() {
            return Loaded { config: Self::default(), whole: true };
        }
        let parsed = text.parse::<Self>();
        let mut whole = parsed.is_ok();
        let mut config = parsed.unwrap_or_else(|_| Self::from_good_lines(text));
        // A hand-written slot can be longer than the settings can list.
        for edge in Edge::ALL {
            for place in Place::ALL {
                let items = config.bar_mut(edge).items_mut(place);
                whole &= items.len() <= MAX_SLOT_ITEMS;
                items.truncate(MAX_SLOT_ITEMS);
            }
        }
        Loaded { config, whole }
    }

    /// The bars of a text that doesn't parse as a whole: a bar whose line is
    /// bad gets its default. A bar with no line is empty, as in a good
    /// text, unless a line names no bar: that one may have been it.
    fn from_good_lines(text: &str) -> Self {
        let default = Self::default();
        let (mut top, mut bottom) = (None, None);
        let mut unknown = false;
        for line in text.lines() {
            let code = line.split_once('#').map_or(line, |(code, _comment)| code).trim();
            let (bar, edge) = match code.split_once(':').map(|(name, _)| name.trim()) {
                Some("top") => (&mut top, Edge::Top),
                Some("bottom") => (&mut bottom, Edge::Bottom),
                Some(_) | None => {
                    unknown |= !code.is_empty();
                    continue;
                }
            };
            let parsed = code.parse::<Self>().ok();
            *bar = Some(parsed.as_ref().unwrap_or(&default).bar(edge).clone());
        }
        let missing = |edge| if unknown { default.bar(edge).clone() } else { BarConfig::default() };
        Self { top: top.unwrap_or_else(|| missing(Edge::Top)), bottom: bottom.unwrap_or_else(|| missing(Edge::Bottom)) }
    }
}

/// Sets `slot` to `new`; whether that changed it.
fn replace<T: PartialEq>(slot: &mut T, new: T) -> bool {
    let changed = *slot != new;
    *slot = new;
    changed
}

/// `card`'s value over `ours`, unless ours changed.
fn keep<T>(changed: bool, ours: &mut T, card: T) {
    if !changed {
        *ours = card;
    }
}
