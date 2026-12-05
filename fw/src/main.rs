//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

mod board;
mod epd;
mod image;
mod tps;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
    text::Text,
};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config as I2cConfig, I2c},
    lcd_cam::{LcdCam, lcd::dpi::Dpi},
    rmt::{Rmt, RmtConfig, TxConfig},
    time::Rate,
    timer::timg::TimerGroup,
};
use static_cell::ConstStaticCell;

use board::{Bus, Expander};
use epd::Epd;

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

    static MONO: ConstStaticCell<[u8; image::BYTES]> = ConstStaticCell::new([0; image::BYTES]);
    let mut mono = image::Mono::new(MONO.take());
    draw_test_screen(&mut mono);
    show(&mut panel, &mono, &mut bus, &mut expander).await;

    input_test(&mut bus, &mut expander, &boot_key).await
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

/// Border, a filled square in the top-left corner and text: shows
/// orientation, mirroring and pixel order at a glance.
fn draw_test_screen(img: &mut image::Mono) {
    img.clear();
    let black = BinaryColor::On;
    let Ok(()) = Rectangle::new(Point::new(8, 8), Size::new(image::WIDTH - 16, image::HEIGHT - 16))
        .into_styled(PrimitiveStyle::with_stroke(black, 4))
        .draw(img);
    let Ok(()) = Rectangle::new(Point::new(24, 24), Size::new(80, 80))
        .into_styled(PrimitiveStyle::with_fill(black))
        .draw(img);
    let text = MonoTextStyle::new(&FONT_10X20, black);
    let Ok(_) = Text::new("Kinda", Point::new(130, 60), text).draw(img);
    let Ok(_) = Text::new("top left is the black square", Point::new(130, 90), text).draw(img);
    let Ok(_) = Text::new("Rust on the ESP32-S31", Point::new(40, 600), text).draw(img);
}

/// Powers the panel, clears it, draws `img` in black and white, and powers it
/// off again.
async fn show(panel: &mut Epd<'_>, img: &image::Mono<'_>, bus: &mut Bus, expander: &mut Expander) {
    match tps::power_on(bus, expander).await {
        Ok(revid) => {
            log::info!("tps: power good, revid 0x{revid:02x}");
            panel.output_on();
            panel.clear();
            let started = Instant::now();
            img.darken_frame(panel.frame_mut());
            log::info!("epd: frame built in {} ms", started.elapsed().as_millis());
            for _ in 0..10 {
                panel.scan();
            }
            panel.output_off();
            log::info!("epd: image drawn");
        }
        Err(e) => log::error!("tps: power on failed: {e:?}"),
    }
    // Run it outside the log macro: `log` skips its arguments when the level is off.
    let off = tps::power_off(bus, expander).await;
    log::info!("tps: power off {off:?}");
}

/// Logs every key change and touch. Holding POWER for 2 s cuts power.
async fn input_test(bus: &mut Bus, expander: &mut Expander, boot_key: &Input<'_>) -> ! {
    let mut last_keys = 0u16;
    let mut last_boot = false;
    let mut last_touch = None;
    let mut power_down_since: Option<Instant> = None;
    loop {
        if let Ok(keys) = expander.pressed_keys(bus) {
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
                    expander.power_off(bus).await;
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

        match board::touch_read(bus) {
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
