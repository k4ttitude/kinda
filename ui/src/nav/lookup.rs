//! Looking a word up: holding it in the reader marks it and opens a panel
//! over the page with what the dictionary says (`21-dictionary-*.html`).
//!
//! Everything is looked up before anything is drawn, so the mark and the
//! panel appear in one update and go in one. Only a dictionary's first
//! lookup may take seconds: the panel then shows how far it is, and
//! `Ui::work` reads on between inputs.

use alloc::{boxed::Box, string::String, vec::Vec};
use core::ops::Range;

use embedded_graphics::prelude::*;

use super::{Refresh, Screen, Ui};
use crate::{
    SCREEN_SIZE,
    dict::{
        self, Answer, Builder, Dictionary, Error, Installed, Opened,
        entry::Text,
        flow::{self, Flow},
    },
    reader::{Held, Marks, Reader, progress},
    screens::lookup as panel,
    storage::{Storage, StorageError},
    view::CONTENT_WIDTH,
};

/// Word lists up to this size are read at once, without the progress: about
/// 0.1 s on the device (an estimate), less than one more panel update takes.
const SMALL_LISTS: u64 = 256 << 10;
/// The least time between two updates of the progress. One takes the panel
/// 0.33 s, in which nothing is read.
const PROGRESS_MS: u64 = 1000;

/// Which dictionary the user picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// Nothing yet: the first one on the card.
    #[default]
    First,
    /// Holding a word does what Controls says.
    Off,
    /// This folder; the first one on the card when it's gone.
    Named(String),
}

impl Choice {
    /// From the saved state, where "" is off.
    fn from_state(name: Option<&str>) -> Self {
        match name {
            None => Choice::First,
            Some("") => Choice::Off,
            Some(name) => Choice::Named(String::from(name)),
        }
    }

    fn to_state(&self) -> Option<String> {
        match self {
            Choice::First => None,
            Choice::Off => Some(String::new()),
            Choice::Named(name) => Some(name.clone()),
        }
    }
}

/// The dictionaries on the card and the one in use.
#[derive(Debug, Default)]
pub struct Dictionaries {
    choice: Choice,
    /// `choice` waits to be saved.
    unsaved: bool,
    /// What's on the card, as last listed.
    pub list: Vec<Installed>,
    /// The one in use, once a word was looked up.
    open: Option<Box<Dictionary>>,
}

impl Dictionaries {
    pub(super) fn from_state(state: &progress::State) -> Self {
        Self { choice: Choice::from_state(state.dictionary.as_deref()), ..Self::default() }
    }

    /// The index in `list` of the one in use; `None` when it's off or there
    /// is none.
    pub fn chosen(&self) -> Option<usize> {
        match &self.choice {
            Choice::Off => None,
            Choice::First => (!self.list.is_empty()).then_some(0),
            Choice::Named(name) => self.list.iter().position(|d| d.name == *name).or((!self.list.is_empty()).then_some(0)),
        }
    }

    pub fn is_off(&self) -> bool {
        self.choice == Choice::Off
    }

    /// After the card was out: what's on it may have changed. A choice not
    /// saved yet stays, and so does the old one if `new` is `None`: the card
    /// couldn't say.
    pub(super) fn card_changed(&mut self, new: Option<Self>) {
        self.open = None;
        self.list.clear();
        if let Some(new) = new.filter(|_| !self.unsaved) {
            self.choice = new.choice;
        }
    }

    /// Takes over a choice of `old` that no card has yet.
    pub(super) fn keep_unsaved(&mut self, old: Self) {
        if old.unsaved {
            (self.choice, self.unsaved) = (old.choice, true);
        }
    }

    /// Another card came: it gets nothing from the one before.
    pub(super) const fn forget_unsaved(&mut self) {
        self.unsaved = false;
    }
}

/// What the panel says.
#[derive(Debug)]
pub enum Body {
    Entry { text: Box<Text>, flow: Flow, pages: Vec<flow::Page> },
    /// The word isn't there; these are close to it.
    Similar(Vec<String>),
    /// The word lists are being read: how far it is, in percent.
    Building { builder: Option<Box<Builder>>, percent: u8 },
    NoDictionary,
    CardOut,
    /// The dictionary can't be read.
    Failed,
}

