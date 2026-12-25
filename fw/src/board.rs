//! Metalio E-Ink 4 Plus board glue: the TCA9555 expander, keys and touch.
//! Ported from freeink-sdk `MetalioEInk4PlusBoard.h` (MIT); pins follow the
//! vendor's `config.h` for board rev 1.3/1.4.

use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    Blocking,
    i2c::master::{Error as I2cError, I2c},
};
use kinda_ui::Key;

pub const EXPANDER: u8 = 0x20;
pub const TOUCH: u8 = 0x38;

// Expander bit numbers: 0..7 = P0.0..P0.7, 8..15 = P1.0..P1.7.
pub const TPS_VCOM_CTRL: u16 = 1 << 0;
pub const TPS_PWRUP: u16 = 1 << 1;
pub const TPS_WAKEUP: u16 = 1 << 2;
pub const MOTOR: u16 = 1 << 3;
pub const AMP_ENABLE: u16 = 1 << 4;
pub const SCREEN_POWER: u16 = 1 << 5;
pub const TPS_PWR_GOOD: u16 = 1 << 7;
pub const VOLUME_UP: u16 = 1 << 8;
pub const VOLUME_DOWN: u16 = 1 << 9;
pub const TOUCH_RESET: u16 = 1 << 10; // high = running
pub const POWER_PULSE: u16 = 1 << 11; // idle low
pub const RADIO_POWER: u16 = 1 << 12; // also feeds the TPS65185
pub const POWER_KEY: u16 = 1 << 15;

const OUTPUTS: u16 = TPS_VCOM_CTRL
    | TPS_PWRUP
    | TPS_WAKEUP
    | MOTOR
    | AMP_ENABLE
    | SCREEN_POWER
    | TOUCH_RESET
    | POWER_PULSE
    | RADIO_POWER;
pub const KEYS: u16 = VOLUME_UP | VOLUME_DOWN | POWER_KEY;

const REG_INPUT: u8 = 0;
const REG_OUTPUT: u8 = 2;
const REG_POLARITY: u8 = 4;
const REG_CONFIG: u8 = 6; // 1 = input

// FT6336U registers.
const TOUCH_REG_STATUS: u8 = 0x02; // contact count, then XH, XL, YH, YL
const TOUCH_REG_INT_MODE: u8 = 0xA4;
const TOUCH_REG_CHIP_ID: u8 = 0xA3;
const TOUCH_REG_FW_VERSION: u8 = 0xA6;

pub type Bus = I2c<'static, Blocking>;

/// The TCA9555. Keeps a copy of the output latch so changes don't need a read.
pub struct Expander {
    latch: u16,
    /// The last write failed, perhaps after the chip took part of it: its
    /// pins may not match `latch`.
    unsure: bool,
    settled_at: Instant,
}

/// What the FT6336U needs after its reset before it answers (vendor `Trsi`).
const TOUCH_START: Duration = Duration::from_millis(300);

impl Expander {
    /// Powers the screen and radio rails, pulses touch reset and leaves the
    /// TPS65185 asleep. Doesn't wait for the FT6336U: see `settled_at`.
    pub async fn boot(bus: &mut Bus) -> Result<Self, I2cError> {
        // Levels before directions, so nothing glitches when pins become outputs.
        let mut latch = SCREEN_POWER | RADIO_POWER;
        write16(bus, REG_OUTPUT, latch)?;
        write16(bus, REG_POLARITY, 0)?;
        write16(bus, REG_CONFIG, !OUTPUTS)?;
        Timer::after(Duration::from_millis(10)).await;
        latch |= TOUCH_RESET;
        write16(bus, REG_OUTPUT, latch)?;
        Ok(Self { latch, unsure: false, settled_at: Instant::now() + TOUCH_START })
    }

    /// When the touch controller answers, and what the rails feed has had
    /// time to start. Boot does other work until then.
    pub fn settled_at(&self) -> Instant {
        self.settled_at
    }

