//! Which waveform an update drives, over which gate rows, chunks and
//! phases. The firmware runs it before every update, and the simulator runs
//! the same code to log each update's panel time, so the two can't drift.

use core::ops::Range;

use crate::{
    GATE_ROWS,
    image::{self, CHUNKS, Gray, Skip},
    schedule::PHASE_FLOOR_US,
    waveform::{self, Phase},
};

/// How an update drives the panel. Every update drives every pixel of its
/// region, as `CrossPoint` does on this panel: driving only the changed ones
/// leaves traces of earlier pages (DU and the trimmed `GC16` on changed
/// pixels left ghosts, a gradient of blacks and halos). New screens and
/// taps use `ALIGNED`, a cut-down copy of the trimmed `GC16`: with
/// anti-aliased text, the trimmed `GC16` starts at phase 0 or 1 on gray edge
/// pixels and takes 35 phases, `ALIGNED` starts at 12. Page turns use
/// `STRONG_BLACK` or `REDRIVE_BLACK` (see `TurnTable`), built on `ALIGNED`
/// and as long on a page. The periodic full `GC16` clears what their weaker
/// erase leaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drive {
    /// Clear to white, then GC16 from white: the first update after boot.
    Full,
    /// GC16 on every pixel: the cleanest update, with a full flash.
    Gc16,
    /// Trimmed GC16 on every pixel: the lock screen. Its full erase drive
    /// suits a big change that then stays up for hours.
    Fast,
    /// `waveform::TAP` (`ALIGNED`) on every pixel of the changed region,
    /// from the first phase a pixel there needs: taps and overlays. Phases
    /// 16 to 35 for a change from black to white, 21 to 35 for white to
    /// black only, 12 to 35 once a gray edge pixel changes (the earliest:
    /// from a gray, or to level 13), as when anti-aliased text inverts,
    /// appears or goes (the trimmed GC16 needed phase 1 or 8 there).
    Tap,
    /// `waveform::ALIGNED` on every pixel, from the first phase a pixel
    /// needs to the last: a new screen.
    Aligned,
    /// `waveform::STRONG_BLACK` on every pixel: a reader page turn with
    /// `TurnTable::Standard`. A page of anti-aliased text scans the
    /// same phases as with `Aligned`.
    StrongBlack,
    /// `waveform::REDRIVE_BLACK` on every pixel, over the phases of
    /// `StrongBlack`: a reader page turn with
    /// `TurnTable::RedriveBlack`.
    RedriveBlack,
}

impl Drive {
    /// Screen changes since the last full GC16 after this drive, from
    /// `before`. New screens (`Aligned`), page turns (`StrongBlack`,
    /// `RedriveBlack`) and the lock screen (`Fast`) count; taps don't.
    #[must_use]
    pub fn since_full(self, before: u32) -> u32 {
        match self {
            Drive::Full | Drive::Gc16 => 0,
            Drive::Fast | Drive::Aligned | Drive::StrongBlack | Drive::RedriveBlack => before.saturating_add(1),
            Drive::Tap => before,
        }
    }

    /// The table this drive runs and the pixels it leaves alone.
    #[must_use]
    pub fn waveform(self) -> (&'static [Phase], Skip) {
        match self {
            // The panel is white after the clear: no need to flash white again.
            Drive::Full => (&waveform::GC16, Skip::White),
            Drive::Gc16 => (&waveform::GC16, Skip::Nothing),
            Drive::Fast => (&waveform::GC16_FAST, Skip::Nothing),
            Drive::Tap => (waveform::TAP, Skip::Nothing),
            Drive::Aligned => (&waveform::ALIGNED, Skip::Nothing),
            Drive::StrongBlack => (&waveform::STRONG_BLACK, Skip::Nothing),
            Drive::RedriveBlack => (&waveform::REDRIVE_BLACK, Skip::Nothing),
        }
    }
}

/// The table a page turn drives with, the user's choice ("Page turns" in the
/// Display settings). New screens and taps always use `ALIGNED`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TurnTable {
    /// `waveform::STRONG_BLACK`: no flicker, but specks build up in black
    /// strokes until the next full GC16 (on the panel, by eye).
    Standard,
    /// `waveform::REDRIVE_BLACK`: no specks seen, but the letters flicker as
    /// the page turns (on the panel, by eye).
    RedriveBlack,
}

/// How the UI asks for a change to be shown: `kinda_ui::Refresh` on the
/// panel's side (this crate can't depend on the UI's). The caller maps one
/// to the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// Part of the screen: taps, overlays opening and closing.
    Partial,
    /// A different screen.
    Screen,
    /// A reader page turn, and the table to drive it with.
    Turn(TurnTable),
}

/// No-op phases a page drive (`Fast`, `Aligned`, `StrongBlack`, `RedriveBlack`) scans before the first
/// phase that drives a pixel. Each costs one phase period, 12 ms at the floor. A
/// guess from the page turn plan, with no datasheet reason behind it: taps
/// start at the first driven phase and look right. Set it to 0 once a
/// device test shows the first driven phase lands the same.
pub const PAGE_LEAD_PHASES: usize = 1;

