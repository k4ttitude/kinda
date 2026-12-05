//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

extern crate alloc;

mod board;
mod epd;
mod image;
mod tps;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config as I2cConfig, I2c},
    lcd_cam::{LcdCam, lcd::dpi::Dpi},
    rmt::{Rmt, RmtConfig, TxConfig},
    time::Rate,
    timer::timg::TimerGroup,
};

use board::{Bus, Expander};
use embedded_graphics::prelude::Point;
use epd::Epd;
use image::Mono;
use kinda_ui::{Inputs, Key, test_screen};

esp_bootloader_esp_idf::esp_app_desc!();

/// Frames per screen update. Enough to take a pixel fully black or white.
const UPDATE_FRAMES: usize = 10;

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());

    // The Metalio exposes no UART pins; logs go over the USB-C port.
    esp_log::init_usb!(peripherals);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    // The heap is the 16 MB PSRAM; it holds the screen images.
    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

    log::info!("Kinda booted");

    let mut bus: Bus = I2c::new(peripherals.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400)))
        .expect("I2C0 config")
        .with_sda(peripherals.GPIO0)
        .with_scl(peripherals.GPIO1);

    i2c_scan(&mut bus, "before rails");
    let mut expander = match Expander::boot(&mut bus).await {
        Ok(e) => e,
        Err(e) => {
            log::error!("expander boot failed: {e:?}");
            loop {
                Timer::after(Duration::from_secs(1)).await;
            }
        }
    };
    // Expect 0x19 IMU, 0x20 expander, 0x38 touch, 0x51 RTC, 0x55 gauge, 0x6B charger.
    // The TPS65185 (0x68) stays silent until its WAKEUP pin goes high.
    i2c_scan(&mut bus, "after rails");

    if let Err(e) = board::touch_init(&mut bus) {
        log::warn!("touch init failed: {e:?}");
    }

    let boot_key = Input::new(peripherals.GPIO61, InputConfig::default().with_pull(Pull::Up));

    // Panel control lines in the vendor's idle state: gate driver off (XOE, MODE
    // low), SPV high, border bias low. They must stay so while the rails come up.
    let xoe = Output::new(peripherals.GPIO18, Level::Low, OutputConfig::default());
    let mode = Output::new(peripherals.GPIO19, Level::Low, OutputConfig::default());
    let spv = Output::new(peripherals.GPIO35, Level::High, OutputConfig::default());
    // Named, not `_`: dropping the `Output` would release the pin.
    let _border = Output::new(peripherals.GPIO37, Level::Low, OutputConfig::default());

    // `rmt` before `dpi`: the CKV channel borrows `rmt`, and `Epd` holds both.
    let rmt = Rmt::new(peripherals.RMT, RmtConfig::default().with_frequency(Rate::from_mhz(80))).expect("RMT config");
    let lcd_cam = LcdCam::new(peripherals.LCD_CAM);
    let dpi = Dpi::new(lcd_cam.lcd, peripherals.DMA_AXI_CH0, epd::dpi_config())
        .expect("LCD config")
        .with_pclk(peripherals.GPIO16)
        .with_hsync(peripherals.GPIO17)
        .with_de(peripherals.GPIO4)
        .with_data0(peripherals.GPIO8)
        .with_data1(peripherals.GPIO9)
        .with_data2(peripherals.GPIO10)
        .with_data3(peripherals.GPIO11)
        .with_data4(peripherals.GPIO12)
        .with_data5(peripherals.GPIO13)
        .with_data6(peripherals.GPIO14)
        .with_data7(peripherals.GPIO15);
    let ckv = rmt
        .tx_channel(
            peripherals.RMT_CH1,
            TxConfig::default().with_tick_rate(Rate::from_mhz(10)).with_idle_level(Level::Low),
        )
        .expect("CKV channel config")
        .with_pin(peripherals.GPIO40);
    let frame = esp_hal::dma_tx_buffer!(epd::FRAME_BYTES).expect("frame DMA buffer");
    let mut panel = Epd::new(dpi, ckv, frame, spv, xoe, mode);

    let mut screen = Screen { shown: Mono::new(), next: Mono::new() };
    let inputs = Inputs::default();
    let Ok(()) = test_screen::draw(&mut screen.next, &inputs);
    screen.update(&mut panel, &mut bus, &mut expander, Refresh::Full).await;

    input_test(&mut screen, &mut panel, &mut bus, &mut expander, &boot_key, inputs).await
}