    /// Drives the outputs in `mask` to the matching bits of `value`, and leaves
    /// the other outputs as they are. Writes only when something changes, or
    /// the last write failed.
    pub fn set(&mut self, bus: &mut Bus, mask: u16, value: u16) -> Result<(), I2cError> {
        let next = (self.latch & !mask) | (value & mask);
        if next != self.latch || self.unsure {
            self.unsure = true;
            write16(bus, REG_OUTPUT, next)?;
            self.unsure = false;
            self.latch = next;
        }
        Ok(())
    }

    pub fn inputs(&self, bus: &mut Bus) -> Result<u16, I2cError> {
        let mut buf = [0u8; 2];
        bus.write_read(EXPANDER, &[REG_INPUT], &mut buf)?;
        Ok(u16::from_le_bytes(buf))
    }

    /// Pressed keys as set bits. The keys are pulled up and read low when pressed.
    pub fn pressed_keys(&self, bus: &mut Bus) -> Result<u16, I2cError> {
        Ok(!self.inputs(bus)? & KEYS)
    }

    /// Toggles the power-switch line until the switch chip cuts power, as the
    /// vendor does (every 100 ms, 15 times). Returns only if the switch ignored it.
    /// I²C errors are logged and skipped: every pulse is worth trying.
    pub async fn power_off(&mut self, bus: &mut Bus) {
        if let Err(e) = self.set(bus, MOTOR | AMP_ENABLE, 0) {
            log::warn!("power off: motor/amp off failed: {e:?}");
        }
        for _ in 0..15 {
            for level in [POWER_PULSE, 0] {
                if let Err(e) = self.set(bus, POWER_PULSE, level) {
                    log::warn!("power off: pulse failed: {e:?}");
                }
                Timer::after(Duration::from_millis(100)).await;
            }
        }
    }
}

fn write16(bus: &mut Bus, reg: u8, value: u16) -> Result<(), I2cError> {
    let [lo, hi] = value.to_le_bytes();
    bus.write(EXPANDER, &[reg, lo, hi])
}

/// One touch contact in raw digitizer coordinates (portrait, 684×1216; the
/// bezel keys report below the panel at y ≈ 1600).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub x: u16,
    pub y: u16,
}

impl Contact {
    /// The bezel key under the glass, for touch reports below the panel.
    pub fn bezel_key(self) -> Option<Key> {
        if self.y < 1300 {
            return None;
        }
        // Vendor coordinates: HOME x≈100, PREV x≈200, NEXT x≈300.
        Some(match self.x {
            0..150 => Key::Home,
            150..250 => Key::Prev,
            _ => Key::Next,
        })
    }
}

/// Puts the FT6336U in polling mode, as CrossPoint and the vendor do.
pub fn touch_init(bus: &mut Bus) -> Result<(), I2cError> {
    bus.write(TOUCH, &[TOUCH_REG_INT_MODE, 0])
}

/// Reads the first contact, if any.
pub fn touch_read(bus: &mut Bus) -> Result<Option<Contact>, I2cError> {
    let mut buf = [0u8; 5];
    bus.write_read(TOUCH, &[TOUCH_REG_STATUS], &mut buf)?;
    let count = buf[0] & 0x0F;
    if count == 0 || count > 2 {
        return Ok(None);
    }
    let x = (u16::from(buf[1] & 0x0F) << 8) | u16::from(buf[2]);
    let y = (u16::from(buf[3] & 0x0F) << 8) | u16::from(buf[4]);
    Ok(Some(Contact { x, y }))
}

/// Logs the expander's pin directions and the touch chip's id and firmware
/// version, to check the rails and the touch controller at boot.
pub fn log_chip_ids(bus: &mut Bus) {
    let mut config = [0u8; 2];
    match bus.write_read(EXPANDER, &[REG_CONFIG], &mut config) {
        Ok(()) => log::info!("  expander config: 0x{:04x}", u16::from_le_bytes(config)),
        Err(e) => log::warn!("  expander config: {e:?}"),
    }
    let mut byte = [0u8];
    for (name, reg) in [("touch chip id", TOUCH_REG_CHIP_ID), ("touch firmware", TOUCH_REG_FW_VERSION)] {
        match bus.write_read(TOUCH, &[reg], &mut byte) {
            Ok(()) => log::info!("  {name}: 0x{:02x}", byte[0]),
            Err(e) => log::warn!("  {name}: {e:?}"),
        }
    }
}
