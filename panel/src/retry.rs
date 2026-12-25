//! When a panel update that didn't show is tried again: first the wait for
//! the power chip inside one update (`Wake`), then the whole update
//! (`Missed`). Times are in ms since start, from the caller's clock.

use crate::drive::Change;

/// How long the TPS65185 gets to answer, from the first try it didn't.
///
/// After a power-off the chip runs its power-down strobes and a 100 ms
/// discharge, then goes to sleep (SLVSAQ8G, 8.3.3 and 8.4.1). If WAKEUP rises
/// just as it falls asleep, it answers nothing until it has woken again. On
/// the device that was a window of 3 ms, about 220 ms after the power-off, and
/// it answered at most 11 ms after the first failed read (2026-12-25). The
/// rest is margin for other chips and temperatures.
pub const WAKE_LIMIT_MS: u64 = 100;

/// How a try to power the panel on failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// The chip didn't answer: it's asleep or on its way there.
    NoAnswer,
    /// It answered, but its rails never came up. It fell asleep between the
    /// register writes and PWRUP, or a rail has a real fault. PWRUP alone
    /// doesn't free it from the first (device, 2026-12-25): it needs WAKEUP
    /// low too.
    NoPower,
}

/// The tries to power the panel on in one update.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wake {
    silent_since_ms: Option<u64>,
    /// It had its one new start after `Fault::NoPower`. That fault takes
    /// 200 ms or more to show, so a second would hold up the UI for long.
    restarted: bool,
    failed: u32,
}

impl Wake {
    /// Notes that a try failed at `now_ms`, and says whether to try again.
    /// The caller waits a little before each try.
    pub fn again(&mut self, fault: Fault, now_ms: u64) -> bool {
        self.failed = self.failed.saturating_add(1);
        match fault {
            Fault::NoAnswer => {
                let since = *self.silent_since_ms.get_or_insert(now_ms);
                now_ms.saturating_sub(since) < WAKE_LIMIT_MS
            }
            Fault::NoPower => {
                self.silent_since_ms = None;
                !core::mem::replace(&mut self.restarted, true)
            }
        }
    }

    /// The tries that failed.
    #[must_use]
    pub fn failed(&self) -> u32 {
        self.failed
    }
}

/// The waits before an update that didn't show is tried again, one after
/// another. After the last, Kinda waits for an input or a new draw.
pub const SCREEN_WAITS_MS: &[u64] = &[250, 500, 1_000, 2_000, 4_000];
/// The same for the lock screen, after which the power goes either way: the
/// user is waiting for Kinda to go off.
pub const LOCK_WAITS_MS: &[u64] = &[250, 500, 1_000];
/// No try for the lock screen starts later than this after the first. A
/// user who keeps holding POWER because nothing happens gets a forced cut 4 s
/// after Kinda began to save, and that would lose the end of the reading
/// session in the stats.
pub const LOCK_LIMIT_MS: u64 = 2_000;

/// What the panel should show and doesn't, because the update failed.
#[derive(Clone, Copy, Debug)]
struct Late {
    change: Change,
    /// Updates that failed since the last input.
    failed: usize,
    /// No try before this.
    due_ms: u64,
    /// The UI drew something since the last try: that gets a try of its own,
    /// also with none left.
    drew: bool,
}

/// Whether the panel is behind the UI, and when to try again.
#[derive(Clone, Copy, Debug)]
pub struct Missed {
    waits_ms: &'static [u64],
    late: Option<Late>,
}

impl Missed {
    /// Nothing missed. `waits_ms` are the waits before each further try.
    #[must_use]
    pub const fn new(waits_ms: &'static [u64]) -> Self {
        Self { waits_ms, late: None }
    }

    /// The panel still shows an older image than the UI drew last.
    #[must_use]
    pub const fn is_behind(&self) -> bool {
        self.late.is_some()
    }

    /// The change to show now, after the UI drew `drew` (`None`: it drew
    /// nothing). While behind, that's `None` until the next try is due, and
    /// then the missed change and the new one in one.
    pub fn take_due(&mut self, drew: Option<Change>, now_ms: u64) -> Option<Change> {
        let Some(late) = &mut self.late else { return drew };
        if let Some(drew) = drew {
            (late.change, late.drew) = (late.change.and(drew), true);
        }
        let change = late.change;
        self.try_at_ms().filter(|&at| now_ms >= at).map(|_| change)
    }

    /// Notes that the update for `change` failed at `now_ms`.
    pub fn failed(&mut self, change: Change, now_ms: u64) {
        let failed = self.late.map_or(0, |late| late.failed).saturating_add(1);
        // The last wait stays the shortest time between tries after it.
        let wait = self.waits_ms.get(failed - 1).or(self.waits_ms.last()).copied().unwrap_or(0);
        self.late = Some(Late { change, failed, due_ms: now_ms.saturating_add(wait), drew: false });
    }

    /// Notes that the panel shows the last image. Returns whether it was
    /// behind until now.
    pub fn shown(&mut self) -> bool {
        self.late.take().is_some()
    }

    /// The user touched something: try at once, and count the tries afresh.
    pub fn input(&mut self) {
        if let Some(late) = &mut self.late {
            (late.failed, late.due_ms) = (0, 0);
        }
    }

    /// When to try again by itself. `None` when the panel isn't behind or no
    /// tries are left.
    #[must_use]
    pub fn try_at_ms(&self) -> Option<u64> {
        self.late.filter(|late| late.drew || late.failed <= self.waits_ms.len()).map(|late| late.due_ms)
    }
}

#[cfg(test)]
mod tests;