/// Logs every I²C address that answers, then the chip ids.
fn i2c_scan(bus: &mut Bus, label: &str) {
    log::info!("i2c scan {label}:");
    let mut byte = [0u8; 1];
    for addr in 0x08..0x78u8 {
        if bus.read(addr, &mut byte).is_ok() {
            log::info!("  found 0x{addr:02x}");
        }
    }
    board::log_chip_ids(bus);
}

/// How much of the panel an update drives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    /// Clear the whole panel first, then draw. Removes ghosts; flashes.
    Full,
    /// Drive only the pixels that change.
    Partial,
}

/// What the panel shows, and the image to show next.
struct Screen {
    shown: Mono,
    next: Mono,
}

impl Screen {
    /// Powers the panel, turns `shown` into `next`, and powers it off again.
    async fn update(&mut self, panel: &mut Epd<'_>, bus: &mut Bus, expander: &mut Expander, refresh: Refresh) {
        match tps::power_on(bus, expander).await {
            Ok(_) => {
                panel.output_on();
                if refresh == Refresh::Full {
                    panel.clear();
                    self.shown.clear();
                }
                self.shown.update_frame(&self.next, panel.frame_mut());
                for _ in 0..UPDATE_FRAMES {
                    panel.scan();
                }
                panel.output_off();
                self.shown.copy_from(&self.next);
            }
            Err(e) => log::error!("tps: power on failed: {e:?}"),
        }
        // Run it outside the log macro: `log` skips its arguments when the level is off.
        if let Err(e) = tps::power_off(bus, expander).await {
            log::error!("tps: power off failed: {e:?}");
        }
    }
}

/// Reads every input into the UI's terms. A part whose read fails keeps its
/// value from `last`.
fn read_inputs(bus: &mut Bus, expander: &Expander, boot_key: &Input<'_>, last: &Inputs) -> Inputs {
    let mut now = *last;
    match expander.pressed_keys(bus) {
        Ok(keys) => {
            now.set_pressed(Key::VolumeUp, keys & board::VOLUME_UP != 0);
            now.set_pressed(Key::VolumeDown, keys & board::VOLUME_DOWN != 0);
            now.set_pressed(Key::Power, keys & board::POWER_KEY != 0);
        }
        Err(e) => log::warn!("key read failed: {e:?}"),
    }
    now.set_pressed(Key::Boot, boot_key.is_low());
    match board::touch_read(bus) {
        Ok(contact) => {
            let bezel = contact.and_then(board::Contact::bezel_key);
            for key in [Key::Home, Key::Prev, Key::Next] {
                now.set_pressed(key, bezel == Some(key));
            }
            // Off the bezel, raw touch coordinates are screen pixels.
            now.touch = contact
                .filter(|c| c.bezel_key().is_none())
                .map(|c| Point::new(i32::from(c.x), i32::from(c.y)));
        }
        Err(e) => log::warn!("touch read failed: {e:?}"),
    }
    now
}

/// Redraws the test screen on every input change. Holding POWER for 2 s cuts
/// power.
async fn input_test(
    screen: &mut Screen,
    panel: &mut Epd<'_>,
    bus: &mut Bus,
    expander: &mut Expander,
    boot_key: &Input<'_>,
    mut inputs: Inputs,
) -> ! {
    let mut power_down_since: Option<Instant> = None;
    loop {
        let now = read_inputs(bus, expander, boot_key, &inputs);
        if now != inputs {
            log::info!("inputs: {now:?}");
            inputs = now;
            let Ok(()) = test_screen::draw(&mut screen.next, &inputs);
            let started = Instant::now();
            screen.update(panel, bus, expander, Refresh::Partial).await;
            log::info!("screen updated in {} ms", started.elapsed().as_millis());
        }

        if inputs.is_pressed(Key::Power) {
            let since = *power_down_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(2) {
                log::info!("power off");
                Timer::after(Duration::from_millis(50)).await;
                expander.power_off(bus).await;
                log::warn!("power switch did not cut power");
                power_down_since = None;
            }
        } else {
            power_down_since = None;
        }

        Timer::after(Duration::from_millis(20)).await;
    }
}
