//! The PCF8563 RTC's registers as a time, and back. Written from NXP's
//! data sheet (PCF8563, section 8). No hardware here: the firmware moves the
//! bytes (`fw/src/rtc.rs`), and the host runs the tests.

use super::{DateTime, YEARS};
use crate::stats::Timestamp;

#[cfg(test)]
mod tests;

/// `Control_status_1`, where a read starts: the clock's STOP and test bits.
pub const CONTROL_1: u8 = 0x00;
/// Clock running, normal mode, power-on reset override off.
pub const CONTROL_1_RUN: u8 = 0;
/// `VL_seconds`, the first of the seven time registers.
const TIME: u8 = 0x02;

/// The registers a read takes in one go, from `CONTROL_1` to `Years`: the
/// chip holds the time still during an access, so the fields fit together
/// (8.5).
pub const READ_BYTES: usize = 9;

/// `CONTROL_1`: test mode, or the clock stopped. The time isn't running.
const TEST1_OR_STOP: u8 = 0x80 | 0x20;
/// `VL_seconds` bit 7: the supply dropped too low, or the oscillator
/// stopped, since the time was set. Only a write clears it.
const VL: u8 = 0x80;
/// `Century_months` bit 7 toggles when the years pass 99. Kinda writes 0
/// for the 2000s.
const CENTURY: u8 = 0x80;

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
pub fn encode(at: Timestamp) -> Option<[u8; 8]> {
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
