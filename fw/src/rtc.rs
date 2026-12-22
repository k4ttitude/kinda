//! The clock: the PCF8563 RTC (0x51), which holds local time. What its
//! registers mean is in `kinda_ui::clock::pcf8563`, with host tests; this
//! only moves the bytes.

use esp_hal::i2c::master::Error as I2cError;
use kinda_ui::{
    clock::pcf8563::{self, CONTROL_1, CONTROL_1_RUN, READ_BYTES},
    stats::Timestamp,
};

use crate::board::Bus;

const RTC: u8 = 0x51;

/// Why the time wasn't set.
#[derive(Clone, Copy, Debug)]
#[expect(dead_code, reason = "the fields are for the log, through Debug")]
pub enum Error {
    Bus(I2cError),
    /// The chip can't hold this time.
    OutOfRange(Timestamp),
    /// The chip took the write but reads back this.
    NotKept(Option<Timestamp>),
}

impl From<I2cError> for Error {
    fn from(e: I2cError) -> Self {
        Error::Bus(e)
    }
}

/// The time, `None` while the clock isn't set or lost power. 11 bytes on
/// the bus with the addresses, about 0.3 ms at 400 kHz.
pub fn read(bus: &mut Bus) -> Result<Option<Timestamp>, I2cError> {
    let mut registers = [0u8; READ_BYTES];
    bus.write_read(RTC, &[CONTROL_1], &mut registers)?;
    Ok(pcf8563::decode(&registers))
}

/// Sets the time, starting the clock if it was stopped, and reads it back:
/// `Ok` means the chip holds it. About 0.7 ms on the bus.
pub fn write(bus: &mut Bus, at: Timestamp) -> Result<(), Error> {
    let time = pcf8563::encode(at).ok_or(Error::OutOfRange(at))?;
    bus.write(RTC, &[CONTROL_1, CONTROL_1_RUN])?;
    bus.write(RTC, &time)?;
    let kept = read(bus)?;
    // The second may turn between the write and the read.
    if kept.is_some_and(|kept| kept.0.checked_sub(at.0).is_some_and(|passed| passed <= 1)) { Ok(()) } else { Err(Error::NotKept(kept)) }
}
