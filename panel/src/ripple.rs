//! The ripple page turn: the page cut into bands of gate rows, each band
//! starting the waveform `STEP_TICKS` after the one before, so the change
//! sweeps across the page. After dpReader's reader ripple
//! (`e0470_page_turn.c`, `e0470_reader_ripple_with_waveform`): 6 bands, one
//! tick apart, the last two together.
//!
//! A tick is one scan, as a phase is in a plain update. On tick `t` the band
//! that starts at tick `s` runs phase `t - s`; before its start and after
//! its last phase its rows are no-ops. So every row gets every phase once,
//! and an update of `n` phases takes `n + LAST_START` ticks.
//!
//! A gate row runs top to bottom in portrait, and gate row 0 is the right
//! edge (`image`), so bands of gate rows are portrait columns and the sweep
//! runs across the page. A forward turn sweeps from the right edge (gate row
//! 0) to the left, as a page turned over does, and as dpReader's forward
//! turn (`E0470_TURN_RTL`) does; a backward turn the other way.
//!
//! The frame builder's lookup table (`PairTable`) holds one phase, so a frame
//! rebuilds it where a band starts whose phase it doesn't hold: up to one
//! build per band a frame against one per phase in a plain update. Rows are
//! rebuilt in scan order, so each band's rows come together.

use core::ops::Range;

use crate::{
    FrameRow, GATE_ROWS, NOOP,
    image::{Active, Gray, PairTable, Skip},
    waveform::Phase,
};

/// Bands of gate rows, as in dpReader's reader ripple.
pub const BANDS: usize = 6;
/// Ticks between one band's start and the next one's.
pub const STEP_TICKS: usize = 1;
/// The last band's start, in steps: the last two bands start together, as
/// in dpReader ("avoiding an isolated narrow tail").
const LAST_START: usize = BANDS - 2;
/// Gate rows in a band: 114.
const BAND_ROWS: usize = GATE_ROWS / BANDS;
const _: () = assert!(GATE_ROWS.is_multiple_of(BANDS));

/// Which way the change sweeps across the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// From the right edge to the left: a page turned forward.
    Forward,
    /// From the left edge to the right: a page turned back.
    Backward,
}

/// The band gate row `row` is in, counted in scan order (gate row 0 first).
/// `row` past the panel gives the last band.
#[must_use]
pub fn scan_band(row: usize) -> usize {
    (row / BAND_ROWS).min(BANDS - 1)
}

/// The gate rows of band `band`, in scan order.
#[must_use]
pub fn band_rows(band: usize) -> Range<usize> {
    let start = band.min(BANDS) * BAND_ROWS;
    start..(start + BAND_ROWS).min(GATE_ROWS)
}

/// The tick band `band` (in scan order) starts on: the band at the edge the
/// sweep starts from first.
#[must_use]
pub fn start_tick(band: usize, sweep: Sweep) -> usize {
    let order = match sweep {
        Sweep::Forward => band,
        Sweep::Backward => BANDS - 1 - band.min(BANDS - 1),
    };
    order.min(LAST_START) * STEP_TICKS
}

/// Ticks for an update of `phases` phases: the last band's start plus every
/// phase. None for no phases.
#[must_use]
pub const fn ticks(phases: usize) -> usize {
    if phases == 0 { 0 } else { phases + LAST_START * STEP_TICKS }
}

/// The tick on which every band runs a phase, if any does: the last band's
/// start. Its frame rebuilds the most tables, so the period between ticks
/// is timed on it.
#[must_use]
pub const fn busiest_tick(phases: usize) -> usize {
    let last = LAST_START * STEP_TICKS;
    if phases == 0 { 0 } else if last < phases { last } else { phases - 1 }
}

/// Each band's phase on one tick, in scan order; `None`: its rows are
/// no-ops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan([Option<usize>; BANDS]);

