//! TPS65185 panel power supply. Sequence ported from the vendor's
//! `epd_board_adapter.c` (`epd_board_poweron_once`, `epd_board_poweroff`).

use embassy_time::{Duration, Instant, Timer};
use esp_hal::i2c::master::Error;

use crate::board::{Bus, Expander, TPS_PWR_GOOD, TPS_PWRUP, TPS_VCOM_CTRL, TPS_WAKEUP};

const ADDR: u8 = 0x68;
const REG_ENABLE: u8 = 0x01;
const REG_VCOM1: u8 = 0x03;
const REG_VCOM2: u8 = 0x04;
const REG_INT1: u8 = 0x07;
const REG_INT2: u8 = 0x08;
const REG_UPSEQ0: u8 = 0x09;
const REG_UPSEQ1: u8 = 0x0A;
const REG_PG: u8 = 0x0F;
const REG_REVID: u8 = 0x10;

/// The vendor's VCOM for this panel: -1.2 V.
pub const VCOM_MV: u16 = 1200;

// The fields only reach the log, through `Debug`.
#[allow(dead_code)]
#[derive(Debug)]
pub enum PowerError {
    I2c(Error),
    /// The PWR_GOOD pin (expander P0.7) stayed low for 200 ms.
    NoPowerGood { int1: u8, int2: u8, pg: u8 },
    /// The PG register never showed every rail good.
    PgRegister(u8),
}

impl From<Error> for PowerError {
    fn from(e: Error) -> Self {
        Self::I2c(e)
    }
}

fn read(bus: &mut Bus, reg: u8) -> Result<u8, Error> {
    let mut v = [0u8];
    bus.write_read(ADDR, &[reg], &mut v)?;
    Ok(v[0])
}

fn write(bus: &mut Bus, reg: u8, value: u8) -> Result<(), Error> {
    bus.write(ADDR, &[reg, value])
}

/// Wakes the TPS65185 and brings up every rail and VCOM. The caller must hold
/// the panel's XOE and MODE low until this returns. Returns the chip revision.
pub async fn power_on(bus: &mut Bus, exp: &mut Expander) -> Result<u8, PowerError> {
    // STANDBY: WAKEUP high, PWRUP low. The vendor waits 4 ms before using I²C.
    exp.set(bus, TPS_WAKEUP | TPS_PWRUP | TPS_VCOM_CTRL, TPS_WAKEUP)?;
    Timer::after(Duration::from_millis(4)).await;

    let revid = read(bus, REG_REVID)?;
    write(bus, REG_UPSEQ0, 0xE4)?;
    write(bus, REG_UPSEQ1, 0x55)?;

    // A rising PWRUP edge starts the boost converters.
    exp.set(bus, TPS_PWRUP | TPS_VCOM_CTRL, TPS_PWRUP | TPS_VCOM_CTRL)?;
    let deadline = Instant::now() + Duration::from_millis(200);
    while exp.inputs(bus)? & TPS_PWR_GOOD == 0 {
        if Instant::now() > deadline {
            return Err(PowerError::NoPowerGood {
                int1: read(bus, REG_INT1)?,
                int2: read(bus, REG_INT2)?,
                pg: read(bus, REG_PG)?,
            });
        }
        Timer::after(Duration::from_millis(1)).await;
    }

    write(bus, REG_ENABLE, 0x3F)?;
    let vcom = VCOM_MV / 10;
    write(bus, REG_VCOM2, (vcom >> 8) as u8 & 1)?;
    write(bus, REG_VCOM1, vcom as u8)?;

    // Every rail's power-good bit (0xFA), as the vendor checks.
    for _ in 0..200 {
        if read(bus, REG_PG)? & 0xFA == 0xFA {
            return Ok(revid);
        }
        Timer::after(Duration::from_millis(1)).await;
    }
    Err(PowerError::PgRegister(read(bus, REG_PG)?))
}

/// Drops VCOM and the rails, then puts the chip to sleep. The caller must
/// pull XOE low at least 12 µs before this.
pub async fn power_off(bus: &mut Bus, exp: &mut Expander) -> Result<(), Error> {
    exp.set(bus, TPS_VCOM_CTRL | TPS_PWRUP, 0)?;
    Timer::after(Duration::from_millis(1)).await;
    exp.set(bus, TPS_WAKEUP, 0)
}