/// The looked-up word and its panel.
#[derive(Debug)]
pub struct Lookup {
    held: Held,
    pub marks: Marks,
    /// The entry's word, or the one on the page.
    pub title: String,
    pub body: Body,
    /// The rows the panel takes, at the screen's top or bottom.
    pub rows: Range<i32>,
    /// The panel is at the top.
    pub above: bool,
    /// The time the page's status bar shows.
    clock: Option<u64>,
    /// When the progress was last drawn, on the `tick` clock.
    progress_ms: u64,
}

/// The rows of a panel that needs `need` px, on the side of `lines` with more
/// room. It never covers those lines or the one next to them, and its edge
/// cuts no line. True: it's at the top.
fn place(reader: &Reader, lines: &Range<usize>, need: i32) -> (bool, Range<i32>) {
    // Fits: 1216.
    let height = SCREEN_SIZE.height as i32;
    let room = reader.room(lines);
    if room.above > height - room.below {
        let end = reader.free_edge(need.min(room.above), false).min(room.above);
        (true, 0..end)
    } else {
        let start = reader.free_edge((height - need).max(room.below), true).max(room.below);
        (false, start..height)
    }
}

impl<S: Storage> Ui<S> {
    /// The looked-up word and its panel, while that's on screen.
    pub fn lookup(&self) -> Option<&Lookup> {
        self.lookup.as_ref()
    }

    /// A long press on the page: looks up the word there. False if there's
    /// none, or the dictionary is off.
    pub(super) fn hold_word(&mut self, point: Point) -> bool {
        if self.dictionary.is_off() {
            return false;
        }
        // Not through the panel.
        if self.lookup.as_ref().is_some_and(|l| l.rows.contains(&point.y)) {
            return false;
        }
        let Some(held) = self.reader.as_ref().and_then(|r| r.word_at(point)) else { return false };
        self.look_up(held);
        true
    }

    /// Looks `held` up and shows the answer, or the first lookup's progress.
    fn look_up(&mut self, held: Held) {
        // Another word held while the lists are read: that goes on.
        let builder = match self.lookup.as_mut().map(|l| &mut l.body) {
            Some(Body::Building { builder, .. }) => builder.take(),
            Some(Body::Entry { .. } | Body::Similar(_) | Body::NoDictionary | Body::CardOut | Body::Failed) | None => None,
        };
        if let Some(builder) = builder {
            return self.show_building(held, builder);
        }
        match self.open_dictionary(false) {
            Ok(None) => self.show_answer(held, false),
            Ok(Some(Waits::Builder(builder))) => self.show_building(held, builder),
            Ok(Some(Waits::NoDictionary)) => self.show_message(held, Body::NoDictionary),
            Err(e) => self.show_message(held, Self::why(e)),
        }
    }

    /// What the panel says about an error.
    const fn why(e: Error) -> Body {
        match e {
            Error::Storage(StorageError::NoCard) => Body::CardOut,
            Error::Storage(StorageError::NotFound | StorageError::TooBig | StorageError::Io) | Error::Damaged | Error::Stale => Body::Failed,
        }
    }

    /// Opens the dictionary in use, unless it's open. `None`: it's ready.
    /// `fresh`: its index is built again.
    fn open_dictionary(&mut self, fresh: bool) -> Result<Option<Waits>, Error> {
        if self.card_out {
            return Err(Error::Storage(StorageError::NoCard));
        }
        if self.dictionary.open.is_some() && !fresh {
            return Ok(None);
        }
        self.dictionary.open = None;
        self.dictionary.list = dict::installed(&mut self.storage)?;
        let Some(from) = self.dictionary.chosen().and_then(|i| self.dictionary.list.get(i)) else { return Ok(Some(Waits::NoDictionary)) };
        let mut opened = dict::open(&mut self.storage, from, fresh)?;
        loop {
            match opened {
                Opened::Ready(dictionary) => {
                    self.dictionary.open = Some(dictionary);
                    return Ok(None);
                }
                Opened::Build(builder) if builder.bytes() > SMALL_LISTS => return Ok(Some(Waits::Builder(builder))),
                Opened::Build(builder) => opened = builder.step(&mut self.storage)?,
            }
        }
    }

