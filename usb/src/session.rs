//! The states of one USB drive session, from what the USB bus, the charger
//! and the commands say.

use crate::transport::Outcome;

/// Something that happened to the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The PC set the device up, or took that back.
    Configured(bool),
    /// The bus went quiet, or woke: the PC sleeps, the cable is out, or the
    /// PC switched the port off.
    Suspended(bool),
    /// The charger says whether USB power is in.
    Power(bool),
    /// A command ran.
    Command(Outcome),
}

/// Why the drive is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The PC ejected the disk.
    Ejected,
    /// The cable was pulled without that.
    Unplugged,
    /// The card was taken out.
    CardGone,
}

/// One session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    connected: bool,
    suspended: bool,
    /// The last thing the charger said since the PC set the device up.
    power: Option<bool>,
    /// The PC stopped the disk and hasn't used it since.
    stopped: bool,
    end: Option<End>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub const fn new() -> Self {
        Self { connected: false, suspended: false, power: None, stopped: false, end: None }
    }

    /// Whether a PC has the drive. Stays so to the end: a PC may reset the
    /// device and set it up again at any time.
    pub fn connected(&self) -> bool {
        self.connected
    }

    /// Why the drive is over, once it is.
    pub fn end(&self) -> Option<End> {
        self.end
    }

    /// Takes in `event`. The first end counts.
    pub fn note(&mut self, event: Event) {
        match event {
            Event::Configured(true) => {
                self.connected = true;
                self.suspended = false;
                self.stopped = false;
                // A PC is there, whatever the charger said a second ago.
                self.power = None;
            }
            Event::Configured(false) => {}
            Event::Suspended(suspended) => self.suspended = suspended,
            Event::Power(power) => self.power = Some(power),
            Event::Command(Outcome::Served) => {}
            Event::Command(Outcome::Used) => self.stopped = false,
            Event::Command(Outcome::Stopped) => self.stopped = true,
            Event::Command(Outcome::Ejected) => self.finish(End::Ejected),
            Event::Command(Outcome::CardGone) => self.finish(End::CardGone),
        }
        // The USB controller can't see the cable: it only sees a quiet bus,
        // which a sleeping PC gives too. So the charger has to agree.
        if self.connected && self.suspended {
            if self.stopped {
                // "Safely remove" in Linux file managers (udisks): the PC
                // stops the disk without an eject and switches the port off.
                self.finish(End::Ejected);
            } else if self.power == Some(false) {
                self.finish(End::Unplugged);
            }
        }
    }

    fn finish(&mut self, end: End) {
        self.end.get_or_insert(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(events: &[Event]) -> (bool, Option<End>) {
        let mut s = Session::default();
        events.iter().for_each(|&e| s.note(e));
        (s.connected(), s.end())
    }

    const UP: Event = Event::Configured(true);
    const QUIET: Event = Event::Suspended(true);
    const NO_POWER: Event = Event::Power(false);

    #[test]
    fn it_waits_until_a_pc_sets_it_up() {
        assert_eq!(after(&[]), (false, None));
        // No cable yet: the bus is quiet and there's no power.
        assert_eq!(after(&[QUIET, NO_POWER]), (false, None));
        assert_eq!(after(&[NO_POWER, Event::Configured(false), UP]), (true, None));
    }

    #[test]
    fn a_pulled_cable_needs_both_signs() {
        assert_eq!(after(&[UP, QUIET]), (true, None), "the PC sleeps");
        assert_eq!(after(&[UP, NO_POWER]), (true, None), "a charger misread while the PC talks");
        assert_eq!(after(&[UP, QUIET, NO_POWER]), (true, Some(End::Unplugged)));
        assert_eq!(after(&[UP, NO_POWER, QUIET]), (true, Some(End::Unplugged)));
        assert_eq!(after(&[UP, QUIET, Event::Suspended(false), NO_POWER]), (true, None));
        assert_eq!(after(&[UP, QUIET, Event::Power(true)]), (true, None));
    }

    #[test]
    fn a_charger_reading_from_before_the_plug_doesnt_count() {
        assert_eq!(after(&[NO_POWER, UP, QUIET]), (true, None));
    }

    #[test]
    fn ejecting_ends_it() {
        assert_eq!(after(&[UP, Event::Command(Outcome::Ejected)]), (true, Some(End::Ejected)));
        assert_eq!(after(&[UP, Event::Command(Outcome::Ejected), QUIET, NO_POWER]), (true, Some(End::Ejected)), "the first end counts");
    }

    #[test]
    fn stopping_ends_it_once_the_port_goes_quiet() {
        let stop = Event::Command(Outcome::Stopped);
        assert_eq!(after(&[UP, stop]), (true, None));
        assert_eq!(after(&[UP, stop, QUIET]), (true, Some(End::Ejected)));
        assert_eq!(after(&[UP, stop, Event::Command(Outcome::Used), QUIET]), (true, None), "the PC uses it again");
        assert_eq!(after(&[UP, stop, UP, QUIET]), (true, None));
    }

    #[test]
    fn a_lost_card_ends_it() {
        assert_eq!(after(&[UP, Event::Command(Outcome::Used), Event::Command(Outcome::Served)]), (true, None));
        assert_eq!(after(&[UP, Event::Command(Outcome::CardGone)]), (true, Some(End::CardGone)));
    }

    #[test]
    fn a_reset_keeps_it_connected() {
        assert_eq!(after(&[UP, Event::Configured(false), UP]), (true, None));
    }
}
