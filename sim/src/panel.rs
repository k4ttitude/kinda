//! The panel's update time, modeled with the firmware's own drive choice
//! (`kinda_panel::drive`): each update's drive, phases and the least time
//! they take. A lower bound: every phase lasts at least
//! `schedule::PHASE_FLOOR_US`, but on the device a frame that isn't built in
//! time stretches its phase, and power-up, the clear before the first update
//! and the last no-op scan add more. The host's own draw time says nothing
//! about the device's, so it isn't counted.

use std::{fmt, ops::Range};

use kinda_panel::{
    drive::{self, Change, Drive, Drives, TurnTable, Update},
    image::Gray,
};
use kinda_ui::{Refresh, device};

use crate::framebuffer::Framebuffer;

/// What the panel shows and what the firmware would drive next.
pub struct Panel {
    shown: Gray,
    next: Gray,
    drives: Drives,
}

/// One modeled update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modeled {
    pub drive: Drive,
    pub phases: Range<usize>,
    /// The least time the phases take (µs).
    pub min_us: u64,
}

impl fmt::Display for Modeled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { drive, phases, min_us } = self;
        let clear = match drive {
            Drive::Full => ", plus the clear",
            Drive::Gc16 | Drive::Fast | Drive::Tap | Drive::Aligned | Drive::StrongBlack | Drive::RedriveBlack => "",
        };
        write!(f, "update: {drive:?}, phases {phases:?} ({}) >= {} ms (lower bound{clear})", phases.len(), min_us / 1000)
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    /// The panel at boot: the first update clears it.
    pub fn new() -> Self {
        Self { shown: Gray::new(), next: Gray::new(), drives: Drives::new() }
    }

    /// Shows `fb`, drawn for the UI's `refresh`, as the firmware's UI loop
    /// would. `full_due` is `Display::full_due` from the UI's settings.
    /// `turns` is the table for page turns. `None` when the panel already
    /// shows it.
    pub fn update(&mut self, fb: &Framebuffer, refresh: Refresh, turns: TurnTable, full_due: impl Fn(u32) -> bool) -> Option<Modeled> {
        let change = match refresh {
            Refresh::Partial => Change::Partial,
            Refresh::Screen => Change::Screen,
            Refresh::Turn => Change::Turn(turns),
        };
        fb.draw_panel(&mut self.next);
        let update = self.drives.plan(&self.shown, &self.next, change, full_due)?;
        let modeled = self.drive(&update);
        self.drives.shown(modeled.drive);
        Some(modeled)
    }

    /// Shows `fb` with `update`, outside the UI loop's choice: the lock
    /// screen, which the firmware shows with `Update::whole(Drive::Fast)`.
    pub fn update_with(&mut self, fb: &Framebuffer, update: &Update) -> Modeled {
        fb.draw_panel(&mut self.next);
        self.drive(update)
    }

    fn drive(&mut self, update: &Update) -> Modeled {
        let phases = update.phases(&self.shown, &self.next);
        let drive = update.drive();
        self.shown.copy_rows(&self.next, update.rows());
        Modeled { drive, min_us: drive::min_drive_us(phases.len()), phases }
    }
}

/// The table page turns drive with, from the test row in the UI's Display
/// settings, as the firmware maps it.
pub const fn turns(display: device::Display) -> TurnTable {
    match display.turn_table {
        device::TurnTable::Aligned => TurnTable::Aligned,
        device::TurnTable::StrongBlack => TurnTable::StrongBlack,
        device::TurnTable::RedriveBlack => TurnTable::RedriveBlack,
    }
}

/// `, ` and the update for a log line, or nothing when there was none.
pub fn suffix(modeled: Option<&Modeled>) -> String {
    modeled.map_or_else(String::new, |m| format!(", {m}"))
}

#[cfg(test)]
mod tests {
    use embedded_graphics::{
        pixelcolor::Gray4,
        prelude::*,
        primitives::{PrimitiveStyle, Rectangle},
    };
    use kinda_panel::waveform;
    use kinda_ui::SCREEN_SIZE;