    /// Asks the open dictionary for `held` and shows the answer. `again`: a
    /// changed dictionary was read again already.
    fn show_answer(&mut self, held: Held, again: bool) {
        let (Some(dictionary), Some(reader)) = (&self.dictionary.open, &self.reader) else { return };
        // The word with all its hyphens first, then the part held.
        let words = [reader.text(&held.whole), reader.text(&held.part)];
        let words = if held.whole == held.part { words.get(1..).unwrap_or_default() } else { &words };
        match dictionary.look_up(&mut self.storage, words) {
            Ok((i, answer)) => {
                let range = if i + 1 < words.len() { &held.whole } else { &held.part };
                let marks = reader.marks(range);
                let word = String::from(reader.text(range));
                self.show_found(held, marks, word, answer);
            }
            // Changed, or gone, since it was opened.
            Err(Error::Stale | Error::Storage(StorageError::NotFound)) if !again => match self.open_dictionary(true) {
                Ok(None) => self.show_answer(held, true),
                Ok(Some(Waits::Builder(builder))) => self.show_building(held, builder),
                Ok(Some(Waits::NoDictionary)) => self.show_message(held, Body::NoDictionary),
                Err(e) => self.show_message(held, Self::why(e)),
            },
            Err(e) => {
                // Opened again at the next lookup.
                self.dictionary.open = None;
                self.show_message(held, Self::why(e));
            }
        }
    }

    fn show_found(&mut self, held: Held, marks: Marks, word: String, answer: Answer) {
        match answer {
            Answer::Found { word, text } => {
                // Fits: 616.
                let flow = Flow::new(&text, CONTENT_WIDTH as i32);
                let need = panel::CHROME + flow.height();
                self.show_lookup(held, marks, word, need, |height| {
                    let pages = flow.pages(height - panel::CHROME);
                    Body::Entry { text: Box::new(text), flow, pages }
                });
            }
            Answer::Similar(words) => {
                let need = panel::similar_height(words.len());
                self.show_lookup(held, marks, word, need, |height| {
                    let mut words = words;
                    words.truncate(panel::similar_rows(height, words.len()));
                    Body::Similar(words)
                });
            }
        }
    }

    fn show_building(&mut self, held: Held, builder: Box<Builder>) {
        let percent = builder.percent();
        self.show_message(held, Body::Building { builder: Some(builder), percent });
    }

    /// Shows a panel that says `body` about the word on the page.
    fn show_message(&mut self, held: Held, body: Body) {
        let Some(reader) = &self.reader else { return };
        let marks = reader.marks(&held.part);
        let word = String::from(reader.text(&held.part));
        self.show_lookup(held, marks, word, panel::message_height(&body), |_| body);
    }

    /// Puts the panel up, or changes the one that is: `need` px high if
    /// there's room, with the body `body` makes for its height.
    fn show_lookup(&mut self, held: Held, marks: Marks, title: String, need: i32, body: impl FnOnce(i32) -> Body) {
        let Some(reader) = &self.reader else { return };
        let (above, rows) = place(reader, &marks.lines, need);
        let body = body(rows.end - rows.start);
        let old = self.lookup.take();
        let same_marks = old.as_ref().is_some_and(|old| old.marks == marks);
        // The page under a panel already up keeps its status bar.
        let clock = old.map_or(self.clock_drawn, |old| old.clock);
        self.lookup = Some(Lookup { held, marks, title, body, rows, above, clock, progress_ms: self.clock_ms });
        // A new number for each panel: a tap queued behind one that changes
        // it is dropped, like any tap aimed at an old screen.
        self.lookups = self.lookups.wrapping_add(1);
        let screen = Screen::Lookup { number: self.lookups, page: 0 };
        match self.stack.last_mut() {
            Some(top @ Screen::Lookup { .. }) => *top = screen,
            _ => self.push(screen),
        }
        self.mark_chrome_as(if same_marks { Refresh::Partial } else { Refresh::Lookup });
    }

    /// Looks up a similar word the panel offered.
    pub(super) fn look_up_similar(&mut self, i: u8) {
        let Some(Lookup { held, marks, body: Body::Similar(words), .. }) = &self.lookup else { return };
        let Some(word) = words.get(usize::from(i)).cloned() else { return };
        let (held, marks) = (held.clone(), marks.clone());
        let Some(dictionary) = &self.dictionary.open else { return };
        match dictionary.look_up(&mut self.storage, &[&word]) {
            Ok((_, answer)) => self.show_found(held, marks, word, answer),
            Err(e) => {
                self.dictionary.open = None;
                self.show_message(held, Self::why(e));
            }
        }
    }

