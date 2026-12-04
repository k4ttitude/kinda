//! Metalio E-Ink 4 Plus board glue: the TCA9555 expander, keys and touch.
//! Ported from freeink-sdk `MetalioEInk4PlusBoard.h` (MIT); pins follow the
//! vendor's `config.h` for board rev 1.3/1.4.

use embassy_time::{Duration, Timer};
use esp_hal::{Blocking, i2c::master::I2c};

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

pub type Bus = I2c<'static, Blocking>;

/// The TCA9555. Keeps a copy of the output latch so changes don't need a read.
pub struct Expander {
    latch: u16,
}

impl Expander {
    /// Powers the screen and radio rails, pulses touch reset, leaves the
    /// TPS65185 asleep, then waits the 300 ms the FT6336U needs.
    pub async fn boot(bus: &mut Bus) -> Result<Self, esp_hal::i2c::master::Error> {
        // Levels before directions, so nothing glitches when pins become outputs.
        let mut latch = SCREEN_POWER | RADIO_POWER;
        write16(bus, REG_OUTPUT, latch)?;
        write16(bus, REG_POLARITY, 0)?;
        write16(bus, REG_CONFIG, !OUTPUTS)?;
        Timer::after(Duration::from_millis(10)).await;
        latch |= TOUCH_RESET;
        write16(bus, REG_OUTPUT, latch)?;
        Timer::after(Duration::from_millis(300)).await;
        Ok(Self { latch })
    }

    pub fn set(&mut self, bus: &mut Bus, mask: u16, value: u16) -> Result<(), esp_hal::i2c::master::Error> {
        let next = (self.latch & !mask) | (value & mask);
        if next != self.latch {
            write16(bus, REG_OUTPUT, next)?;
            self.latch = next;
        }
        Ok(())
    }

    pub fn inputs(&self, bus: &mut Bus) -> Result<u16, esp_hal::i2c::master::Error> {
        let mut buf = [0u8; 2];
        bus.write_read(EXPANDER, &[REG_INPUT], &mut buf)?;
        Ok(u16::from_le_bytes(buf))
    }

    /// Pressed keys as set bits. The keys are pulled up and read low when pressed.
    pub fn pressed_keys(&self, bus: &mut Bus) -> Result<u16, esp_hal::i2c::master::Error> {
        Ok(!self.inputs(bus)? & KEYS)
    }

    /// Toggles the power-switch line until the switch chip cuts power, as the
    /// vendor does (every 100 ms, 15 times). Returns only if the switch ignored it.
    pub async fn power_off(&mut self, bus: &mut Bus) {
        let _ = self.set(bus, MOTOR | AMP_ENABLE, 0);
        for _ in 0..15 {
            let _ = self.set(bus, POWER_PULSE, POWER_PULSE);
            Timer::after(Duration::from_millis(100)).await;
            let _ = self.set(bus, POWER_PULSE, 0);
            Timer::after(Duration::from_millis(100)).await;
        }
    }
}

fn write16(bus: &mut Bus, reg: u8, value: u16) -> Result<(), esp_hal::i2c::master::Error> {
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

/// Bezel keys under the glass, decoded from touch reports below the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bezel {
    Home,
    Prev,
    Next,
}

impl Contact {
    pub fn bezel(self) -> Option<Bezel> {
        if self.y < 1300 {
            return None;
        }
        // Vendor coordinates: HOME x≈100, PREV x≈200, NEXT x≈300.
        Some(match self.x {
            0..150 => Bezel::Home,
            150..250 => Bezel::Prev,
            _ => Bezel::Next,
        })
    }
}

/// Puts the FT6336U in polling mode (register 0xA4 = 0), as CrossPoint and the vendor do.
pub fn touch_init(bus: &mut Bus) -> Result<(), esp_hal::i2c::master::Error> {
    bus.write(TOUCH, &[0xA4, 0])
}

/// Reads the first contact, if any. Registers 0x02..0x06: count, XH, XL, YH, YL.
pub fn touch_read(bus: &mut Bus) -> Result<Option<Contact>, esp_hal::i2c::master::Error> {
    let mut buf = [0u8; 5];
    bus.write_read(TOUCH, &[0x02], &mut buf)?;
    let count = buf[0] & 0x0F;
    if count == 0 || count > 2 {
        return Ok(None);
    }
    let x = (u16::from(buf[1] & 0x0F) << 8) | u16::from(buf[2]);
    let y = (u16::from(buf[3] & 0x0F) << 8) | u16::from(buf[4]);
    Ok(Some(Contact { x, y }))
}
