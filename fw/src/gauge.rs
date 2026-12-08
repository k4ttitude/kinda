//! The battery: the BQ27220 fuel gauge (0x55) and the CX25601N charger
//! (0x6B), read only. Registers follow freeink-sdk `BatteryMonitor.cpp` (MIT),
//! which measured the charger's on this board.

use esp_hal::i2c::master::Error as I2cError;

use crate::board::Bus;

const GAUGE: u8 = 0x55;
const CHARGER: u8 = 0x6B;

// BQ27220 standard commands, little-endian words.
const VOLTAGE: u8 = 0x08;
const CURRENT: u8 = 0x0C;
const STATE_OF_CHARGE: u8 = 0x2C;

// CX25601N: charge state in 0x1E bits 4:3 (0 = not charging); 0x1F bit 7 is
// set exactly while the USB cable is out.
const CHARGE_STATUS: u8 = 0x1E;
const FAULT: u8 = 0x1F;

/// One reading of the battery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// 0 to 100.
    pub percent: u8,
    pub millivolts: u16,
    /// Into the battery when positive.
    pub milliamps: i16,
    /// USB power is in.
    pub usb: bool,
    /// The charger is charging (not done, not off). For the log: the UI
    /// shows the charging icon whenever USB is in.
    pub charging: bool,
}

impl Reading {
    /// Low enough to sleep before the cell cuts out. The gauge's percent
    /// alone could be a learning error (it starts from TI's 3000 mAh default),
    /// so the voltage must agree before Kinda powers itself off.
    pub fn critical(&self) -> bool {
        !self.usb && self.percent <= 2 && self.millivolts < 3600
    }
}

fn word(bus: &mut Bus, reg: u8) -> Result<u16, I2cError> {
    let mut buf = [0u8; 2];
    bus.write_read(GAUGE, &[reg], &mut buf)?;
    Ok(u16::from_le_bytes(buf))
}

fn byte(bus: &mut Bus, addr: u8, reg: u8) -> Result<u8, I2cError> {
    let mut buf = [0u8];
    bus.write_read(addr, &[reg], &mut buf)?;
    Ok(buf[0])
}

/// Whether USB power is in: one byte from the charger, cheap enough to poll.
pub fn usb(bus: &mut Bus) -> Result<bool, I2cError> {
    Ok(byte(bus, CHARGER, FAULT)? & 0x80 == 0)
}

/// Why there's no reading.
#[derive(Clone, Copy, Debug)]
#[expect(dead_code, reason = "the fields are for the log, through Debug")]
pub enum Error {
    Bus(I2cError),
    /// The gauge answered this many mV.
    Implausible(u16),
}

impl From<I2cError> for Error {
    fn from(e: I2cError) -> Self {
        Error::Bus(e)
    }
}

/// Below this the cell can't be running the board: the gauge is resetting
/// or confused, and its percent means nothing either.
const MIN_PLAUSIBLE_MV: u16 = 2500;

/// Reads the gauge and the charger. A reading no running board can have
/// is an error, so it can't power the device off.
pub fn read(bus: &mut Bus) -> Result<Reading, Error> {
    let percent = word(bus, STATE_OF_CHARGE)?.min(100) as u8;
    let millivolts = word(bus, VOLTAGE)?;
    if millivolts < MIN_PLAUSIBLE_MV {
        return Err(Error::Implausible(millivolts));
    }
    let milliamps = word(bus, CURRENT)? as i16;
    let usb = usb(bus)?;
    let charging = usb && (byte(bus, CHARGER, CHARGE_STATUS)? >> 3) & 0x03 != 0;
    Ok(Reading { percent, millivolts, milliamps, usb, charging })
}
