//! The battery as the UI sees it: what the strip shows, and when to warn.
//!
//! Rules from the design (`19-low-battery.html`, `19-charging.html`): at 5%
//! a dialog says to charge soon; plugging in shows a short "Charging" toast;
//! at 2% the firmware saves and sleeps (it checks the voltage too).

pub use crate::statusbar::Battery;

use crate::gfx::Icon;

/// At or below this, unplugged, the low battery dialog shows once.
pub const LOW: u8 = 5;
/// The warning shows again only after the battery climbed past this, so a
/// reading that wobbles between 5 and 6% doesn't warn twice.
const REARM: u8 = 10;

/// What a new reading asks the UI to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The low battery dialog, at this percent.
    Low(u8),
    /// The charging toast, at this percent.
    Charging(u8),
}

/// The last reading and whether the low warning was shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Monitor {
    battery: Option<Battery>,
    warned: bool,
}

impl Monitor {
    pub fn battery(&self) -> Option<Battery> {
        self.battery
    }

    /// Takes a new reading (`None`: the gauge didn't answer, keep the last
    /// one). Returns whether what the strip shows changed, and what to tell
    /// the user.
    pub fn update(&mut self, reading: Option<Battery>) -> (bool, Option<Notice>) {
        let Some(new) = reading else { return (false, None) };
        let old = self.battery.replace(new);
        let changed = old != Some(new);
        if new.charging || new.percent > REARM {
            self.warned = false;
        }
        let notice = if new.charging && old.is_some_and(|o| !o.charging) {
            Some(Notice::Charging(new.percent))
        } else if !new.charging && new.percent <= LOW && !self.warned {
            self.warned = true;
            Some(Notice::Low(new.percent))
        } else {
            None
        };
        (changed, notice)
    }
}

/// The icon for `battery`: one charge bar for each quarter begun, and none
/// when it's low. A battery that can't be read looks full.
pub fn icon(battery: Option<Battery>) -> Icon {
    match battery {
        Some(b) if b.charging => Icon::BatteryCharging,
        Some(b) if b.percent <= LOW => Icon::BatteryLow,
        Some(b) if b.percent <= 25 => Icon::Battery1,
        Some(b) if b.percent <= 50 => Icon::Battery2,
        Some(b) if b.percent <= 75 => Icon::Battery3,
        Some(_) | None => Icon::Battery,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(percent: u8, charging: bool) -> Option<Battery> {
        Some(Battery { percent, charging })
    }

    #[test]
    fn warns_once_at_five_percent_until_it_climbs_back() {
        let mut m = Monitor::default();
        assert_eq!(m.update(at(6, false)), (true, None));
        assert_eq!(m.update(at(5, false)), (true, Some(Notice::Low(5))));
        assert_eq!(m.update(at(4, false)).1, None);
        assert_eq!(m.update(at(6, false)).1, None);
        assert_eq!(m.update(at(5, false)).1, None, "a wobble doesn't warn again");
        assert_eq!(m.update(at(11, false)).1, None);
        assert_eq!(m.update(at(5, false)).1, Some(Notice::Low(5)), "rearmed after climbing past 10%");
    }

    #[test]
    fn plugging_in_says_charging_and_rearms_the_warning() {
        let mut m = Monitor::default();
        assert_eq!(m.update(at(4, false)).1, Some(Notice::Low(4)));
        assert_eq!(m.update(at(4, true)).1, Some(Notice::Charging(4)));
        assert_eq!(m.update(at(5, true)).1, None, "still charging: no second toast");
        assert_eq!(m.update(at(5, false)).1, Some(Notice::Low(5)));
    }

    #[test]
    fn the_first_reading_while_charging_shows_no_toast() {
        let mut m = Monitor::default();
        assert_eq!(m.update(at(64, true)), (true, None));
    }

    #[test]
    fn a_failed_read_keeps_the_last_reading() {
        let mut m = Monitor::default();
        m.update(at(50, false));
        assert_eq!(m.update(None), (false, None));
        assert_eq!(m.battery(), at(50, false));
        assert_eq!(m.update(at(50, false)), (false, None));
    }

    #[test]
    fn icons_follow_the_state() {
        assert_eq!(icon(None), Icon::Battery);
        assert_eq!(icon(at(80, false)), Icon::Battery);
        for (percent, expected) in [
            (0, Icon::BatteryLow),
            (5, Icon::BatteryLow),
            (6, Icon::Battery1),
            (25, Icon::Battery1),
            (26, Icon::Battery2),
            (50, Icon::Battery2),
            (51, Icon::Battery3),
            (75, Icon::Battery3),
            (76, Icon::Battery),
            (100, Icon::Battery),
        ] {
            assert_eq!(icon(at(percent, false)), expected, "{percent}%");
        }
        assert_eq!(icon(at(5, true)), Icon::BatteryCharging);
    }
}