impl Plan {
    /// The phases of tick `tick` of an update of `phases` phases.
    #[must_use]
    pub fn at(tick: usize, phases: usize, sweep: Sweep) -> Self {
        Self(core::array::from_fn(|band| tick.checked_sub(start_tick(band, sweep)).filter(|&p| p < phases)))
    }

    /// Band `band`'s phase (in scan order).
    #[must_use]
    pub fn phase(&self, band: usize) -> Option<usize> {
        self.0.get(band).copied().flatten()
    }

    /// Whether the frames of `self` and `other` are the same for the rows
    /// `rows`: every band there runs an equal phase of `waveform`, or none.
    /// Then a tick can scan the frame again without rebuilding it.
    #[must_use]
    pub fn same_frame(&self, other: &Plan, waveform: &[Phase], rows: Range<usize>) -> bool {
        let Some(last) = rows.end.checked_sub(1) else { return true };
        (scan_band(rows.start)..=scan_band(last)).all(|band| {
            let phase = |plan: &Plan| plan.phase(band).and_then(|p| waveform.get(p));
            phase(self) == phase(other)
        })
    }
}

/// Builds the frames of a ripple update, row by row, keeping track of the
/// phase the lookup table holds.
pub struct Ripple<'w> {
    waveform: &'w [Phase],
    skip: Skip,
    /// The phase of `waveform` whose table the `PairTable` holds.
    built: Option<usize>,
    /// Tables built so far, for the update's log line.
    builds: u32,
}

impl<'w> Ripple<'w> {
    /// For an update through `waveform`, pixels left alone as `skip` says.
    /// The `PairTable` holds no phase yet.
    #[must_use]
    pub fn new(waveform: &'w [Phase], skip: Skip) -> Self {
        Self { waveform, skip, built: None, builds: 0 }
    }

    /// Ticks the update takes.
    #[must_use]
    pub fn ticks(&self) -> usize {
        ticks(self.waveform.len())
    }

    /// The tick on which every band runs (see `busiest_tick`).
    #[must_use]
    pub fn busiest_tick(&self) -> usize {
        busiest_tick(self.waveform.len())
    }

    /// The plan of tick `tick`.
    #[must_use]
    pub fn plan(&self, tick: usize, sweep: Sweep) -> Plan {
        Plan::at(tick, self.waveform.len(), sweep)
    }

    /// Whether ticks `a` and `b` send the same frame for `rows`.
    #[must_use]
    pub fn same_frame(&self, a: &Plan, b: &Plan, rows: Range<usize>) -> bool {
        a.same_frame(b, self.waveform, rows)
    }

    /// `PairTable` builds so far.
    #[must_use]
    pub fn builds(&self) -> u32 {
        self.builds
    }

    /// Writes gate row `row` of the frame for `plan` into `dst`, as
    /// `Gray::phase_row` does for one phase (same arguments), or no-ops when
    /// its band runs no phase. Builds `pairs` first if the row's phase isn't
    /// the one it holds: call it for a frame's rows in scan order, so that
    /// happens once per band.
    #[expect(clippy::too_many_arguments, reason = "phase_row's arguments and the plan; a struct for them would be built per row")]
    pub fn row(&mut self, plan: &Plan, old: &Gray, new: &Gray, pairs: &mut PairTable, active: &Active, first: usize, row: usize, dst: &mut FrameRow) {
        let Some((p, phase)) = plan.phase(scan_band(row)).and_then(|p| Some((p, self.waveform.get(p)?))) else {
            dst.fill(u32::from_ne_bytes([NOOP; 4]));
            return;
        };
        if self.built != Some(p) {
            // An equal phase elsewhere in the table needs no build.
            if self.built.and_then(|b| self.waveform.get(b)) != Some(phase) {
                pairs.build(phase, self.skip);
                self.builds = self.builds.saturating_add(1);
            }
            self.built = Some(p);
        }
        old.phase_row(new, pairs, active, first, row, dst);
    }
}

#[cfg(test)]
mod tests;
