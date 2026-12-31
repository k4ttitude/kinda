//! When the panel's phases start, and how the frame rows of the next phase
//! are shared between the two cores while the scan of this one runs.
//!
//! The rule all of this keeps: a phase is never shorter than the period.
//! If a frame isn't ready when its phase should start, that phase starts
//! late and lasts the whole period from its real start; the period grows,
//! the drive never shrinks.

use core::{
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering},
};

/// The shortest phase: 12,000 µs, the vendor's 85 Hz pace (340 clocks a
/// line, 700 lines, `render_lcd.c:98-99`), which dpReader also uses. A scan
/// takes about 11.87 ms on the device, so this leaves about 130 µs between
/// one scan's end and the next one's start.
pub const PHASE_FLOOR_US: u32 = 12_000;

/// The rows of one frame, handed out once each, in order, to whichever core
/// asks next. A core that is busy elsewhere (the input poll, a slow row)
/// takes fewer rows and the other takes more, so neither waits on a fixed
/// half.
pub struct RowQueue {
    next: AtomicUsize,
    end: usize,
}

impl RowQueue {
    #[must_use]
    pub const fn new(rows: Range<usize>) -> Self {
        Self { next: AtomicUsize::new(rows.start), end: rows.end }
    }

    /// The next row nobody has taken yet, or `None` once all are taken.
    /// Each row comes out exactly once, whichever core asks. `Relaxed` is
    /// enough: the counter only hands out numbers, and the rows' data is
    /// published by whoever waits for both cores to finish.
    pub fn take(&self) -> Option<usize> {
        // Each core calls once more after the last row, so the counter ends
        // at most two past `end`: no overflow.
        let row = self.next.fetch_add(1, Ordering::Relaxed);
        (row < self.end).then_some(row)
    }
}

/// The panel's timing as the period estimate needs it.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// One gate row on the bus (µs). Row `r` of a frame can be rewritten
    /// once the LCD has sent it, `(r + 3) × row_us` after `lead_us`.
    pub row_us: f32,
    /// From a phase's planned start to the row before the first: the LCD's
    /// start, and the blank rows in which the gate clock starts (µs).
    pub lead_us: u32,
    /// Added to the estimate for interrupts and timer jitter (µs).
    pub jitter_us: u32,
}

/// Which cores build a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cores {
    /// Core 0 alone: core 1 didn't wake for this update.
    One,
    /// Both: core 1 builds the table, then both take rows.
    Two,
}

/// The period between phase starts for frames whose rows cost `row_cost`
/// µs each (gate rows `first..first + row_cost.len()`, as measured on the
/// first frame), built by `cores` behind the scan.
///
/// With two cores, one builds the phase's `PairTable` (`table_us`) while
/// the other is away for up to `away_us` (the input poll); then each takes
/// the next row as soon as it's free and the LCD has sent that row. With
/// one, core 0 is away, then builds the table, then every row. Row costs count 1/16 more than measured: on the device a rewrite
/// behind the scan ran up to 1.5% slower than the first frame (2026-12-12
/// logs: rows rewritten up to 150 to 260 µs after the 13.7 to 17.4 ms first
/// frame).
///
/// Never below `PHASE_FLOOR_US`. Above it when the rows can't keep up with
/// the scan: the period grows to fit them, the drive never shortens.
#[must_use]
pub fn phase_period(row_cost: impl IntoIterator<Item = u32>, first: usize, table_us: u32, away_us: u32, cores: Cores, timing: &Timing) -> u32 {
    // When each core is next free: the table builder, and the one that
    // polled. With one core, the second is never free.
    let mut free = match cores {
        Cores::Two => [table_us, table_us.max(away_us)],
        Cores::One => [away_us.saturating_add(table_us), u32::MAX],
    };
    for (i, cost) in row_cost.into_iter().enumerate() {
        // Both are at most a frame's µs: f32 holds them exactly enough.
        let due = (first.saturating_add(i).saturating_add(3) as f32 * timing.row_us) as u32;
        let core = usize::from(free[1] < free[0]);
        let Some(at) = free.get_mut(core) else { continue };
        *at = (*at).max(due).saturating_add(cost.saturating_add(cost / 16));
    }
    let finished = match cores {
        Cores::One => free[0],
        Cores::Two => free[0].max(free[1]),
    };
    let need = finished.saturating_add(timing.lead_us).saturating_add(timing.jitter_us);
    need.max(PHASE_FLOOR_US)
}

/// When the phase after one planned at `planned` µs and begun at `began`
/// µs starts: a whole period after whichever is later. A phase that begins
/// late, because its frame wasn't ready, still drives for the full period.
#[must_use]
pub fn next_start(planned: u64, began: u64, period: u32) -> u64 {
    planned.max(began).saturating_add(u64::from(period))
}

#[cfg(test)]
mod tests;
