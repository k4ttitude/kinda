//! Noticing that a card was taken out or put in. The board has no pin that
//! says so, so Kinda has to ask the card, or the empty slot, now and then.

/// How long between two checks of a card that's in use, in ms. A card taken
/// out is noticed on the second check, so within 1.6 s.
pub const WATCH_MS: u32 = 800;
/// The same for a mounted card while Kinda is idle: a pull shows within
/// about 2 s. A check takes 30 to 70 µs, and the inputs are read 75 times in
/// between, so it costs no battery to speak of.
const IDLE_MS: u32 = 1500;
/// How soon a mounted card that missed a check is asked again, in ms.
const AGAIN_MS: u32 = 250;
/// How long between two looks into a slot without a usable card, in ms.
const LOOK_MS: u32 = 1500;
/// The longest that grows to for a card that's in but can't be read: a try
/// may then block for as long as 1.5 s.
const LOOK_MAX_MS: u32 = 48_000;

/// Watches a card in use, between its transfers.
#[derive(Debug, Default)]
pub struct Watch {
    /// The card didn't answer the last check.
    missed: bool,
}

impl Watch {
    pub const fn new() -> Self {
        Self { missed: false }
    }

    /// How long to wait until the next check of a mounted card.
    #[must_use]
    pub fn idle_ms(&self) -> u32 {
        if self.missed { AGAIN_MS } else { IDLE_MS }
    }

    /// Checks the card. `answers` asks for its status. One miss may be a bus
    /// error, so only the second in a row counts, and then only if
    /// `find_again` can't identify the same card either.
    #[must_use]
    pub fn still_there<C>(&mut self, card: &mut C, answers: impl Fn(&mut C) -> bool, find_again: impl Fn(&mut C) -> bool) -> bool {
        if answers(card) {
            self.missed = false;
            return true;
        }
        if !self.missed {
            self.missed = true;
            return true;
        }
        self.missed = !find_again(card);
        !self.missed
    }
}

/// What a try to identify a card in the slot gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Card,
    /// Nothing answered, or nothing that made sense: found out at once.
    Empty,
    /// It failed after a long wait, up to 1.5 s: only a card does that.
    Broken,
}

/// The slot while Kinda has no card it can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// A card is in that Kinda can't use, such as an exFAT one. It has to go
    /// before another can come.
    occupied: bool,
    wait_ms: u32,
}

impl Default for Slot {
    fn default() -> Self {
        Self::new()
    }
}

impl Slot {
    /// An empty slot.
    pub const fn new() -> Self {
        Self { occupied: false, wait_ms: LOOK_MS }
    }

    /// How long to wait until the next look.
    #[must_use]
    pub fn wait_ms(&self) -> u32 {
        self.wait_ms
    }

    /// Looks into the slot. True if a card came: mount it, and say how that
    /// went with `cant_use` or `cant_read` if it failed.
    #[must_use]
    pub fn look<C>(&mut self, card: &mut C, answers: impl Fn(&mut C) -> bool, probe: impl Fn(&mut C) -> Probe) -> bool {
        if self.occupied {
            self.occupied = answers(card);
            return false;
        }
        match probe(card) {
            Probe::Card => return true,
            Probe::Empty => self.wait_ms = LOOK_MS,
            Probe::Broken => self.cant_read(),
        }
        false
    }

    /// The card that came can be read, but not used: wait until it goes.
    pub fn cant_use(&mut self) {
        *self = Self { occupied: true, wait_ms: LOOK_MS };
    }

    /// The card that came gives errors, perhaps because it isn't all the way
    /// in yet: try again, each time later.
    pub fn cant_read(&mut self) {
        *self = Self { occupied: false, wait_ms: self.wait_ms.saturating_mul(2).min(LOOK_MAX_MS) };
    }
}

/// What one check before the last saves found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// A mounted card, as before. It may still have missed one answer.
    AsBefore,
    /// A card that was mounted just now, and read.
    Mounted,
    /// A card that went before it was read: it has to be mounted again.
    Refused,
    /// The mounted card is out, since this check. It may be back already.
    Out,
    /// No card, as before.
    Empty,
    /// The USB drive has the card.
    Lent,
}

