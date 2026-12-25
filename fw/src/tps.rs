//! TPS65185 panel power supply. Sequence ported from the vendor's
//! `epd_board_adapter.c` (`epd_board_poweron_once`, `epd_board_poweroff`).

use embassy_time::{Duration, Instant, Timer};
use esp_hal::i2c::master::Error as I2cError;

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

/// Rail power-up order and the delays between rails, as the vendor writes them.
const UPSEQ0: u8 = 0xE4;
const UPSEQ1: u8 = 0x55;
/// ENABLE: V3P3, VCOM, VDDH, VPOS, VEE and VNEG on.
const ENABLE_ALL: u8 = 0x3F;
/// PG register bits the vendor waits for: every rail's power good.
const PG_ALL: u8 = 0xFA;

/// How long the rails get to come up, at each of the two checks.
const POWER_GOOD_TIMEOUT: Duration = Duration::from_millis(200);

/// The vendor's VCOM for this panel: -1.2 V.
pub const VCOM_MV: u16 = 1200;

#[expect(dead_code, reason = "the fields only reach the log, through Debug")]
#[derive(Debug)]
pub enum PowerError {
    I2c(I2cError),
    /// The PWR_GOOD pin (expander P0.7) stayed low. A register is `None` when
    /// reading it failed too.
    NoPowerGood { int1: Option<u8>, int2: Option<u8>, pg: Option<u8> },
    /// The PG register never showed every rail good.
    PgRegister(u8),
}

impl From<I2cError> for PowerError {
    fn from(e: I2cError) -> Self {
        Self::I2c(e)
    }
}

fn read(bus: &mut Bus, reg: u8) -> Result<u8, I2cError> {
    #[cfg(feature = "remote")]
    silence()?;
    let mut v = [0u8];
    bus.write_read(ADDR, &[reg], &mut v)?;
    Ok(v[0])
}

/// The error of a chip that doesn't answer, while a test asks for that.
#[cfg(feature = "remote")]
fn silence() -> Result<(), I2cError> {
    if crate::remote::chip_is_silent() {
        return Err(I2cError::AcknowledgeCheckFailed(esp_hal::i2c::master::AcknowledgeCheckFailedReason::Address));
    }
    Ok(())
}

fn write(bus: &mut Bus, reg: u8, value: u8) -> Result<(), I2cError> {
    #[cfg(feature = "remote")]
    silence()?;
    bus.write(ADDR, &[reg, value])
}

/// Wakes the TPS65185 and brings up every rail and VCOM. The caller must hold
/// the panel's XOE and MODE low until this returns. Returns the chip revision.
pub async fn power_on(bus: &mut Bus, exp: &mut Expander) -> Result<u8, PowerError> {
    // STANDBY: WAKEUP high, PWRUP low. The vendor waits 4 ms before using I²C.
    exp.set(bus, TPS_WAKEUP | TPS_PWRUP | TPS_VCOM_CTRL, TPS_WAKEUP)?;
    Timer::after(Duration::from_millis(4)).await;

    let revid = read(bus, REG_REVID)?;
    write(bus, REG_UPSEQ0, UPSEQ0)?;
    write(bus, REG_UPSEQ1, UPSEQ1)?;

    // A rising PWRUP edge starts the boost converters.
    exp.set(bus, TPS_PWRUP | TPS_VCOM_CTRL, TPS_PWRUP | TPS_VCOM_CTRL)?;
    let deadline = Instant::now() + POWER_GOOD_TIMEOUT;
    while exp.inputs(bus)? & TPS_PWR_GOOD == 0 {
        if Instant::now() > deadline {
            return Err(PowerError::NoPowerGood {
                int1: read(bus, REG_INT1).ok(),
                int2: read(bus, REG_INT2).ok(),
                pg: read(bus, REG_PG).ok(),
            });
        }
        Timer::after(Duration::from_millis(1)).await;
    }

    write(bus, REG_ENABLE, ENABLE_ALL)?;
    // VCOM in 10 mV steps, 9 bits: the low byte, then bit 8.
    let [vcom_lo, vcom_hi] = (VCOM_MV / 10).to_le_bytes();
    write(bus, REG_VCOM2, vcom_hi & 1)?;
    write(bus, REG_VCOM1, vcom_lo)?;

    let deadline = Instant::now() + POWER_GOOD_TIMEOUT;
    loop {
        let pg = read(bus, REG_PG)?;
        if pg & PG_ALL == PG_ALL {
            return Ok(revid);
        }
        if Instant::now() > deadline {
            return Err(PowerError::PgRegister(pg));
        }
        Timer::after(Duration::from_millis(1)).await;
    }
}

/// Drops VCOM and the rails, then puts the chip to sleep. The caller must
/// pull XOE low at least 12 µs before this.
pub async fn power_off(bus: &mut Bus, exp: &mut Expander) -> Result<(), I2cError> {
    exp.set(bus, TPS_VCOM_CTRL | TPS_PWRUP, 0)?;
    Timer::after(Duration::from_millis(1)).await;
    exp.set(bus, TPS_WAKEUP, 0)
}
