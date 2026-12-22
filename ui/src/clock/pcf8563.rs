//! The PCF8563 RTC's registers as a time, and back. Written from NXP's
//! data sheet (PCF8563, section 8). No hardware here: the firmware moves the
//! bytes (`fw/src/rtc.rs`), and the host runs the tests, with a chip whose
//! bus fails.

use super::{DateTime, YEARS};
use crate::stats::Timestamp;

#[cfg(test)]
mod tests;

/// `Control_status_1`, where a read starts: the clock's STOP and test bits.
pub const CONTROL_1: u8 = 0x00;
/// Clock running, normal mode, power-on reset override off.
const RUN: u8 = 0;
/// The clock stopped.
const STOP: u8 = 0x20;
/// `VL_seconds`, the first of the seven time registers.
const TIME: u8 = 0x02;

/// The registers a read takes in one go, from `CONTROL_1` to `Years`: the
/// chip holds the time still during an access, so the fields fit together
/// (8.5).
pub const READ_BYTES: usize = 9;

/// `CONTROL_1`: test mode, or the clock stopped. The time isn't running.
const TEST1_OR_STOP: u8 = 0x80 | STOP;
/// `VL_seconds` bit 7: the supply dropped too low, or the oscillator
/// stopped, since the time was set. Only a write clears it.
const VL: u8 = 0x80;
/// `Century_months` bit 7 toggles when the years pass 99. Kinda writes 0
/// for the 2000s.
const CENTURY: u8 = 0x80;

/// The chip on its bus.
pub trait Chip {
    type Error;

    /// Sends `bytes`, a register's address and what goes in from there on,
    /// in one access.
    fn write(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;

    /// Reads the registers from `CONTROL_1` on, in one access.
    fn read(&mut self) -> Result<[u8; READ_BYTES], Self::Error>;
}

/// Why the time wasn't set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetError<E> {
    Bus(E),
    /// The chip can't hold this time.
    OutOfRange,
    /// The chip took the writes but reads back this.
    NotKept(Option<Timestamp>),
}

/// Sets the time and reads it back: `Ok` means the chip holds it and runs.
///
/// The clock is stopped first and runs again last. A write cut short in
/// between leaves STOP set, which reads as unset, never as a mix of the old
/// and the new time that looks right. STOP also holds the divider at 0, so
/// the first second starts as the clock is let go (8.10).
///
/// # Errors
///
/// The clock may be left unset. It holds the new time only if the reading
/// back is what failed.
pub fn set<C: Chip>(chip: &mut C, at: Timestamp) -> Result<(), SetError<C::Error>> {
    let time = encode(at).ok_or(SetError::OutOfRange)?;
    for bytes in [[CONTROL_1, STOP].as_slice(), &time, &[CONTROL_1, RUN]] {
        chip.write(bytes).map_err(SetError::Bus)?;
    }
    // A second try, so one bad read doesn't report a time that is set as not set.
    let registers = chip.read().or_else(|_| chip.read()).map_err(SetError::Bus)?;
    let kept = decode(&registers);
    // The second may turn between the write and the read.
    if kept.is_some_and(|kept| kept.0.checked_sub(at.0).is_some_and(|passed| passed <= 1)) { Ok(()) } else { Err(SetError::NotKept(kept)) }
}

/// The time in the registers from `CONTROL_1` on. `None` if the chip says it
/// can't be trusted, it isn't running, or it's no date in 2000 to 2099.
#[must_use]
pub fn decode(registers: &[u8; READ_BYTES]) -> Option<Timestamp> {
    let &[control_1, _control_2, seconds, minutes, hours, days, _weekdays, months, years] = registers;
    if control_1 & TEST1_OR_STOP != 0 || seconds & VL != 0 || months & CENTURY != 0 {
        return None;
    }
    // The masks drop bits the data sheet leaves undefined.
    let date = DateTime::new(
        YEARS.start() + u16::from(from_bcd(years)?),
        from_bcd(months & 0x1F)?,
        from_bcd(days & 0x3F)?,
        from_bcd(hours & 0x3F)?,
        from_bcd(minutes & 0x7F)?,
        from_bcd(seconds & 0x7F)?,
    )?;
    Some(date.timestamp())
}

/// The write that sets the time: the first register's address, then all
/// seven in one go, or the chip may count on between two of them (8.5). VL
/// is written as 0. `None` for a time after 2099.
#[must_use]
fn encode(at: Timestamp) -> Option<[u8; 8]> {
    let date = DateTime::from_timestamp(at)?;
    // In 0..=99: a year of `YEARS` less its first.
    let year = u8::try_from(date.year - YEARS.start()).ok()?;
    Some([
        TIME,
        to_bcd(date.second),
        to_bcd(date.minute),
        to_bcd(date.hour),
        to_bcd(date.day),
        // Sunday is 0 (table 14).
        date.weekday(),
        to_bcd(date.month),
        to_bcd(year),
    ])
}

/// `None` if a digit is above 9.
fn from_bcd(byte: u8) -> Option<u8> {
    let (tens, ones) = (byte >> 4, byte & 0x0F);
    (tens < 10 && ones < 10).then_some(tens * 10 + ones)
}

/// `value` is at most 99.
const fn to_bcd(value: u8) -> u8 {
    ((value / 10) << 4) | (value % 10)
}
