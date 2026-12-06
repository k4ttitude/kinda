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
use embassy_futures::{join::join, yield_now};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, channel::Channel, mutex::Mutex};
use kinda_ui::{Event, Gestures, Inputs, Key, Ui};

esp_bootloader_esp_idf::esp_app_desc!();

/// Frames per screen update. Enough to take a pixel fully black or white.
const UPDATE_FRAMES: usize = 10;
/// How often the inputs are read.
const POLL: Duration = Duration::from_millis(20);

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
    let expander = match Expander::boot(&mut bus).await {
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
    // Between updates every frame row is a no-op; `Screen::update` keeps it so.
    panel.frame_mut().fill(epd::NOOP);

    let board = Mutex::new(Board { bus, expander });
    let events = Channel::new();
    let mut screen = Screen { shown: Mono::new(), next: Mono::new() };
    join(input_loop(&board, &boot_key, &events), ui_loop(&mut screen, &mut panel, &board, &events)).await;
}

/// The I²C bus and the expander, shared by the input poller and the panel's
/// power sequence.
struct Board {
    bus: Bus,
    expander: Expander,
}

type Shared<T> = Mutex<NoopRawMutex, T>;
type Events = Channel<NoopRawMutex, Event, 16>;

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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drive {
    /// Clear the whole panel first, then draw. Removes ghosts; flashes.
    Full,
    /// Drive only the pixels that change, in the gate rows that change.
    Partial,
}

/// What the panel shows, and the image to show next.
struct Screen {
    shown: Mono,
    next: Mono,
}

impl Screen {
    /// Powers the panel, turns `shown` into `next`, and powers it off again.
    /// Yields between frames so the input poller keeps running. Returns
    /// whether the panel shows `next` now.
    async fn update(&mut self, panel: &mut Epd<'_>, board: &Shared<Board>, drive: Drive) -> bool {
        let rows = match drive {
            Drive::Full => 0..epd::GATE_ROWS,
            Drive::Partial => match self.shown.changed_rows(&self.next) {
                Some(rows) => rows,
                None => return true,
            },
        };
        let started = Instant::now();
        let powered = {
            let mut b = board.lock().await;
            let Board { bus, expander } = &mut *b;
            tps::power_on(bus, expander).await
        };
        let shown = powered.is_ok();
        match powered {
            Ok(_) => {
                panel.output_on();
                if drive == Drive::Full {
                    panel.clear().await;
                    self.shown.clear_white();
                }
                self.shown.update_frame(&self.next, panel.frame_mut(), rows.clone());
                for _ in 0..UPDATE_FRAMES {
                    panel.scan();
                    yield_now().await;
                }
                panel.output_off();
                // Back to all no-ops, so the next update writes only its own rows.
                panel.frame_mut()[rows.start * epd::ROW_BYTES..rows.end * epd::ROW_BYTES].fill(epd::NOOP);
                self.shown.copy_rows(&self.next, rows.clone());
            }
            Err(e) => log::error!("tps: power on failed: {e:?}"),
        }
        let mut b = board.lock().await;
        let Board { bus, expander } = &mut *b;
        // Run it outside the log macro: `log` skips its arguments when the level is off.
        if let Err(e) = tps::power_off(bus, expander).await {
            log::error!("tps: power off failed: {e:?}");
        }
        log::info!("{drive:?} update of gate rows {rows:?} in {} ms", started.elapsed().as_millis());
        shown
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
        Err(e) => {
            // Treat it as lifted: a stuck touch would turn into a long press.
            now.touch = None;
            log::warn!("touch read failed: {e:?}");
        }
    }
    now
}

/// Polls every input each `POLL`, turns samples into gestures for the UI,
/// and cuts power when POWER is held for 2 s.
async fn input_loop(board: &Shared<Board>, boot_key: &Input<'_>, events: &Events) -> ! {
    let mut gestures = Gestures::new();
    let mut inputs = Inputs::default();
    let mut power_down_since: Option<Instant> = None;
    loop {
        {
            let mut b = board.lock().await;
            let Board { bus, expander } = &mut *b;
            inputs = read_inputs(bus, expander, boot_key, &inputs);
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
        }
        gestures.update(inputs, Instant::now().as_millis(), |event| {
            log::info!("{event:?}");
            if events.try_send(event).is_err() {
                log::warn!("event queue full, dropped {event:?}");
            }
        });
        Timer::after(POLL).await;
    }
}

/// Draws the UI and shows it on the panel, then waits for events. Events
/// that queue up during a panel update are all handled before the next draw.
async fn ui_loop(screen: &mut Screen, panel: &mut Epd<'_>, board: &Shared<Board>, events: &Events) -> ! {
    let mut ui = Ui::new();
    // The first update clears the panel; later ones change only what changed.
    let mut drive = Drive::Full;
    loop {
        let Ok(refresh) = ui.render(&mut screen.next);
        if let Some(refresh) = refresh {
            // `Refresh::Screen` asks for a full update once grays exist. The
            // image is dithered black and white for now, so a partial update
            // shows every screen without a flash.
            log::info!("{:?}: {refresh:?}", ui.screen());
            if screen.update(panel, board, drive).await {
                drive = Drive::Partial;
            }
        }
        let shown = ui.screen();
        ui.handle(events.receive().await);
        // Events that queued during the update. Taps aim at what the user
        // sees, so once the screen has changed, later taps are dropped: they
        // would hit a screen that was never shown. Keys and swipes still count.
        while let Ok(event) = events.try_receive() {
            let is_tap = matches!(event, Event::Tap(_) | Event::LongPress(_));
            if is_tap && ui.screen() != shown {
                log::info!("dropped {event:?}: the screen changed");
                continue;
            }
            ui.handle(event);
        }
    }
}
