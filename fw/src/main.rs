//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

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
use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
    text::Text,
};
use static_cell::ConstStaticCell;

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

    // Panel control lines in the vendor's idle state: gate driver off (XOE, MODE
    // low), SPV high, border bias low. They must stay so while the rails come up.
    let xoe = Output::new(peripherals.GPIO18, Level::Low, OutputConfig::default());
    let mode = Output::new(peripherals.GPIO19, Level::Low, OutputConfig::default());
    let spv = Output::new(peripherals.GPIO35, Level::High, OutputConfig::default());
    let _border = Output::new(peripherals.GPIO37, Level::Low, OutputConfig::default());

    let rmt = Rmt::new(peripherals.RMT, RmtConfig::default().with_frequency(Rate::from_mhz(80))).unwrap();
    let lcd_cam = LcdCam::new(peripherals.LCD_CAM);
    let dpi = Dpi::new(lcd_cam.lcd, peripherals.DMA_AXI_CH0, epd::dpi_config())
        .unwrap()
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
        .unwrap()
        .with_pin(peripherals.GPIO40);
    let frame = esp_hal::dma_tx_buffer!(epd::FRAME_BYTES).unwrap();
    let mut panel = epd::Epd::new(dpi, ckv, frame, spv, xoe, mode);

    static MONO: ConstStaticCell<[u8; image::BYTES]> = ConstStaticCell::new([0; image::BYTES]);
    let mut mono = image::Mono::new(MONO.take());
    draw_test_screen(&mut mono);

    match tps::power_on(&mut bus, &mut expander).await {
        Ok(revid) => {
            log::info!("tps: power good, revid 0x{revid:02x}");
            panel.output_on();
            // EPDiy's clear: 3 cycles of 10 darken, 10 lighten, 3 no-op frames.
            for _ in 0..3 {
                for (byte, frames) in [(epd::DARKEN, 10), (epd::LIGHTEN, 10), (epd::NOOP, 3)] {
                    panel.prepare(|f| f.fill(byte));
                    for _ in 0..frames {
                        panel.scan();
                    }
                }
            }
            let started = Instant::now();
            panel.prepare(|f| mono.darken_frame(f));
            log::info!("epd: frame built in {} ms", started.elapsed().as_millis());
            for _ in 0..10 {
                panel.scan();
            }
            panel.output_off();
            log::info!("epd: test screen drawn");
        }
        Err(e) => log::error!("tps: power on failed: {e:?}"),
    }
    log::info!("tps: power off {:?}", tps::power_off(&mut bus, &mut expander).await);

    // Input test: log every key change and touch. Hold POWER 2 s to test power-off.
    let mut last_keys = 0u16;
    let mut last_boot = false;
    let mut last_touch = None;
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
    // The vendor upgrades any touch firmware other than V04 at boot.
    log::info!("  touch fw: {:?} {:02x?}", bus.write_read(board::TOUCH, &[0xA6], &mut byte), byte);
}

/// Border, a filled square in the top-left corner and two lines of text: shows
/// orientation, mirroring and pixel order at a glance.
fn draw_test_screen(img: &mut image::Mono) {
    img.clear();
    let black = BinaryColor::On;
    let _ = Rectangle::new(Point::new(8, 8), Size::new(image::WIDTH - 16, image::HEIGHT - 16))
        .into_styled(PrimitiveStyle::with_stroke(black, 4))
        .draw(img);
    let _ = Rectangle::new(Point::new(24, 24), Size::new(80, 80))
        .into_styled(PrimitiveStyle::with_fill(black))
        .draw(img);
    let text = MonoTextStyle::new(&FONT_10X20, black);
    let _ = Text::new("Kinda", Point::new(130, 60), text).draw(img);
    let _ = Text::new("top left is the black square", Point::new(130, 90), text).draw(img);
    let _ = Text::new("Rust on the ESP32-S31", Point::new(40, 600), text).draw(img);
}