/// One update: the drive, and the gate rows and 16-pixel chunks it drives.
/// Pixels outside them are the same in both images. Only `Drives::plan` and
/// `Update::whole` make one, so the rows stay inside `0..GATE_ROWS` and the
/// chunks inside `0..CHUNKS`: the firmware slices its frame by them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Update {
    drive: Drive,
    rows: Range<usize>,
    chunks: Range<usize>,
}

impl Update {
    /// `drive` over the whole panel.
    #[must_use]
    pub const fn whole(drive: Drive) -> Self {
        Self { drive, rows: 0..GATE_ROWS, chunks: 0..CHUNKS }
    }

    #[must_use]
    pub const fn drive(&self) -> Drive {
        self.drive
    }

    /// The gate rows it drives.
    #[must_use]
    pub fn rows(&self) -> Range<usize> {
        self.rows.clone()
    }

    /// The 16-pixel chunks of each row it drives.
    #[must_use]
    pub fn chunks(&self) -> Range<usize> {
        self.chunks.clone()
    }

    /// The drive, rows and chunks, for a caller that takes it apart.
    #[must_use]
    pub fn into_parts(self) -> (Drive, Range<usize>, Range<usize>) {
        (self.drive, self.rows, self.chunks)
    }

    /// The phases of `self.drive`'s waveform this update scans, from
    /// `shown` to `next`. The phases before them leave each pixel of the
    /// region alone, and so do those after them for the page drives
    /// (`Fast`, `Aligned`, `StrongBlack`, `RedriveBlack`), which also scan `PAGE_LEAD_PHASES` no-op phases
    /// first. A tap starts at the first phase a pixel in its region needs.
    /// Empty when no phase drives any pixel of the region.
    ///
    /// Separate from `Drives::plan` so the firmware runs it inside the
    /// update, where its time counts in the update's log line.
    #[must_use]
    pub fn phases(&self, shown: &Gray, next: &Gray) -> Range<usize> {
        let (table, _) = self.drive.waveform();
        let (rows, chunks) = (self.rows.clone(), self.chunks.clone());
        match self.drive {
            Drive::Tap => image::first_phase(table, shown, next, rows, chunks)..table.len(),
            Drive::Fast | Drive::Aligned | Drive::StrongBlack | Drive::RedriveBlack => image::driven_phases(table, shown, next, rows, chunks, PAGE_LEAD_PHASES),
            Drive::Full | Drive::Gc16 => 0..table.len(),
        }
    }
}

/// The least time `phases` phases drive the panel (µs): each lasts at least
/// `PHASE_FLOOR_US`. On the device a frame that isn't ready in time stretches
/// its phase, and power-up, the clear before `Full` and the last no-op scan
/// add more, so the real update is longer.
#[must_use]
pub fn min_drive_us(phases: usize) -> u64 {
    u64::try_from(phases).unwrap_or(u64::MAX).saturating_mul(u64::from(PHASE_FLOOR_US))
}

/// What the next update's drive depends on from the ones before: whether
/// the panel has been cleared since boot, and the screen changes since the
/// last full GC16.
#[derive(Clone, Copy, Debug)]
pub struct Drives {
    first: bool,
    since_full: u32,
}

impl Default for Drives {
    fn default() -> Self {
        Self::new()
    }
}

impl Drives {
    /// Right after boot: the first update clears the panel.
    #[must_use]
    pub const fn new() -> Self {
        Self { first: true, since_full: 0 }
    }

    /// Screen changes since the last full GC16, for `full_due`.
    #[must_use]
    pub const fn since_full(&self) -> u32 {
        self.since_full
    }

    /// How to show `next` over `shown` for a UI `change`, or `None` when
    /// the images are the same. `full_due` says, from the screen changes
    /// since the last full GC16, whether this screen change gets one
    /// (`Display::full_due` in the UI). The first update clears the panel;
    /// taps and overlays drive only their region, which may hold gray text:
    /// `waveform::TAP` draws it.
    #[must_use]
    pub fn plan(&self, shown: &Gray, next: &Gray, change: Change, full_due: impl Fn(u32) -> bool) -> Option<Update> {
        let changed = shown.changed_rows(next);
        match (change, changed) {
            _ if self.first => Some(Update::whole(Drive::Full)),
            (_, None) => None,
            (Change::Screen | Change::Turn(_), Some(_)) if full_due(self.since_full) => Some(Update::whole(Drive::Gc16)),
            (Change::Turn(TurnTable::Standard), Some(_)) => Some(Update::whole(Drive::StrongBlack)),
            (Change::Turn(TurnTable::RedriveBlack), Some(_)) => Some(Update::whole(Drive::RedriveBlack)),
            (Change::Screen, Some(_)) => Some(Update::whole(Drive::Aligned)),
            (Change::Partial, Some(rows)) => {
                // Only taps look for the changed chunks: a page turn would read the whole page again.
                let chunks = shown.changed_chunks(next, rows.clone());
                let (rows, chunks) = image::tap_region(rows, chunks);
                Some(Update { drive: Drive::Tap, rows, chunks })
            }
        }
    }

    /// Records that the panel now shows an update driven with `drive`. An
    /// update that didn't show (the panel failed to power) isn't recorded,
    /// so the next one clears the panel again if this was the first.
    pub fn shown(&mut self, drive: Drive) {
        self.first = false;
        self.since_full = drive.since_full(self.since_full);
    }
}

#[cfg(test)]
mod tests;