    /// Closes the panel and takes the mark off, in one update.
    pub(super) fn close_lookup(&mut self) {
        if !matches!(self.screen(), Screen::Lookup { .. }) {
            return;
        }
        self.stack.pop();
        let clock = self.lookup.take().and_then(|l| l.clock);
        self.looked_up = true;
        if self.bar_clock() == clock {
            self.mark_chrome_as(Refresh::Lookup);
        } else {
            // The minute turned under the panel: the status bar too.
            self.mark_same_style(Refresh::Lookup);
        }
    }

    /// Lets go of a lookup whose panel went another way (home, sleep, a
    /// card that came), and of the reading it waited for.
    pub(super) fn tidy_lookup(&mut self) {
        if self.lookup.is_some() && !self.stack.iter().any(|s| matches!(s, Screen::Lookup { .. })) {
            self.lookup = None;
            self.looked_up = true;
        }
    }

    /// The pages of the entry shown.
    pub(super) fn lookup_pages(&self) -> usize {
        match self.lookup.as_ref().map(|l| &l.body) {
            Some(Body::Entry { pages, .. }) => pages.len(),
            Some(Body::Similar(_) | Body::Building { .. } | Body::NoDictionary | Body::CardOut | Body::Failed) | None => 1,
        }
    }

    /// Whether word lists are being read, and the panel shows it.
    pub(super) fn dictionary_work(&self) -> bool {
        let waits = matches!(self.lookup, Some(Lookup { body: Body::Building { builder: Some(_), .. }, .. }));
        waits && self.dirty.is_none() && !self.sleep_wanted && matches!(self.screen(), Screen::Lookup { .. })
    }

    /// Reads on in the word lists, and shows the answer once that's done.
    /// Returns whether there was anything to do.
    pub(super) fn dictionary_step(&mut self) -> bool {
        if !self.dictionary_work() {
            return false;
        }
        let Some(lookup) = &mut self.lookup else { return false };
        let Body::Building { builder, percent } = &mut lookup.body else { return false };
        let Some(work) = builder.take() else { return false };
        match work.step(&mut self.storage) {
            Ok(Opened::Build(work)) => {
                let now = work.percent();
                *builder = Some(work);
                if now != *percent && self.clock_ms >= lookup.progress_ms.saturating_add(PROGRESS_MS) {
                    *percent = now;
                    lookup.progress_ms = self.clock_ms;
                    self.mark_chrome_as(Refresh::Partial);
                }
            }
            Ok(Opened::Ready(dictionary)) => {
                self.dictionary.open = Some(dictionary);
                let held = lookup.held.clone();
                self.show_answer(held, true);
            }
            Err(e) => {
                let held = lookup.held.clone();
                self.show_message(held, Self::why(e));
            }
        }
        true
    }

    /// Lists the dictionaries for the settings. Without a card there are none.
    pub(super) fn list_dictionaries(&mut self) {
        self.dictionary.list = dict::installed(&mut self.storage).unwrap_or_default();
    }

    /// Settings: uses the dictionary at `i` of the list, or none.
    pub(super) fn pick_dictionary(&mut self, i: Option<u8>) {
        let choice = match i {
            None => Choice::Off,
            Some(i) => match self.dictionary.list.get(usize::from(i)) {
                Some(d) => Choice::Named(d.name.clone()),
                None => return,
            },
        };
        if choice != self.dictionary.choice {
            self.dictionary.choice = choice;
            self.dictionary.unsaved = true;
            self.dictionary.open = None;
            self.save_dictionary();
            self.mark(Refresh::Partial);
        }
    }

    /// Saves the choice if it changed. A failed write tries again at the
    /// next save.
    pub(super) fn save_dictionary(&mut self) {
        if !self.dictionary.unsaved || self.card_lent {
            return;
        }
        let name = self.dictionary.choice.to_state();
        self.dictionary.unsaved = progress::update_state(&mut self.storage, |state| state.dictionary = name).is_err();
    }

    /// How the panel shows a page turn: after a lookup, with `clean_lookups`
    /// set, a full refresh, which clears whatever the mark left.
    pub(super) fn turn_refresh(&mut self) -> Refresh {
        if core::mem::take(&mut self.looked_up) && self.clean_lookups { Refresh::Clean } else { Refresh::Turn }
    }

    /// Whether the first page turn after a lookup gets a full refresh.
    pub fn set_clean_lookups(&mut self, clean: bool) {
        self.clean_lookups = clean;
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::big_dictionary;

/// Why the dictionary isn't ready.
enum Waits {
    Builder(Box<Builder>),
    NoDictionary,
}