    use super::*;

    const ALIGNED: TurnTable = TurnTable::Aligned;

    fn rect(fb: &mut Framebuffer, x: i32, y: i32, w: u32, h: u32, luma: u8) {
        let Ok(()) = Rectangle::new(Point::new(x, y), Size::new(w, h)).into_styled(PrimitiveStyle::with_fill(Gray4::new(luma))).draw(fb);
    }

    #[test]
    fn updates_follow_the_firmware() {
        let never = |_| false;
        let mut panel = Panel::new();
        let mut fb = Framebuffer::new(SCREEN_SIZE);
        rect(&mut fb, 10, 10, 200, 100, 0);
        let first = panel.update(&fb, Refresh::Screen, ALIGNED, never).expect("the first update always drives");
        assert_eq!(first.drive, Drive::Full);
        assert_eq!(first.phases, 0..waveform::GC16.len());
        assert_eq!(first.min_us, 48 * 12_000);
        // The same image again: nothing to drive.
        assert_eq!(panel.update(&fb, Refresh::Screen, ALIGNED, never), None);
        // A tap turns black to white: from phase 16 to the tap table's end.
        rect(&mut fb, 10, 10, 50, 50, 15);
        let tap = panel.update(&fb, Refresh::Partial, ALIGNED, never).expect("changed");
        assert_eq!(tap.drive, Drive::Tap);
        assert_eq!(tap.phases, 16..waveform::TAP.len());
        assert_eq!(tap.to_string(), "update: Tap, phases 16..36 (20) >= 240 ms (lower bound)");
        // A page turn, and the lock screen.
        rect(&mut fb, 10, 10, 50, 50, 0);
        assert_eq!(panel.update(&fb, Refresh::Turn, ALIGNED, never).map(|m| m.drive), Some(Drive::Aligned));
        rect(&mut fb, 300, 300, 10, 10, 0);
        assert_eq!(panel.update(&fb, Refresh::Turn, ALIGNED, |_| true).map(|m| m.drive), Some(Drive::Gc16));
        // A turn that asks for the test table, over the same phases.
        rect(&mut fb, 10, 10, 50, 50, 15);
        let strong = panel.update(&fb, Refresh::Turn, TurnTable::StrongBlack, never).expect("changed");
        assert_eq!(strong.to_string(), "update: StrongBlack, phases 15..35 (20) >= 240 ms (lower bound)");
        rect(&mut fb, 10, 10, 50, 50, 0);
        // A new screen stays on `Aligned` whatever the turn table is.
        assert_eq!(panel.update(&fb, Refresh::Screen, TurnTable::StrongBlack, never).map(|m| m.drive), Some(Drive::Aligned));
        // The lock screen clears to white: from one lead phase before 16.
        let lock = Framebuffer::new(SCREEN_SIZE);
        let locked = panel.update_with(&lock, &Update::whole(Drive::Fast));
        assert_eq!((locked.drive, locked.phases.start), (Drive::Fast, 15));
    }

    #[test]
    fn turns_follow_the_test_setting() {
        let display = device::Display::default();
        assert_eq!(turns(display), TurnTable::Aligned);
        assert_eq!(turns(device::Display { turn_table: device::TurnTable::StrongBlack, ..display }), TurnTable::StrongBlack);
        assert_eq!(turns(device::Display { turn_table: device::TurnTable::RedriveBlack, ..display }), TurnTable::RedriveBlack);
    }

    #[test]
    fn suffix_is_empty_without_an_update() {
        assert_eq!(suffix(None), "");
        let m = Modeled { drive: Drive::Full, phases: 0..48, min_us: 576_000 };
        assert_eq!(suffix(Some(&m)), ", update: Full, phases 0..48 (48) >= 576 ms (lower bound, plus the clear)");
    }
}
