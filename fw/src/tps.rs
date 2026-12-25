//! TPS65185 panel power supply. Sequence ported from the vendor's
//! `epd_board_adapter.c` (`epd_board_poweron_once`, `epd_board_poweroff`).

use embassy_time::{Duration, Instant, Timer};
use esp_hal::i2c::master::Error as I2cError;
use kinda_panel::retry::{Fault, Wake};

use crate::{
    Board, Shared,
    board::{Bus, TPS_PWR_GOOD, TPS_PWRUP, TPS_VCOM_CTRL, TPS_WAKEUP},
};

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

/// How long WAKEUP stays low for a new start: well over its 0.5 ms deglitch
/// time (SLVSAQ8G, 7.5).
const RESTART_LOW: Duration = Duration::from_millis(5);

/// Tries to pull the chip's pins low, 1 ms apart. The expander that drives
/// them has no sleep to wake from, so more would hardly help.
const OFF_TRIES: u32 = 5;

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

impl PowerError {
    fn fault(&self) -> Fault {
        match self {
            PowerError::I2c(_) => Fault::NoAnswer,
            PowerError::NoPowerGood { .. } | PowerError::PgRegister(_) => Fault::NoPower,
        }
    }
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
///
/// A chip that was falling asleep when WAKEUP rose misses it: it answers
/// nothing for some ms, or takes the register writes and then never sees
/// PWRUP. So a failure starts over, as often as `retry::Wake` says.
///
/// It takes the board's lock for each access only, so the keys, touch and
/// whatever else is on the bus get their turn during the waits.
pub async fn power_on(board: &Shared<Board>) -> Result<u8, PowerError> {
    let started = Instant::now();
    let mut wake = Wake::default();
    loop {
        let e = match try_power_on(board).await {
            Ok(revid) => {
                if wake.failed() > 0 {
                    log::info!("tps: on after {} ms and {} failed tries", started.elapsed().as_millis(), wake.failed());
                }
                return Ok(revid);
            }
            Err(e) => e,
        };
        let fault = e.fault();
        if !wake.again(fault, Instant::now().as_millis()) {
            return Err(e);
        }
        if wake.failed() == 1 {
            log::info!("tps: not up yet: {e:?}");
        }
        // PWRUP low, so the next try gives it a new rising edge.
        match fault {
            // WAKEUP stays high: that's what wakes the chip.
            Fault::NoAnswer => set_low(board, TPS_PWRUP | TPS_VCOM_CTRL).await?,
            Fault::NoPower => {
                set_low(board, TPS_PWRUP | TPS_VCOM_CTRL | TPS_WAKEUP).await?;
                Timer::after(RESTART_LOW).await;
            }
        }
    }
}

/// One try at the vendor's power-up sequence.
async fn try_power_on(board: &Shared<Board>) -> Result<u8, PowerError> {
    // STANDBY: WAKEUP high, PWRUP low. The vendor waits 4 ms before using I²C
    // (SLVSAQ8G asks for 1.8 ms, Figure 2).
    board.lock().await.set(TPS_WAKEUP | TPS_PWRUP | TPS_VCOM_CTRL, TPS_WAKEUP)?;
    Timer::after(Duration::from_millis(4)).await;

    let revid = {
        let mut b = board.lock().await;
        let revid = read(&mut b.bus, REG_REVID)?;
        write(&mut b.bus, REG_UPSEQ0, UPSEQ0)?;
        write(&mut b.bus, REG_UPSEQ1, UPSEQ1)?;
        // A rising PWRUP edge starts the boost converters.
        b.set(TPS_PWRUP | TPS_VCOM_CTRL, TPS_PWRUP | TPS_VCOM_CTRL)?;
        revid
    };
    let deadline = Instant::now() + POWER_GOOD_TIMEOUT;
    while board.lock().await.inputs()? & TPS_PWR_GOOD == 0 {
        if Instant::now() > deadline {
            let bus = &mut board.lock().await.bus;
            return Err(PowerError::NoPowerGood {
                int1: read(bus, REG_INT1).ok(),
                int2: read(bus, REG_INT2).ok(),
                pg: read(bus, REG_PG).ok(),
            });
        }
        Timer::after(Duration::from_millis(1)).await;
    }

    {
        let bus = &mut board.lock().await.bus;
        write(bus, REG_ENABLE, ENABLE_ALL)?;
        // VCOM in 10 mV steps, 9 bits: the low byte, then bit 8.
        let [vcom_lo, vcom_hi] = (VCOM_MV / 10).to_le_bytes();
        write(bus, REG_VCOM2, vcom_hi & 1)?;
        write(bus, REG_VCOM1, vcom_lo)?;
    }

    let deadline = Instant::now() + POWER_GOOD_TIMEOUT;
    loop {
        let pg = read(&mut board.lock().await.bus, REG_PG)?;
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
/// pull XOE low at least 12 µs before this. PWRUP low and WAKEUP low each
/// take the rails down (SLVSAQ8G, 8.4.4), so the second step runs even if the
/// first failed, and then does the first's work too.
pub async fn power_off(board: &Shared<Board>) -> Result<(), I2cError> {
    if let Err(e) = set_low(board, TPS_VCOM_CTRL | TPS_PWRUP).await {
        log::warn!("tps: rails off failed, with WAKEUP next: {e:?}");
    }
    Timer::after(Duration::from_millis(1)).await;
    set_low(board, TPS_VCOM_CTRL | TPS_PWRUP | TPS_WAKEUP).await
}

/// Pulls the chip's `pins` low, with a few tries: rails that stay on would
/// hold the panel under voltage.
async fn set_low(board: &Shared<Board>, pins: u16) -> Result<(), I2cError> {
    let mut tries_left = OFF_TRIES;
    loop {
        tries_left -= 1;
        match board.lock().await.set(pins, 0) {
            Err(e) if tries_left > 0 => log::warn!("tps: pins {pins:#05x} not low yet: {e:?}"),
            result => return result,
        }
        Timer::after(Duration::from_millis(1)).await;
    }
}