/// Checks until the card can take the last saves or there's none, without
/// the waits between checks: Kinda is about to go off, or to lend the card,
/// and what isn't saved then is lost. Stops when `slow` says that the checks
/// took too long.
pub fn settle(mut check: impl FnMut() -> Found, slow: impl Fn() -> bool) {
    let mut answered = false;
    // The longest useful way: an answer missed, out, refused, out, mounted.
    for _ in 0..5 {
        let done = match check() {
            Found::Mounted | Found::Empty | Found::Lent => true,
            Found::AsBefore => core::mem::replace(&mut answered, true),
            Found::Refused | Found::Out => false,
        };
        if done || slow() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;

    /// Checks a card that answers as `answers` says, one per check, and can
    /// be identified again if `back`. Returns what each check said.
    fn watch(answers: &[bool], back: bool) -> alloc::vec::Vec<bool> {
        let mut watch = Watch::new();
        answers.iter().map(|&answer| watch.still_there(&mut (), |()| answer, |()| back)).collect()
    }

    #[test]
    fn one_missed_answer_ends_nothing() {
        assert_eq!(watch(&[true, false, true, false, true], false), [true; 5]);
    }

    #[test]
    fn a_missed_check_is_repeated_soon() {
        let mut watch = Watch::new();
        assert_eq!(watch.idle_ms(), IDLE_MS);
        assert!(watch.still_there(&mut (), |()| false, |()| false));
        assert_eq!(watch.idle_ms(), AGAIN_MS);
        assert!(watch.still_there(&mut (), |()| true, |()| false));
        assert_eq!(watch.idle_ms(), IDLE_MS);
    }

    #[test]
    fn two_in_a_row_mean_its_gone() {
        assert_eq!(watch(&[true, false, false], false), [true, true, false]);
        assert_eq!(watch(&[false, false, false], false), [true, false, false]);
    }

    #[test]
    fn a_card_that_was_reset_is_found_again() {
        assert_eq!(watch(&[false, false, false, false], true), [true; 4]);
    }

    #[test]
    fn each_check_asks_once_and_searches_only_after_two_misses() {
        let (asked, searched) = (Cell::new(0), Cell::new(0));
        let mut watch = Watch::new();
        let mut check = |answer| {
            watch.still_there(
                &mut (),
                |()| {
                    asked.set(asked.get() + 1);
                    answer
                },
                |()| {
                    searched.set(searched.get() + 1);
                    false
                },
            )
        };
        check(true);
        check(false);
        assert_eq!((asked.get(), searched.get()), (2, 0));
        check(false);
        assert_eq!((asked.get(), searched.get()), (3, 1));
    }

    /// Settles with a card that shows `found`, one per check, the last one
    /// for ever. Returns the checks made.
    fn settled(found: &[Found]) -> alloc::vec::Vec<Found> {
        let mut checks = alloc::vec::Vec::new();
        settle(
            || {
                let now = found[checks.len().min(found.len() - 1)];
                checks.push(now);
                now
            },
            || false,
        );
        checks
    }

    #[test]
    fn a_card_that_went_right_after_it_came_is_mounted_for_the_last_saves() {
        use Found::{AsBefore, Mounted, Out, Refused};
        for way in [&[Refused, Out, Mounted][..], &[Out, Mounted], &[AsBefore, Out, Mounted], &[AsBefore, Out, Refused, Out, Mounted]] {
            assert_eq!(settled(way), way, "it stops at the mounted card, not before");
        }
    }

    #[test]
    fn settling_ends() {
        use Found::{AsBefore, Empty, Lent, Mounted, Out, Refused};
        assert_eq!(settled(&[AsBefore]), [AsBefore; 2], "the first answer may have been a miss");
        assert_eq!(settled(&[Mounted]), [Mounted]);
        assert_eq!(settled(&[Empty]), [Empty]);
        assert_eq!(settled(&[Out, Empty]), [Out, Empty]);
        assert_eq!(settled(&[Lent]), [Lent]);
        assert_eq!(settled(&[Refused]).len(), 5, "a card that never stays");
        let mut checks = 0;
        settle(
            || {
                checks += 1;
                Refused
            },
            || true,
        );
        assert_eq!(checks, 1, "a slow check is the last");
    }

    /// Looks into a slot whose card answers with `probe`.
    fn look(slot: &mut Slot, probe: Probe) -> bool {
        slot.look(&mut (), |()| probe != Probe::Empty, |()| probe)
    }

    #[test]
    fn a_card_put_in_is_found_at_the_next_look() {
        let mut slot = Slot::new();
        for _ in 0..100 {
            assert!(!look(&mut slot, Probe::Empty));
            assert_eq!(slot.wait_ms(), LOOK_MS);
        }
        assert!(look(&mut slot, Probe::Card));
    }

    #[test]
    fn a_card_kinda_cant_use_is_tried_once() {
        let mut slot = Slot::new();
        assert!(look(&mut slot, Probe::Card));
        slot.cant_use();
        assert!((0..100).all(|_| !look(&mut slot, Probe::Card)), "it's still the same card");
        assert!(!look(&mut slot, Probe::Empty), "out");
        assert!(look(&mut slot, Probe::Card), "another one, or the same again");
    }

    #[test]
    fn a_card_that_fails_once_is_found_soon_and_a_broken_one_seldom_tried() {
        let mut slot = Slot::new();
        assert!(!look(&mut slot, Probe::Broken));
        assert_eq!(slot.wait_ms(), 2 * LOOK_MS);
        assert!(look(&mut slot, Probe::Card));
        // Identified, but its sectors can't be read, again and again.
        for _ in 0..10 {
            slot.cant_read();
            assert!(look(&mut slot, Probe::Card));
        }
        assert_eq!(slot.wait_ms(), LOOK_MAX_MS);
        assert!(!look(&mut slot, Probe::Empty));
        assert_eq!(slot.wait_ms(), LOOK_MS, "out: the next card is found soon");
    }
}
