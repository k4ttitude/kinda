//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

mod board;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Pull},
    i2c::master::{Config as I2cConfig, I2c},
    time::Rate,
    timer::timg::TimerGroup,
};

use board::{Bus, Expander};

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());

    // The Metalio exposes no UART pins; logs go over the USB-C port.
    esp_log::init_usb!(peripherals);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    log::info!("Kinda booted");

    let mut bus: Bus = I2c::new(peripherals.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400)))
        .unwrap()
        .with_sda(peripherals.GPIO0)
        .with_scl(peripherals.GPIO1);

    scan(&mut bus, "before rails");
    let mut expander = match Expander::boot(&mut bus).await {
        Ok(e) => e,
        Err(e) => {
            log::error!("expander boot failed: {e:?}");
            loop {
                Timer::after(Duration::from_secs(1)).await;
            }
        }
    };
    // Expect 0x19 IMU, 0x20 expander, 0x38 touch, 0x51 RTC, 0x55 gauge, 0x68 PMIC, 0x6B charger.
    scan(&mut bus, "after rails");

    if let Err(e) = board::touch_init(&mut bus) {
        log::warn!("touch init failed: {e:?}");
    }

    let boot_key = Input::new(peripherals.GPIO61, InputConfig::default().with_pull(Pull::Up));

    // Input test: log every key change and touch. Hold POWER 2 s to test power-off.
    let mut last_keys = 0u16;
    let mut last_boot = false;
    let mut last_touch = None;
    let mut last_raw = [0u8; 13];
    let mut power_down_since: Option<Instant> = None;
    loop {
        if let Ok(keys) = expander.pressed_keys(&mut bus) {
            if keys != last_keys {
                log::info!(
                    "keys: vol+={} vol-={} power={}",
                    keys & board::VOLUME_UP != 0,
                    keys & board::VOLUME_DOWN != 0,
                    keys & board::POWER_KEY != 0
                );
                last_keys = keys;
            }
            if keys & board::POWER_KEY != 0 {
                let since = *power_down_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(2) {
                    log::info!("power off");
                    Timer::after(Duration::from_millis(50)).await;
                    expander.power_off(&mut bus).await;
                    log::warn!("power switch did not cut power");
                    power_down_since = None;
                }
            } else {
                power_down_since = None;
            }
        }

        let boot = boot_key.is_low();
        if boot != last_boot {
            log::info!("BOOT key: {}", if boot { "down" } else { "up" });
            last_boot = boot;
        }

        // Debug: raw FT6336U registers 0x00..0x0C whenever they change.
        let mut raw = [0u8; 13];
        if bus.write_read(board::TOUCH, &[0x00], &mut raw).is_ok() && raw != last_raw {
            log::info!("touch raw {raw:02x?}");
            last_raw = raw;
        }

        match board::touch_read(&mut bus) {
            Ok(touch) if touch != last_touch => {
                match touch {
                    Some(c) => match c.bezel() {
                        Some(b) => log::info!("bezel {b:?} (raw {}, {})", c.x, c.y),
                        None => log::info!("touch {}, {}", c.x, c.y),
                    },
                    None => log::info!("touch released"),
                }
                last_touch = touch;
            }
            Ok(_) => {}
            Err(e) => log::warn!("touch read failed: {e:?}"),
        }

        Timer::after(Duration::from_millis(20)).await;
    }
}

fn scan(bus: &mut Bus, label: &str) {
    log::info!("i2c scan {label}:");
    let mut byte = [0u8; 1];
    for addr in 0x08..0x78u8 {
        if bus.read(addr, &mut byte).is_ok() {
            log::info!("  found 0x{addr:02x}");
        }
    }
    // Known registers: TCA9555 config (0x06, 2 bytes), FT6336U chip id (0xA3).
    let mut two = [0u8; 2];
    log::info!("  expander cfg: {:?} {:02x?}", bus.write_read(board::EXPANDER, &[0x06], &mut two), two);
    log::info!("  touch id: {:?} {:02x?}", bus.write_read(board::TOUCH, &[0xA3], &mut byte), byte);
}
