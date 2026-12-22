//! The clock: the PCF8563 RTC (0x51), which holds local time. What its
//! registers mean and the order they're written in are in
//! `kinda_ui::clock::pcf8563`, with host tests; this only moves the bytes.

use esp_hal::i2c::master::Error as I2cError;
use kinda_ui::{
    clock::pcf8563::{self, CONTROL_1, Chip, READ_BYTES, SetError},
    stats::Timestamp,
};

use crate::board::Bus;

const RTC: u8 = 0x51;

struct OnBus<'a>(&'a mut Bus);

impl Chip for OnBus<'_> {
    type Error = I2cError;

    fn write(&mut self, bytes: &[u8]) -> Result<(), I2cError> {
        self.0.write(RTC, bytes)
    }

    fn read(&mut self) -> Result<[u8; READ_BYTES], I2cError> {
        let mut registers = [0u8; READ_BYTES];
        self.0.write_read(RTC, &[CONTROL_1], &mut registers)?;
        Ok(registers)
    }
}

/// The time, `None` while the clock isn't set or lost power. 12 bytes on
/// the bus with the addresses, about 0.3 ms at 400 kHz.
pub fn read(bus: &mut Bus) -> Result<Option<Timestamp>, I2cError> {
    Ok(pcf8563::decode(&OnBus(bus).read()?))
}

/// Sets the time and reads it back (`pcf8563::set`). 27 bytes on the bus,
/// about 0.7 ms.
pub fn write(bus: &mut Bus, at: Timestamp) -> Result<(), SetError<I2cError>> {
    pcf8563::set(&mut OnBus(bus), at)
}
