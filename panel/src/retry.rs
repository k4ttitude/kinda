//! When a panel update that didn't show is tried again: first the wait for
//! the power chip inside one update (`Wake`), then the whole update
//! (`Missed`). Times are in ms since start, from the caller's clock.

use crate::drive::Change;

/// How long the TPS65185 gets to answer, from the first try that failed.
///
/// After a power-off the chip runs its power-down strobes and a 100 ms
/// discharge, then goes to sleep (SLVSAQ8G, 8.3.3 and 8.4.1). If WAKEUP rises
/// just as it falls asleep, it answers nothing until it has woken again. On
/// the device that was a window of 3 ms, about 220 ms after the power-off, and
/// it answered at most 11 ms after the first failed read (2026-12-25). The
/// rest is margin for other chips and temperatures.
pub const WAKE_LIMIT_MS: u64 = 100;

/// The tries to reach the power chip in one update.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wake {
    first_failed_ms: Option<u64>,
    failed: u32,
}

impl Wake {
    /// Notes that a try failed at `now_ms`, and says whether to try again.
    /// The caller waits a little before each try.
    pub fn again(&mut self, now_ms: u64) -> bool {
        self.failed = self.failed.saturating_add(1);
        let since = *self.first_failed_ms.get_or_insert(now_ms);
        now_ms.saturating_sub(since) < WAKE_LIMIT_MS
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

/// What the panel should show and doesn't, because the update failed.
#[derive(Clone, Copy, Debug)]
struct Late {
    change: Change,
    /// Updates that failed since the last input.
    failed: usize,
    /// No try before this.
    due_ms: u64,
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
            late.change = late.change.and(drew);
        }
        // With no tries left it goes on only for a new draw.
        let allowed = drew.is_some() || late.failed <= self.waits_ms.len();
        (allowed && now_ms >= late.due_ms).then_some(late.change)
    }

    /// Notes that the update for `change` failed at `now_ms`.
    pub fn failed(&mut self, change: Change, now_ms: u64) {
        let failed = self.late.map_or(0, |late| late.failed).saturating_add(1);
        // The last wait stays the shortest time between tries after it.
        let wait = self.waits_ms.get(failed - 1).or(self.waits_ms.last()).copied().unwrap_or(0);
        self.late = Some(Late { change, failed, due_ms: now_ms.saturating_add(wait) });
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
        self.late.filter(|late| late.failed <= self.waits_ms.len()).map(|late| late.due_ms)
    }
}

#[cfg(test)]
mod tests;
