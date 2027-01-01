//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

extern crate alloc;

mod board;
mod disk;
mod core1;
mod epd;
mod gauge;
mod light;
mod radio;
#[cfg(feature = "radio-test")]
mod radio_test;
#[cfg(feature = "remote")]
mod remote;
mod rtc;
mod sd;
mod storage;
mod tps;
mod usb;

use alloc::{boxed::Box, vec::Vec};
use core::{cell::Cell, future::Future, ops::Range, pin::pin};

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config as I2cConfig, Error as I2cError, I2c},
    lcd_cam::{LcdCam, lcd::dpi::Dpi},
    rmt::{Rmt, RmtConfig, TxConfig},
    sdmmc::{Config as SdConfig, SdHostController, SlotConfig},
    time::Rate,
    timer::timg::TimerGroup,
};

use board::{Bus, Expander};
use embedded_graphics::prelude::Point;
use epd::{Epd, ScanError};
use core1::{Poll, Timed};
use kinda_panel::{
    drive::{Change, Close, Drive, Drives, Outcome, Update},
    image::{Gray, PairTable, Skip},
    retry::{LOCK_LIMIT_MS, LOCK_WAITS_MS, Missed, SCREEN_WAITS_MS},
    schedule::{self, Cores, Timing},
    waveform,
};
use embassy_futures::{
    join::join3,
    select::{Either, Either4, select, select3, select4},
    yield_now,
};
use embassy_sync::{
    blocking_mutex::{self, raw::NoopRawMutex},
    channel::Channel,
    mutex::Mutex,
    signal::Signal,
};
use kinda_ui::{
    Event, Gestures, Inputs, Key, Refresh, Ui,
    input::KeySet,
    light::Light,
    power::Battery,
    nav::{Came, Drive as UsbDrive, Seen},
    net::{DeviceKey, Done, Job},
    storage::{NoCard, Storage, StorageError},
};
use kinda_usb::{session::End, watch::{Found, Slot, Watch, settle}};
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const _: () = assert!(
    kinda_panel::image::WIDTH == kinda_ui::SCREEN_SIZE.width && kinda_panel::image::HEIGHT == kinda_ui::SCREEN_SIZE.height,
    "the panel image must match the UI's screen size"
);

/// Holding POWER this long cuts power without waiting for the UI loop to
/// save (it asks at 2 s).
const FORCE_OFF: Duration = Duration::from_secs(6);
/// How often a power cut that didn't happen is tried again.
const RETRY_OFF: Duration = Duration::from_secs(30);
/// How often the inputs are read.
const POLL: Duration = Duration::from_millis(20);
/// How often the charger is asked whether USB is in: a plug-in shows
/// within this, or right after the panel update running then.
const USB_POLL: Duration = Duration::from_secs(1);
/// How often the gauge is read; also at once when USB comes or goes.
/// Neither read runs during a panel update (see `Updating`).
const GAUGE_POLL: Duration = Duration::from_secs(30);
/// How often the UI's time is corrected from the RTC. Between reads it
/// counts on from the main crystal: even 50 ppm off, that's 0.2 s an hour,
/// so an hour keeps the shown minute right at one 0.3 ms read.
const RTC_SYNC: Duration = Duration::from_secs(60 * 60);
/// After a look for a card that took this long, `settle_card` doesn't look
/// again: the user waits for Kinda to go off.
const SETTLE: Duration = Duration::from_millis(500);
/// A mounted card that lasts this long is a good one.
const HELD: Duration = Duration::from_secs(3);
/// A look for a card that takes longer than this gets a line in the log: the
/// input poller stops meanwhile.
const SLOW_LOOK: Duration = Duration::from_millis(20);
/// How long a PC still hears that the card is gone, so that it closes the
/// disk by itself: Linux asks every 2 s.
const GONE_GRACE: Duration = Duration::from_millis(2500);
/// How soon a failed read is tried again. Unlike `RTC_SYNC`, which waits for
/// the loop to wake for something else, this wakes it: the clock may be blank
/// till then.
const RTC_RETRY: Duration = Duration::from_secs(60);
/// How soon the panel's rails are switched off again when that failed.
const RAILS_RETRY: Duration = Duration::from_secs(1);

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    #[cfg(feature = "radio-test")]
    radio_test::paint_stack();
    // esp-hal starts the S31 at 160 MHz; text shaping and rasterizing want all 320.
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::max()));

    // The Metalio exposes no UART pins; logs go over the USB-C port.
    esp_log::init_usb!(peripherals);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    #[cfg(feature = "remote")]
    let remote = remote::Remote::start(timg0.wdt);
    // Core 1 helps build panel frames, and sleeps between updates.
    let helper = core1::start(peripherals.CPU_CTRL);

    // The heap is the 16 MB PSRAM; it holds the screen images.
    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);
    // Second, so that everything else still goes to the PSRAM.
    radio::add_heap();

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
    // The touch controller starts while the card, the UI and Home load: the
    // input loop sets it up.
    let settled_at = expander.settled_at();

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
    let noop = esp_hal::dma_loop_buffer!(epd::ROW_BYTES);
    let mut panel = Epd::new(dpi, ckv, frame, noop, spv, xoe, mode);
    // Between updates every frame row is a no-op; `Screen::update` keeps it so.
    panel.frame_mut().fill(epd::NOOP);

    // The SD card: slot 0 on its own pads.
    let sdhost = SdHostController::new(peripherals.SDHOST, SdConfig::default()).expect("SD host config");
    let slot = sdhost.slot::<0>(SlotConfig::default()).expect("SD slot 0").with_clk(peripherals.GPIO24).with_cmd(peripherals.GPIO25)
        .with_data0(peripherals.GPIO20)
        .with_data1(peripherals.GPIO21)
        .with_data2(peripherals.GPIO22)
        .with_data3(peripherals.GPIO23);
    let storage = mount_card(sd::Card::new(slot, sd::take_bounce()), Slot::new(), None, settled_at);
    // Untouched until the user opens the USB drive.
    let usb = usb::Port { controller: peripherals.USB_HS, switch: peripherals.GPIO36 };
    // Off until a job needs it.
    let outside = Outside { usb, radio: radio::Radio::new(peripherals.WIFI) };

    // The frontlight: cool on GPIO6, warm on GPIO7, RMT channels 0 and 2
    // (1 is the panel's CKV).
    let light_config = TxConfig::default().with_idle_level(Level::Low);
    let cool = rmt.tx_channel(peripherals.RMT_CH0, light_config).expect("cool light channel").with_pin(peripherals.GPIO6);
    let warm = rmt.tx_channel(peripherals.RMT_CH2, light_config).expect("warm light channel").with_pin(peripherals.GPIO7);

    // The battery before the first draw, so boot shows it in one update.
    let first_reading = gauge::read(&mut bus);
    log::info!("battery: {first_reading:?}");
    let board = Mutex::new(Board { bus, expander });
    let links = Links {
        events: Channel::new(),
        power: Signal::new(),
        battery: Signal::new(),
        light: light::Wanted::new(),
        holds: Signal::new(),
        updating: Updating::new(),
        private: Private::new(),
        drop_presses: Signal::new(),
        #[cfg(feature = "remote")]
        requests: remote::Requests::new(),
    };
    // In .bss (internal RAM), built in place: 64 KB is too much for the stack.
    static PAIRS: ConstStaticCell<PairTable> = ConstStaticCell::new(PairTable([0; 65536]));
    // Each `Gray` is 415,872 bytes on the heap, the PSRAM: three of them.
    let mut screen = Screen { shown: Gray::new(), next: Gray::new(), ahead: Gray::new(), pairs: PAIRS.take(), helper, rails_off_at: None };
    let started = Instant::now();
    let mut ui = Ui::new(storage);
    log::info!("ui ready in {} ms (state, recent books, covers)", started.elapsed().as_millis());
    // About shows the firmware crate's version: the one release tags carry.
    ui.set_version(env!("CARGO_PKG_VERSION"));
    let key = device_key();
    ui.set_device_id(key.as_ref().map_or_else(|| kinda_net::kosync::device_id(mac()), DeviceKey::device_id));
    ui.set_device_key(key);
    ui.set_battery(first_reading.ok().map(battery_of));
    if first_reading.as_ref().is_ok_and(gauge::Reading::critical) {
        // Too low to boot: save nothing new, sleep before the panel draws.
        log::warn!("battery critical at boot: {first_reading:?}");
        links.power.signal(());
    } else {
        ui.drop_old_part();
    }
    // The saved light comes on before the first draw.
    // Not when the battery is too low to boot: it powers off at once.
    if !links.power.signaled() {
        links.light.signal(ui.light());
    }
    // The saved key holds apply from the first press.
    links.holds.signal(ui.hold_keys());
    join3(
        input_loop(
            &board,
            &boot_key,
            &links,
            #[cfg(feature = "remote")]
            remote,
        ),
        ui_loop(ui, &mut screen, &mut panel, &board, &links, outside, links.power.signaled()),
        light::run(cool, warm, &links.light),
    )
    .await;
}

/// The card's storage, or why there's none (the library then says so).
#[expect(clippy::large_enum_variant, reason = "one value for the whole run")]
enum Card<'d> {
    Mounted(Mounted<'d>),
    /// No card, or none with a FAT volume: Kinda keeps looking for one, and
    /// the USB drive can show a PC one that Kinda can't read.
    Missing(Seeker<'d>),
    /// The USB drive has the card, or had it.
    Lent,
}

/// A mounted card, asked now and then whether it's still in.
struct Mounted<'d> {
    storage: storage::Files<'d>,
    watch: Watch,
    /// When to ask next.
    due: Instant,
    /// When it was mounted, and how the tries before that went.
    since: Instant,
    slot: Slot,
}

impl<'d> Mounted<'d> {
    fn new(storage: storage::SdStorage<'d>, slot: Slot) -> Self {
        let watch = Watch::new();
        Self { storage: storage::files(storage), due: after_ms(watch.idle_ms()), watch, since: Instant::now(), slot }
    }

    /// Asks the card, if it's time to. False once it's gone, also if it's
    /// back already: it has to be mounted again then.
    fn still_there(&mut self) -> bool {
        if self.storage.lost() {
            return false;
        }
        if Instant::now() < self.due {
            return true;
        }
        let there = self.watch.still_there(&mut self.storage, |storage| storage.answers(), |_| false);
        self.due = after_ms(self.watch.idle_ms());
        there
    }
}

/// `ms` from now.
fn after_ms(ms: u32) -> Instant {
    Instant::now() + Duration::from_millis(u64::from(ms))
}

/// Looks for a card in the slot, now and then.
struct Seeker<'d> {
    card: sd::Card<'d>,
    slot: Slot,
    /// The card that was mounted last, if one was.
    last: Option<storage::CardId>,
    /// When to look next.
    due: Instant,
}

impl<'d> Seeker<'d> {
    fn new(card: sd::Card<'d>, slot: Slot, last: Option<storage::CardId>) -> Self {
        Self { card, slot, last, due: after_ms(slot.wait_ms()) }
    }

    /// Looks for a card if it's time to; true if one came.
    fn look(&mut self) -> bool {
        if Instant::now() < self.due {
            return false;
        }
        let started = Instant::now();
        let came = self.slot.look(&mut self.card, sd::Card::answers, sd::Card::probe);
        let took = started.elapsed();
        if came || took > SLOW_LOOK {
            log::info!("sd: looked for a card in {} us, found: {came}", took.as_micros());
        }
        self.due = after_ms(self.slot.wait_ms());
        came
    }
}

impl<'d> Card<'d> {
    /// When `check` has something to do next.
    fn check_at(&self) -> Option<Instant> {
        match self {
            // At once if a read or write found the card gone.
            Card::Mounted(m) => Some(if m.storage.lost() { Instant::now() } else { m.due }),
            Card::Missing(seeker) => Some(seeker.due),
            Card::Lent => None,
        }
    }

    /// Asks a mounted card whether it's still in, or looks for one, if it's
    /// time to. Only while no transfer and no panel update runs.
    fn check(&mut self) -> CardChange<'d> {
        let mut gone = false;
        if let Card::Mounted(m) = self {
            if m.still_there() {
                return CardChange::None;
            }
            gone = true;
            let Card::Mounted(m) = core::mem::replace(self, Card::Lent) else { return CardChange::None };
            let last = Some(m.storage.id());
            let (mut slot, held) = (m.slot, m.since.elapsed() >= HELD);
            // Always the only holder: the disk under it went with the mount.
            let Some(card) = storage::mounted(m.storage).abandon() else { return CardChange::Gone };
            log::warn!("sd: the card is out");
            *self = Card::Missing(if held {
                // Perhaps it's back already.
                Seeker { due: Instant::now(), ..Seeker::new(card, Slot::new(), last) }
            } else {
                // Gone right after it came, perhaps again and again: each
                // round takes a while, so the next one comes later.
                slot.cant_read();
                Seeker::new(card, slot, last)
            });
        }
        let nothing_new = if gone { CardChange::Gone } else { CardChange::None };
        let Card::Missing(seeker) = self else { return nothing_new };
        if !seeker.look() {
            return nothing_new;
        }
        let Card::Missing(Seeker { card, slot, last, .. }) = core::mem::replace(self, Card::Lent) else { return nothing_new };
        match mount_card(card, slot, last, Instant::now()) {
            Card::Mounted(m) => {
                let came = match last {
                    None => Came::First,
                    Some(id) if id.is_same(&m.storage.id()) => Came::Same,
                    Some(_) => Came::Other,
                };
                CardChange::Came(Card::Mounted(m), came)
            }
            missing @ (Card::Missing(_) | Card::Lent) => {
                *self = missing;
                nothing_new
            }
        }
    }

    /// Makes the next `check` ask at once.
    fn check_now(&mut self) {
        match self {
            Card::Mounted(m) => m.due = Instant::now(),
            Card::Missing(seeker) => seeker.due = Instant::now(),
            Card::Lent => {}
        }
    }

    /// Whether files can be read and written, as far as Kinda knows.
    fn usable(&self) -> bool {
        matches!(self, Card::Mounted(m) if !m.storage.lost())
    }

    /// Whether there's a card to share. Looks for one if there was none.
    fn found(&mut self) -> bool {
        match self {
            // `settle_card` asked it just now, and `lend` identifies it again.
            Card::Mounted(m) => !m.storage.lost(),
            Card::Missing(seeker) => seeker.card.init(|| true).inspect_err(|e| log::warn!("usb: no card ({e:?})")).is_ok(),
            Card::Lent => false,
        }
    }

    /// Takes the card out, unmounted, with its size in blocks. If it can't be
    /// shared, only the card, if that's still known.
    fn lend(&mut self) -> Result<(sd::Card<'d>, u32), Option<sd::Card<'d>>> {
        let mut card = match core::mem::replace(self, Card::Lent) {
            Card::Mounted(m) => storage::mounted(m.storage).into_card()?,
            Card::Missing(seeker) => seeker.card,
            Card::Lent => return Err(None),
        };
        // Again, for the size of the card that's in the slot now.
        if let Err(e) = card.init(|| true) {
            log::error!("usb: the card went ({e:?})");
            return Err(Some(card));
        }
        let Some((blocks, last)) = card.blocks().and_then(|n| Some((n, n.checked_sub(1)?))) else { return Err(Some(card)) };
        // A size that's too large would show up only when a PC fills the card.
        match card.read_bounce(last, 1) {
            Ok(()) => Ok((card, blocks)),
            Err(e) => {
                log::error!("usb: the last of {blocks} blocks can't be read ({e:?})");
                Err(Some(card))
            }
        }
    }
}

/// What `Card::check` found.
#[expect(clippy::large_enum_variant, reason = "one short-lived value")]
enum CardChange<'d> {
    None,
    /// The mounted card is out.
    Gone,
    /// A card was mounted. The old mount is gone, and nothing of it was
    /// written. The storage it was found in is `Lent`.
    Came(Card<'d>, Came),
}

impl Storage for Card<'_> {
    fn books(&mut self) -> Result<alloc::vec::Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.books(),
            Card::Missing(_) | Card::Lent => NoCard.books(),
        }
    }

    fn fonts(&mut self) -> Result<alloc::vec::Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.fonts(),
            Card::Missing(_) | Card::Lent => NoCard.fonts(),
        }
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.files(dir, keep, max),
            Card::Missing(_) | Card::Lent => NoCard.files(dir, keep, max),
        }
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.folders(dir, max),
            Card::Missing(_) | Card::Lent => NoCard.folders(dir, max),
        }
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        match self {
            Card::Mounted(m) => m.storage.remove(path),
            Card::Missing(_) | Card::Lent => NoCard.remove(path),
        }
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.size(path),
            Card::Missing(_) | Card::Lent => NoCard.size(path),
        }
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        match self {
            Card::Mounted(m) => m.storage.read_at(path, offset, buf),
            Card::Missing(_) | Card::Lent => NoCard.read_at(path, offset, buf),
        }
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        match self {
            Card::Mounted(m) => m.storage.write(path, data),
            Card::Missing(_) | Card::Lent => NoCard.write(path, data),
        }
    }

    fn append(&mut self, path: &str, at: u64, data: &[u8]) -> Result<(), StorageError> {
        match self {
            Card::Mounted(m) => m.storage.append(path, at, data),
            Card::Missing(_) | Card::Lent => NoCard.append(path, at, data),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        match self {
            Card::Mounted(m) => m.storage.rename(from, to),
            Card::Missing(_) | Card::Lent => NoCard.rename(from, to),
        }
    }

    fn close(&mut self) {
        if let Card::Mounted(m) = self {
            m.storage.close();
        }
    }
}

/// Identifies the card, finds its FAT volume and mounts it. `slot` keeps how
/// earlier tries went, and `last` which card was mounted before.
fn mount_card(mut card: sd::Card<'_>, mut slot: Slot, last: Option<storage::CardId>, settled_at: Instant) -> Card<'_> {
    let started = Instant::now();
    if let Err(e) = card.init(|| Instant::now() >= settled_at) {
        log::warn!("sd: no card ({e:?})");
        // Not by the time it took: at start that includes the wait for the rails.
        if e.is_slow() {
            slot.cant_read();
        }
        return Card::Missing(Seeker::new(card, slot, last));
    }
    let (start, sectors) = match disk::find_volume(&mut card) {
        Ok(disk::Volume::Fat { start, sectors }) => (start, sectors),
        Ok(other) => {
            log::warn!("sd: {other:?} volume; Kinda reads FAT32");
            slot.cant_use();
            return Card::Missing(Seeker::new(card, slot, last));
        }
        Err(e) => {
            log::warn!("sd: reading the partition table failed ({e:?})");
            slot.cant_read();
            return Card::Missing(Seeker::new(card, slot, last));
        }
    };
    match storage::SdStorage::mount(card, start, sectors) {
        Ok(s) => {
            log::info!("sd: mounted in {} ms", started.elapsed().as_millis());
            Card::Mounted(Mounted::new(s, slot))
        }
        Err((e, card)) => {
            log::warn!("sd: mount failed ({e:?})");
            if matches!(e, fatfs::Error::Io(_)) {
                slot.cant_read();
            } else {
                slot.cant_use();
            }
            card.map_or(Card::Lent, |card| Card::Missing(Seeker::new(card, slot, last)))
        }
    }
}

/// The I²C bus and the expander, shared by the input poller and the panel's
/// power sequence.
struct Board {
    bus: Bus,
    expander: Expander,
}

impl Board {
    /// `Expander::set` on this bus.
    fn set(&mut self, mask: u16, value: u16) -> Result<(), I2cError> {
        self.expander.set(&mut self.bus, mask, value)
    }

    /// `Expander::inputs` on this bus.
    fn inputs(&mut self) -> Result<u16, I2cError> {
        self.expander.inputs(&mut self.bus)
    }
}

type Shared<T> = Mutex<NoopRawMutex, T>;
type Events = Channel<NoopRawMutex, Event, 16>;
/// Raised by the input loop when POWER is held: the UI loop saves, then cuts power.
type PowerOff = Signal<NoopRawMutex, ()>;
/// The latest battery reading, `None` if the gauge didn't answer.
type BatterySignal = Signal<NoopRawMutex, Option<gauge::Reading>>;
/// The keys with a press and a hold set in Controls (`Ui::hold_keys`): the
/// latest set wins, as a `Signal` keeps only the last value.
type HoldKeys = Signal<NoopRawMutex, KeySet>;

/// Which presses the input loop drops after a stretch with no polls.
#[derive(Clone, Copy, Debug)]
enum Dropped {
    /// A job behind the "Loading" popup ran: what's pressed was aimed at the
    /// popup, but holding POWER still sleeps.
    AllButPowerHold,
    /// A power cut failed: even POWER's hold would restart the device.
    All,
}

/// What the loops tell each other.
struct Links {
    /// Input loop to UI loop: gestures.
    events: Events,
    /// Input loop (POWER held) or a critical battery to UI loop.
    power: PowerOff,
    /// Input loop to UI loop: battery readings.
    battery: BatterySignal,
    /// UI loop to the frontlight task.
    light: light::Wanted,
    /// UI loop to input loop: which keys act on release.
    holds: HoldKeys,
    /// UI loop to input loop: a panel update is running.
    updating: Updating,
    /// UI loop to input loop: the user types a password, so the log mustn't
    /// say where the taps go.
    private: Private,
    /// UI loop to input loop: something just ran with no polls in it.
    drop_presses: Signal<NoopRawMutex, Dropped>,
    /// Input loop to UI loop: what the remote control asks for beyond input.
    #[cfg(feature = "remote")]
    requests: remote::Requests,
}

/// Whether a panel update is running. While it is, the input loop leaves the
/// gauge and the charger alone: a gauge read takes 3.3 ms on the bus
/// (measured), far more than the `POLL_US` the poller gets once per phase
/// inside the scan, so one that lands in an update starts a phase late.
///
/// A `Cell` behind a `NoopRawMutex` blocking mutex: both loops run on one
/// executor (joined in `main`), so the lock is never contended. A `Signal`
/// wouldn't do: reading it takes the value.
struct Updating(blocking_mutex::Mutex<NoopRawMutex, Cell<bool>>);

impl Updating {
    const fn new() -> Self {
        Self(blocking_mutex::Mutex::new(Cell::new(false)))
    }

    fn running(&self) -> bool {
        self.0.lock(Cell::get)
    }

    /// Marks an update as running until the returned guard drops, so the
    /// mark clears on every way out of the update, even a dropped future.
    fn start(&self) -> UpdateRunning<'_> {
        self.0.lock(|c| c.set(true));
        UpdateRunning(self)
    }
}

/// Whether the user types a password. The log then says nothing of touches
/// (their places are the password), of what part of the screen changed (the
/// caret moves by the width of each letter), or of how many there were. A
/// `Cell` in a lock, as `Updating` is.
struct Private(blocking_mutex::Mutex<NoopRawMutex, Cell<bool>>);

impl Private {
    const fn new() -> Self {
        Self(blocking_mutex::Mutex::new(Cell::new(false)))
    }

    fn on(&self) -> bool {
        self.0.lock(Cell::get)
    }

    /// Logs `event` and what `became` of it, if that's nobody's secret.
    /// Every line with an event goes through here.
    fn log(&self, level: log::Level, event: Event, became: core::fmt::Arguments<'_>) {
        if !self.on() {
            log::log!(level, "{event:?}{became}");
        }
    }

    /// Call it with each change of screen, before drawing it.
    fn follow<S: Storage>(&self, ui: &Ui<S>) {
        self.0.lock(|private| private.set(ui.types_secret()));
    }
}

/// Clears `Updating` when dropped.
struct UpdateRunning<'a>(&'a Updating);

impl Drop for UpdateRunning<'_> {
    fn drop(&mut self) {
        self.0.0.lock(|c| c.set(false));
    }
}

/// The chip's MAC address.
fn mac() -> [u8; 6] {
    let mut mac = [0; 6];
    for (to, from) in mac.iter_mut().zip(esp_hal::efuse::base_mac_address().as_bytes()) {
        *to = *from;
    }
    mac
}

/// What seals passwords on the SD card: from the chip's factory id, which
/// never leaves the device. The log says only whether the chip has one.
fn device_key() -> Option<DeviceKey> {
    use esp_hal::efuse;
    let key = DeviceKey::from_chip(efuse::read_field_le(efuse::OPTIONAL_UNIQUE_ID), mac());
    if key.is_none() {
        log::warn!("the chip has no id of its own: passwords won't be saved");
    }
    #[cfg(feature = "radio-test")]
    log::info!("radio test: the chip has an id of its own: {}", key.is_some());
    key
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

/// What the UI shows of a reading: the charging icon while USB is in,
/// charging or full.
fn battery_of(r: gauge::Reading) -> Battery {
    Battery { percent: r.percent, charging: r.usb }
}

/// After a panic (esp-backtrace calls this once it has logged it): turn the
/// gate driver off, XOE (GPIO18) and MODE (GPIO19) low, so no pixel keeps
/// the voltage of a phase cut short, then restart. Boot powers the panel's
/// rails off.
#[unsafe(no_mangle)]
fn custom_halt() -> ! {
    // SAFETY: nothing else runs after a panic; writing the clear-bits
    // register only drives the two pins low.
    let gpio = unsafe { &*esp32s31::GPIO::ptr() };
    // SAFETY: any value is valid for the clear-bits register; bits 18 and 19 are XOE and MODE.
    gpio.out_w1tc().write(|w| unsafe { w.bits((1 << 18) | (1 << 19)) });
    // SAFETY: any value is valid for the set-bits register; bit 4 of the second bank is
    // GPIO36, which routes USB-C to the log and flashing. No effect unless a USB drive drives it.
    gpio.out1_w1ts().write(|w| unsafe { w.bits(1 << (36 - 32)) });
    esp_hal::system::software_reset()
}

/// One gate row on the bus, in µs: 338 clocks at 20 MHz.
const ROW_US: f32 = 16.9;
/// The panel's timing for `schedule::phase_period`: `Dpi::send` takes about
/// 6 µs, then the LCD sends `epd::BLANK_ROWS` (51 µs), plus 23 µs of margin; and 100 µs for interrupts and timer
/// jitter.
const TIMING: Timing = Timing { row_us: ROW_US, lead_us: 80, jitter_us: 100 };
/// How long the input poller holds core 0 when it polls during a scan: an
/// I²C read of the keys and one of touch, at most 0.23 ms each (measured).
/// The gauge and the charger wait for the update to end (see `Updating`).
/// A log line for a gesture can hold it longer; then core 1 takes more of
/// the rows, and a frame that ends late delays the next phase, which still
/// drives a whole period.
const POLL_US: u32 = 460;
/// Time `wait_until` must have left before it yields to the poller. At
/// the 12 ms floor a scan leaves about 130 µs, so the poller runs inside the
/// scans instead (`Poll::Yield`, `Epd::scan_polling`).
const POLL_SPARE_US: u32 = 1_500;
/// A phase that starts this late gets a warning in the log.
const LATE_WARN_US: u64 = 500;

/// Waits until `at`: yields to the input poller while there's room for a
/// poll, then spins, so a poll never pushes a phase late.
async fn wait_until(at: Instant) {
    while Instant::now() + Duration::from_micros(u64::from(POLL_SPARE_US)) < at {
        yield_now().await;
    }
    while Instant::now() < at {
        core::hint::spin_loop();
    }
}

/// What the panel shows, the image to show next, the next page drawn ahead
/// of its turn, and the lookup table that turns them into frames.
struct Screen {
    shown: Gray,
    next: Gray,
    /// What `Ui::prerender` draws between inputs, swapped in for `next` when
    /// `Ui::take_prerendered` says the turn shows it. 415,872 bytes in PSRAM
    /// (rule 2.2): read once per turn by `changed_rows` and the update, as
    /// `next` is, so it needn't be in internal RAM.
    ahead: Gray,
    pairs: &'static mut PairTable,
    /// Core 1, which builds half of every frame.
    helper: core1::Helper,
    /// Switching the rails off failed, so they may still be on: when to try
    /// again.
    rails_off_at: Option<Instant>,
}

impl Screen {
    /// Powers the panel, turns `shown` into `next` with `update` (its
    /// phases from `Update::phases`), and powers it off again. Only after
    /// `Outcome::Shown` is `shown` the new image. A scan that fails ends the
    /// update at once, so the gate driver and the rails go off.
    ///
    /// A pixel holds its last scan's voltage until it's scanned again, so a
    /// phase drives from its scan to the next one. Every phase therefore
    /// starts a fixed period after the last: a scan, or the time a frame
    /// takes to build if that's longer. The next phase's frame is built row
    /// by row behind the scan on both cores, and the input poller runs once
    /// per scan while core 1 builds the table.
    async fn update(
        &mut self,
        panel: &mut Epd<'_>,
        board: &Shared<Board>,
        links: &Links,
        update: Update,
    ) -> Outcome {
        // Named, not `_`: a `_` pattern drops the guard at once.
        let _running = links.updating.start();
        let started = Instant::now();
        let phases = update.phases(&self.shown, &self.next);
        let (drive, rows, chunks) = update.into_parts();
        let (all_phases, skip) = drive.waveform();
        let from_phase = phases.start;
        // Both helpers return a range inside the waveform. If one ever
        // didn't, the whole waveform still shows `next`.
        let waveform = all_phases.get(phases.clone()).unwrap_or_else(|| {
            log::error!("phases {phases:?} outside the {} of the waveform", all_phases.len());
            all_phases
        });
        // A region that holds a change always has a phase (every table a
        // `Drive` uses drives every change); with none, there's nothing to show.
        if waveform.is_empty() {
            self.shown.copy_rows(&self.next, rows);
            return Outcome::Shown;
        }
        // Core 1 wakes now, so it's spinning by the first frame: waking
        // takes up to a scheduler tick, the rails some ms.
        let mut awake = self.helper.wake();
        #[cfg(feature = "remote")]
        remote::hold_update().await;
        let powered = tps::power_on(board).await;
        let mut period = Duration::from_ticks(0);
        let mut times = BuildTimes {
            driven: 0,
            white: 0,
            first_table: Duration::from_ticks(0),
            first: Duration::from_ticks(0),
            table_max: Duration::from_ticks(0),
            rewritten_max: Duration::from_ticks(0),
            tables: 0,
            cores: None,
        };
        let outcome = match powered {
            Ok(_) => {
                panel.output_on();
                // `shown` keeps the image from before the clear: the pass
                // after it lightens that image's ink.
                let cleared = if drive == Drive::Full { panel.clear().await } else { Ok(()) };
                let driven = match cleared {
                    Ok(()) => {
                        let frames_of = (&self.shown, &self.next, &mut *self.pairs);
                        Self::drive_phases(frames_of, &mut awake, panel, waveform, skip, rows.clone(), chunks.clone(), &mut times).await
                    }
                    Err(e) => Err(e),
                };
                panel.output_off();
                // Back to all no-ops, so the next update writes only its own rows.
                // A clear that failed left the whole frame, which `Full` covers.
                panel.frame_mut()[rows.start * epd::ROW_BYTES..rows.end * epd::ROW_BYTES].fill(epd::NOOP);
                match driven {
                    Ok(took) => {
                        period = took;
                        self.shown.copy_rows(&self.next, rows.clone());
                        Outcome::Shown
                    }
                    Err(e) => {
                        log::error!("epd: scan failed: {e:?}");
                        Outcome::Lost
                    }
                }
            }
            Err(e) => {
                log::error!("tps: power on failed: {e:?}");
                Outcome::NotDriven
            }
        };
        // Core 1 back to sleep: it leaves the images alone from here.
        drop(awake);
        self.rails_off(board).await;
        #[cfg(feature = "remote")]
        remote::update_ended();
        // One line per update: the old text first, so greps for it still match.
        // The build fields are zero when the panel didn't power on, the period
        // also when a scan failed.
        let BuildTimes { driven, white, first_table, first, table_max, rewritten_max, tables, cores } = times;
        let cores = match cores {
            None => 0,
            Some(Cores::One) => 1,
            Some(Cores::Two) => 2,
        };
        if links.private.on() {
            return outcome;
        }
        log::info!(
            "{drive:?} update of gate rows {rows:?}, chunks {chunks:?} in {} ms ({} phases from {from_phase}, of {} us); \
             frames: {driven} driven and {white} white chunks, first frame {} us (table {} us), \
             later tables up to {} us, rows rewritten up to {} us after the planned phase start; \
             {tables} tables on {cores} cores",
            started.elapsed().as_millis(),
            waveform.len(),
            period.as_micros(),
            first.as_micros(),
            first_table.as_micros(),
            table_max.as_micros(),
            rewritten_max.as_micros()
        );
        if let Some(gap) = panel.take_clock_gap() {
            log::info!("the gate clock ran {} to {} ns after the LCD's start", gap.start(), gap.end());
        }
        outcome
    }

    /// Switches the panel's rails off. If that fails, `rails_off_at` says
    /// when to call it again (rule 1.9: they mustn't stay on).
    async fn rails_off(&mut self, board: &Shared<Board>) {
        self.rails_off_at = match tps::power_off(board).await {
            Ok(()) => None,
            Err(e) => {
                log::error!("tps: power off failed: {e:?}");
                Some(Instant::now() + RAILS_RETRY)
            }
        };
    }

    /// `rails_off` again, if it failed and it's time to.
    async fn finish_rails_off(&mut self, board: &Shared<Board>) {
        if self.rails_off_at.is_some_and(|at| Instant::now() >= at) {
            self.rails_off(board).await;
        }
    }

    /// The phases of `update` with the panel powered and the gate driver
    /// on: the first frame, timed row by row to set the period between
    /// phases, then every phase in `waveform`, each next frame rebuilt on
    /// both cores behind the scan. Fills the frame parts of `times` and
    /// returns the period. Stops at the first scan that fails.
    #[expect(clippy::too_many_arguments, reason = "the update's parts, split from `Screen` so core 1's guard can borrow its own")]
    async fn drive_phases(
        frames_of: (&Gray, &Gray, &mut PairTable),
        awake: &mut core1::Awake<'_>,
        panel: &mut Epd<'_>,
        waveform: &'static [waveform::Phase],
        skip: Skip,
        rows: Range<usize>,
        chunks: Range<usize>,
        times: &mut BuildTimes,
    ) -> Result<Duration, ScanError> {
        let Some(first_frame) = waveform.first() else { return Ok(Duration::from_ticks(0)) };
        let (old, new, pairs) = frames_of;
        let active = old.active(new, rows.clone(), chunks, skip);
        let mut frames = core1::Frames::new(awake, old, new, &active, pairs, rows.start, skip);
        // The first frame on both cores, timing each row: the period between
        // phases follows from how the rewrite behind a scan will go.
        let built = Instant::now();
        frames.build(first_frame, &panel.idle_rows(rows.clone()), Timed::Yes, Poll::No).await;
        times.first = built.elapsed();
        times.first_table = Duration::from_micros(u64::from(frames.table_us()));
        times.tables = 1;
        // Decided by the first frame's build.
        let cores = frames.cores().unwrap_or(Cores::One);
        times.cores = Some(cores);
        let period_us = schedule::phase_period(frames.row_costs(rows.clone()), rows.start, frames.table_us(), POLL_US, cores, &TIMING);
        let period = Duration::from_micros(u64::from(period_us));
        let mut start = Instant::now();
        let mut late = Duration::from_ticks(0);
        for (i, phase) in waveform.iter().enumerate() {
            wait_until(start).await;
            let planned = start;
            let began = Instant::now();
            late = late.max(began - planned);
            // A phase that begins late still drives a whole period.
            start = Instant::from_micros(schedule::next_start(planned.as_micros(), began.as_micros(), period_us));
            match waveform.get(i + 1) {
                Some(next) if next != phase => {
                    times.tables = times.tables.saturating_add(1);
                    panel.scan_rewriting(rows.clone(), async |writer| frames.build(next, writer, Timed::No, Poll::Yield).await).await?;
                    times.table_max = times.table_max.max(Duration::from_micros(u64::from(frames.table_us())));
                    // From the phase's planned start: a late start eats the slack too.
                    times.rewritten_max = times.rewritten_max.max(planned.elapsed());
                }
                // The frame repeats: core 1 isn't needed, and the poller gets its turn.
                _ => panel.scan_polling().await?,
            }
        }
        // End the last phase's drive if it drives.
        if waveform.last().is_some_and(|p| p.iter().flatten().any(|&b| b != 0)) {
            wait_until(start).await;
            panel.scan_noop().await?;
        }
        if late > Duration::from_micros(LATE_WARN_US) {
            log::warn!("a phase started {} us late; it still drove a whole period", late.as_micros());
        }
        // Counted after the phases: inside the first frame it would
        // lengthen the period it explains (16 KB of PSRAM masks).
        (times.driven, times.white) = (active.driven_chunks(), active.white_chunks());
        Ok(period)
    }
}

/// Where one update's frame building goes, for its update log line: the
/// phase period follows the first frame's build, and a later phase can't
/// start before its rows are rewritten. Timed per phase, never per row: an
/// `Instant::now` per row would slow the rewrite it measures.
struct BuildTimes {
    /// Chunks `phase_row` computes from the images, and chunks it fills
    /// with the fixed white word (`image::Active`).
    driven: u32,
    white: u32,
    /// The first frame's `PairTable::build`, and the whole first frame
    /// (that table and every row).
    first_table: Duration,
    first: Duration,
    /// The slowest `PairTable::build` of a later phase.
    table_max: Duration,
    /// The latest a phase's rewrite ended, from the phase's planned start:
    /// the scan (about 11.6 ms) or the rows behind it, whichever ends last.
    /// Above the period, the next phase started late.
    rewritten_max: Duration,
    /// `PairTable` builds: one per phase that differs from the one before.
    tables: u32,
    /// The cores that built the frames: two unless core 1 didn't wake;
    /// `None` when no frame ran (the rails didn't power on).
    cores: Option<Cores>,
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
/// and asks the UI loop to power off when POWER is held for 2 s.
async fn input_loop(
    board: &Shared<Board>,
    boot_key: &Input<'_>,
    links: &Links,
    #[cfg(feature = "remote")] mut remote: remote::Remote,
) -> ! {
    let Links { events, power, battery, updating, .. } = links;
    // Usually past by now. The lock isn't held for the wait, so the UI loop
    // can draw.
    let settled_at = board.lock().await.expander.settled_at();
    Timer::at(settled_at).await;
    {
        let mut b = board.lock().await;
        // Expect 0x19 IMU, 0x20 expander, 0x38 touch, 0x51 RTC, 0x55 gauge, 0x6B charger.
        // The TPS65185 (0x68) stays silent until its WAKEUP pin goes high.
        i2c_scan(&mut b.bus, "after rails");
        if let Err(e) = board::touch_init(&mut b.bus) {
            log::warn!("touch init failed: {e:?}");
        }
    }
    let mut gestures = Gestures::new();
    // POWER counts as down until a read says otherwise: if the first read
    // fails, the hold that woke the device mustn't look like a new press.
    let mut inputs = Inputs::default();
    inputs.set_pressed(Key::Power, true);
    // When the charger and the gauge were last read; `None`: read now.
    let mut usb_read: Option<Instant> = None;
    // Read once before the first draw.
    let mut gauge_read = Some(Instant::now());
    let mut usb = None;
    let mut usb_failed = false;
    let mut power_down_since: Option<Instant> = None;
    // The UI loop was asked to power off during this hold.
    let mut requested = false;
    // POWER was already down at the first read (held to wake the device):
    // that hold counts for nothing until it's released.
    let mut first = true;
    let mut boot_hold = false;
    loop {
        {
            let mut b = board.lock().await;
            let Board { bus, expander } = &mut *b;
            inputs = read_inputs(bus, expander, boot_key, &inputs);
            if first {
                first = false;
                boot_hold = inputs.is_pressed(Key::Power);
            }
            if boot_hold {
                boot_hold = inputs.is_pressed(Key::Power);
            } else if inputs.is_pressed(Key::Power) {
                let since = *power_down_since.get_or_insert_with(Instant::now);
                let held = since.elapsed();
                if held > Duration::from_secs(2) && !requested {
                    // The UI loop saves the reading position, then cuts power.
                    log::info!("power off requested");
                    power.signal(());
                    requested = true;
                } else if held > FORCE_OFF {
                    // The UI loop didn't get there (stuck in a panel update or
                    // a card wait): cut power anyway, unsaved.
                    log::warn!("forced power off");
                    expander.power_off(bus).await;
                    power_down_since = None;
                }
            } else {
                power_down_since = None;
                requested = false;
            }
            // A read that falls due during a panel update runs in the first
            // poll with no update running. The UI loop acts on a reading (the
            // plug-in toast, a critical battery) only between updates anyway.
            // Updates back to back (taps queued faster than the panel
            // updates) hold the reads off until they stop: reading during a
            // phase would start it late again.
            let busy = updating.running();
            if !busy && usb_read.is_none_or(|at| at.elapsed() >= USB_POLL) {
                usb_read = Some(Instant::now());
                match gauge::usb(bus) {
                    Ok(now) => {
                        if usb.is_some_and(|was| was != now) {
                            // Plugged or unplugged: read the gauge now, for the toast.
                            gauge_read = None;
                        }
                        usb = Some(now);
                        usb_failed = false;
                    }
                    // Once per run of failures: plug-ins then show only with the gauge poll.
                    Err(e) if !usb_failed => {
                        log::warn!("charger read failed: {e:?}");
                        usb_failed = true;
                    }
                    Err(_) => {}
                }
            }
            if !busy && gauge_read.is_none_or(|at| at.elapsed() >= GAUGE_POLL) {
                gauge_read = Some(Instant::now());
                let reading = gauge::read(bus);
                match &reading {
                    Ok(r) => log::info!("battery: {r:?}"),
                    Err(e) => log::warn!("battery read failed: {e:?}"),
                }
                battery.signal(reading.ok());
            }
        }
        if let Some(holds) = links.holds.try_take() {
            gestures.set_holds(holds);
        }
        let emit = |event| {
            links.private.log(log::Level::Info, event, format_args!(""));
            // Losing a `LongPressEnd` here would let a held - or + step on to
            // the end of its range, or to the next input. It takes 16 events
            // queued during one panel update, so it isn't handled further.
            if events.try_send(event).is_err() {
                links.private.log(log::Level::Warn, event, format_args!(" dropped: the event queue is full"));
            }
        };
        let now_ms = Instant::now().as_millis();
        gestures.set_updating(updating.running());
        #[cfg(feature = "remote")]
        remote.poll(links);
        match links.drop_presses.try_take() {
            Some(Dropped::AllButPowerHold) => gestures.drop_presses(inputs, now_ms, emit),
            Some(Dropped::All) => gestures.drop_all(inputs, now_ms),
            None => gestures.update(inputs, now_ms, emit),
        }
        Timer::after(POLL).await;
    }
}

/// Passes settings that changed since `light` and `holds` to the tasks that
/// apply them. The light changes before the panel shows the new value; a
/// Controls pick may give a button a hold, or take it away.
async fn pass_settings<S: Storage>(ui: &Ui<S>, links: &Links, light: &mut Light, holds: &mut KeySet) {
    if ui.light() != *light {
        *light = ui.light();
        links.light.signal(*light);
        // Let the frontlight task apply it before the draw.
        yield_now().await;
    }
    if ui.hold_keys() != *holds {
        *holds = ui.hold_keys();
        links.holds.signal(*holds);
    }
}

/// Keeps the UI's clock and the RTC together. Only the UI loop runs it,
/// between draws, so it never touches the bus during a panel update.
struct Clock {
    /// When the RTC is read next.
    due: Instant,
    /// The last read failed: logged once per run of failures.
    failed: bool,
}

impl Clock {
    /// Due at once: the first draw already shows the time.
    fn new() -> Self {
        Self { due: Instant::now(), failed: false }
    }

    /// When to wake the loop for another try, while reads fail.
    fn retry_at(&self) -> Option<Instant> {
        self.failed.then_some(self.due)
    }

    /// Writes the time the user just set, if any, and reads the RTC when
    /// it's due. Two short blocking transfers at most, 1 ms.
    async fn run<S: Storage>(&mut self, ui: &mut Ui<S>, board: &Shared<Board>) {
        if let Some(at) = ui.take_clock_request() {
            let written = rtc::write(&mut board.lock().await.bus, at);
            match &written {
                Ok(()) => log::info!("rtc: set to {at:?}"),
                Err(e) => log::warn!("rtc: setting {at:?} failed: {e:?}"),
            }
            ui.tick(Instant::now().as_millis());
            ui.clock_written(written.is_ok());
        }
        if Instant::now() < self.due {
            return;
        }
        let read = rtc::read(&mut board.lock().await.bus);
        ui.tick(Instant::now().as_millis());
        match read {
            Ok(time) => {
                log::info!("rtc: {time:?}");
                self.failed = false;
                // Unset after it was set: the UI's own count is still good.
                if let Some(time) = time {
                    ui.sync_time(time);
                }
            }
            Err(e) => {
                if !self.failed {
                    log::warn!("rtc: read failed, keeping the last time: {e:?}");
                }
                self.failed = true;
            }
        }
        self.due = Instant::now() + if self.failed { RTC_RETRY } else { RTC_SYNC };
    }
}

/// What the UI loop shows things on, and what it last told the other loops.
struct View<'a, 'p> {
    screen: &'a mut Screen,
    panel: &'a mut Epd<'p>,
    board: &'a Shared<Board>,
    links: &'a Links,
    /// The first update clears the panel, and so does the one after a scan
    /// that failed; the others follow the UI's refresh.
    drives: Drives,
    /// An update that failed, and when to try it again.
    missed: Missed,
    light: Light,
    holds: KeySet,
}

impl View<'_, '_> {
    /// Passes changed settings on, draws what changed and shows it, then
    /// saves. A change whose update failed is shown later: at `retry_at`, or
    /// with what's drawn next.
    ///
    /// Returns whether the panel caught up after a failed update. The caller
    /// then goes round again: what was queued has been handled.
    async fn redraw<S: Storage>(&mut self, ui: &mut Ui<S>) -> bool {
        let Self { screen, panel, board, links, drives, missed, light, holds } = self;
        links.private.follow(ui);
        screen.finish_rails_off(board).await;
        pass_settings(ui, links, light, holds).await;
        let drawn = Instant::now();
        // Going to sleep (a critical battery at boot): don't spend the cell on a draw.
        let drew = if links.power.signaled() { None } else { draw(ui, screen) };
        let drew_change = drew.map(|(refresh, how)| {
            let (ms, how) = (drawn.elapsed().as_millis(), how.label());
            if !links.private.on() {
                log::info!("{:?}: {refresh:?}, drawn in {ms} ms{how}", ui.screen());
            }
            match refresh {
                Refresh::Partial => Change::Partial,
                Refresh::LookupClosed => Change::LookupClosed(lookup_close()),
                Refresh::Screen => Change::Screen,
                Refresh::Clean => Change::Clean,
                Refresh::Turn => Change::Turn,
            }
        });
        // Not on the way to sleep: the lock screen comes next.
        let change = if links.power.signaled() { None } else { missed.take_due(drew_change, Instant::now().as_millis()) };
        let mut caught_up = false;
        if let Some(change) = change {
            let update = drives.plan(&screen.shown, &screen.next, change, |since| ui.display().full_due(since));
            let shown = match update {
                Some(update) => {
                    let drive = update.drive();
                    let outcome = screen.update(panel, board, links, update).await;
                    drives.ended(change, drive, outcome);
                    outcome == Outcome::Shown
                }
                // The panel shows this image already.
                None => true,
            };
            if shown {
                caught_up = missed.shown();
            } else {
                missed.failed(change, Instant::now().as_millis());
                ui.stop_repeat();
            }
        }
        if drew_change.is_some() {
            ui.persist();
        }
        if caught_up {
            log::info!("the panel shows the last screen again");
            self.drop_unseen(ui);
        }
        caught_up
    }

    /// Whether the panel shows the last screen drawn, and its rails are off.
    fn settled(&self) -> bool {
        !self.missed.is_behind() && self.screen.rails_off_at.is_none()
    }

    /// When to call `redraw` again for an update that failed, or for rails
    /// that didn't go off.
    fn retry_at(&self) -> Option<Instant> {
        self.missed.try_at_ms().map(Instant::from_millis).into_iter().chain(self.screen.rails_off_at).min()
    }

    /// After the panel caught up: inputs from before that aimed at an older
    /// image, those queued and those of a finger or key that's still down.
    fn drop_unseen<S: Storage>(&self, ui: &mut Ui<S>) {
        self.links.drop_presses.signal(Dropped::AllButPowerHold);
        while let Ok(event) = self.links.events.try_receive() {
            if event.counts_unseen() {
                ui.handle(event);
            } else {
                self.links.private.log(log::Level::Info, event, format_args!(" dropped: the panel showed an older screen"));
            }
        }
    }

    /// Passes `event` to the UI, and says how long a word took to look up: a
    /// long press that found one put its panel up. While the panel is behind,
    /// an input only has the missed update tried again.
    fn handle<S: Storage>(&mut self, ui: &mut Ui<S>, event: Event) {
        if self.missed.is_behind() && !event.counts_unseen() {
            self.links.private.log(log::Level::Info, event, format_args!(" dropped: the panel shows an older screen"));
            self.missed.input();
            return;
        }
        let from = matches!(event, Event::LongPress(_)).then(|| (Instant::now(), ui.screen()));
        ui.handle(event);
        if let Some((started, before)) = from
            && ui.screen() != before
            && ui.lookup().is_some()
        {
            log::info!("a word looked up in {} ms", started.elapsed().as_millis());
        }
    }

    /// Before a job starts: drops the touches made while the panel drew the
    /// screen that says what runs. They still aimed at `shown`, the one
    /// before: Cancel is where that one had a network's row, so a double tap
    /// would stop the job. A HOME that's let go and holding POWER count, and
    /// may call the job off.
    async fn drop_aimed<S: Storage>(&mut self, ui: &mut Ui<S>, shown: Seen) {
        self.links.drop_presses.signal(Dropped::AllButPowerHold);
        // The input loop drops them at its next poll. Left to run only once
        // the radio is on, which blocks it for 0.1 s, it would drop a tap on
        // the Cancel that's up by then.
        Timer::after(2 * POLL).await;
        self.handle_queued(ui, shown);
    }

    /// Handles the events that queued during the update, but for those aimed
    /// at something `shown` had and that's gone (`Seen::drops`).
    fn handle_queued<S: Storage>(&mut self, ui: &mut Ui<S>, shown: Seen) {
        while !self.links.power.signaled()
            && !ui.wants_sleep()
            && let Ok(event) = self.links.events.try_receive()
        {
            if let Some(why) = shown.drops(&ui.seen(), event) {
                self.links.private.log(log::Level::Info, event, format_args!(" dropped: {why}"));
                continue;
            }
            self.handle(ui, event);
        }
    }
}

/// How closing the dictionary's panel is driven. The remote control can pick
/// another way, to compare them on the panel.
fn lookup_close() -> Close {
    #[cfg(feature = "remote")]
    return remote::lookup_close();
    #[cfg(not(feature = "remote"))]
    Close::default()
}

/// What connects Kinda to other devices.
struct Outside<'d> {
    usb: usb::Port<'d>,
    radio: radio::Radio,
}

/// Draws the UI and shows it on the panel, then waits for events. Events
/// that queue up during a panel update are all handled before the next draw.
async fn ui_loop(
    mut ui: Ui<Card<'_>>,
    screen: &mut Screen,
    panel: &mut Epd<'_>,
    board: &Shared<Board>,
    links: &Links,
    Outside { usb: usb_port, mut radio }: Outside<'_>,
    // The battery is already too low: power off without the lock screen.
    mut critical: bool,
) -> ! {
    let Links { events, power, battery, .. } = links;
    let mut view = View { screen, panel, board, links, drives: Drives::new(), missed: Missed::new(SCREEN_WAITS_MS), light: ui.light(), holds: ui.hold_keys() };
    let mut usb_port = Some(usb_port);
    let mut clock = Clock::new();
    // What was shown before the screen last changed by itself.
    let mut before: Option<Seen> = None;
    // What was shown before the user's last change of the screen.
    let mut aimed: Option<Seen> = None;
    loop {
        clock.run(&mut ui, board).await;
        // POWER pressed, or the sleep time passed: go the power-off way.
        if ui.wants_sleep() && !power.signaled() {
            power.signal(());
        }
        if view.redraw(&mut ui).await {
            continue;
        }
        if ui.wants_drive() && !power.signaled() {
            usb_drive(&mut ui, &mut view, &mut usb_port, &mut critical).await;
            // Only without a card, which the screen has to say, or to sleep.
            continue;
        }
        // Only once the panel shows what runs, with its rails off: neither is
        // tried again while the job runs.
        if !power.signaled()
            && view.settled()
            && ui.net_waits()
        {
            if let Some(aimed) = aimed.take() {
                view.drop_aimed(&mut ui, aimed).await;
            }
            let running = ui.net_waits().then(|| ui.seen());
            if let Some(job) = ui.take_net_job() {
                before = Some(match &job {
                    Job::Serve { .. } | Job::Fonts { .. } => serve_files(&mut ui, &mut view, &mut radio, &job, &mut critical).await,
                    Job::Look | Job::Join(_) | Job::Time { .. } | Job::Sync { .. } => net_job(&mut ui, &mut view, &mut radio, &job, &mut critical).await,
                });
            } else {
                // It can't start, and a screen that says why replaces the
                // one that was up: taps on its Cancel aren't for the new one.
                before = running;
            }
            // Without a job there's something to draw: why there's none, or
            // what an input just changed.
            continue;
        }
        // The panel took 0.3 s to show a change the user didn't ask for (the
        // dictionary's answer, a card, a dialog): touches made meanwhile
        // aimed at what was there before.
        if let Some(before) = before.take()
            && !before.same_screen(&ui.seen())
        {
            links.drop_presses.signal(Dropped::AllButPowerHold);
            view.handle_queued(&mut ui, before);
            continue;
        }
        // Idle until the next input, and only with none queued. The draw
        // doesn't yield: the input poller stops for it (50 to 85 ms on a
        // text page), as it does for any draw, so a tap that starts and
        // ends inside it is missed. A forward turn gains that draw back.
        draw_ahead(&mut ui, view.screen, !power.signaled() && events.is_empty());
        // What the user sees: a tap aims at the screen and any overlay on it.
        let shown = ui.seen();
        let check_at = ui.storage_mut().check_at();
        let retry_at = view.retry_at();
        let deadline = async {
            match ui.deadline().map(Instant::from_millis).into_iter().chain(clock.retry_at()).chain(check_at).chain(retry_at).min() {
                Some(at) => Timer::at(at).await,
                None => core::future::pending().await,
            }
        };
        #[cfg(feature = "remote")]
        let deadline = async {
            select(deadline, links.requests.ready_to_receive()).await;
        };
        // Power-off first: it mustn't wait behind queued events.
        let woke = select4(power.wait(), events.receive(), battery.wait(), deadline).await;
        ui.tick(Instant::now().as_millis());
        match woke {
            Either4::Third(reading) => {
                take_reading(&mut ui, links, reading, &mut critical);
                before = Some(shown);
                continue;
            }
            Either4::Fourth(()) => {
                before = Some(shown);
                #[cfg(feature = "remote")]
                if let Ok(request) = links.requests.try_receive() {
                    if remote::restarts(&request) {
                        save_all(&mut ui);
                    }
                    remote::serve(&mut ui, request);
                    continue;
                }
                if ui.storage_mut().check_at().is_some_and(|at| Instant::now() >= at) {
                    check_card(&mut ui, links, shown);
                    continue;
                }
                background_work(&mut ui, &mut view, shown);
                continue;
            }
            Either4::Second(event) => {
                let started = Instant::now();
                view.handle(&mut ui, event);
                let ms = started.elapsed().as_millis();
                // Listing the fonts shows here; opening a book is a job.
                if ms >= 20 {
                    links.private.log(log::Level::Info, event, format_args!(" took {ms} ms"));
                }
            }
            Either4::First(()) => power_off(&mut ui, view.screen, view.panel, board, links, critical, view.light).await,
        }
        view.handle_queued(&mut ui, shown);
        if !shown.same_screen(&ui.seen()) {
            aimed = Some(shown);
        }
    }
}

/// Does a job with the radio, which is off again when this returns. Nothing
/// is drawn meanwhile (see `radio.rs`), so the screen that says what runs is
/// up already. Inputs are read, for Cancel and POWER. Returns what was shown
/// while it ran: touches aimed at that until the panel shows the result.
async fn net_job(ui: &mut Ui<Card<'_>>, view: &mut View<'_, '_>, radio: &mut radio::Radio, job: &Job, critical: &mut bool) -> Seen {
    let links = view.links;
    let started = Instant::now();
    let done = {
        // On the heap: inside this function's own future it would take
        // internal SRAM for good.
        let desk = radio::Desk::new();
        let work = radio.run(job, &desk);
        #[cfg(feature = "radio-test")]
        let work = radio_test::measured(work);
        let mut work = Box::pin(work);
        loop {
            // Power-off first, as in `ui_loop`.
            match select4(links.power.wait(), links.events.receive(), links.battery.wait(), work.as_mut()).await {
                // `wait` took the signal: `ui_loop` has to see it too.
                Either4::First(()) => {
                    links.power.signal(());
                    break Done::Stopped;
                }
                Either4::Second(event) => {
                    ui.tick(Instant::now().as_millis());
                    view.handle(ui, event);
                }
                Either4::Third(reading) => {
                    ui.tick(Instant::now().as_millis());
                    take_reading(ui, links, reading, critical);
                }
                Either4::Fourth(done) => break done,
            }
            if ui.net_stopping() || links.power.signaled() {
                break Done::Stopped;
            }
        }
    };
    // The radio is off: `work` is gone.
    job_ended(ui, links, job, done, started)
}

/// Tells the UI what came of a job, once the radio is off. Returns what was
/// shown until now.
fn job_ended<S: Storage>(ui: &mut Ui<S>, links: &Links, job: &Job, done: Done, started: Instant) -> Seen {
    let name = match job {
        Job::Look => "look",
        Job::Join(_) => "join",
        Job::Time { .. } => "time",
        Job::Sync { .. } => "sync",
        Job::Serve { .. } => "file transfer",
        Job::Fonts { .. } => "fonts",
    };
    let end = match &done {
        Done::Found(_) | Done::Joined(_) | Done::Time(_) | Done::Synced { .. } | Done::Fonts => "done",
        Done::Failed(_) => "failed",
        Done::Stopped => "stopped",
    };
    log::info!("wifi: {name} {end} in {} ms, radio off", started.elapsed().as_millis());
    let shown = ui.seen();
    ui.tick(Instant::now().as_millis());
    ui.net_done(done);
    // No input was read while the radio stopped.
    links.drop_presses.signal(Dropped::AllButPowerHold);
    shown
}

/// File transfer, from the radio's start until the user stops it, or a font's
/// download. The server runs only while `lap` waits: not during one of the few panel updates, and not while a
/// piece of a file is written to the card, which blocks for up to 500 ms. The
/// radio itself stays on through both. Returns what was shown last.
async fn serve_files(ui: &mut Ui<Card<'_>>, view: &mut View<'_, '_>, radio: &mut radio::Radio, job: &Job, critical: &mut bool) -> Seen {
    let links = view.links;
    let started = Instant::now();
    let done = {
        let desk = radio::Desk::new();
        let work = radio.run(job, &desk);
        #[cfg(feature = "radio-test")]
        let work = radio_test::measured(work);
        // On the heap, as in `net_job`.
        let mut work = Box::pin(work);
        loop {
            let mut news = None;
            let wait = async { news = Some(select(work.as_mut(), desk.listen()).await) };
            lap(ui, view, critical, wait).await;
            match news {
                Some(Either::First(done)) => break done,
                Some(Either::Second(said)) => hear(ui, &desk, said),
                None => {}
            }
            if ui.net_stopping() || sleeps(ui, links) {
                break Done::Stopped;
            }
        }
    };
    job_ended(ui, links, job, done, started)
}

/// Does what the file server asks of the UI, and answers it.
fn hear<S: Storage>(ui: &mut Ui<S>, desk: &radio::Desk, said: radio::Said) {
    use radio::Said;
    match said {
        Said::Connected => ui.connected(),
        Said::Ready(url) => ui.serving(url),
        Said::Visited => ui.visited(),
        Said::Begin { name, size } => desk.answer(ui.upload_begin(&name, size).map(|()| Vec::new())),
        Said::Piece(piece) => desk.answer(ui.upload_piece(&piece).map(|()| piece)),
        Said::End => desk.answer(ui.upload_end().map(|()| Vec::new())),
        Said::Abort => {
            ui.upload_abort();
            desk.answer(Ok(Vec::new()));
        }
    }
}

/// Notices a card that was taken out or put in, and tells the UI. Only when
/// no panel update or transfer runs. Returns whether it told the UI.
fn update_card(ui: &mut Ui<Card<'_>>) -> bool {
    match ui.storage_mut().check() {
        CardChange::None => return false,
        CardChange::Gone => ui.card_gone(),
        CardChange::Came(card, came) => {
            log::info!("sd: a card came ({came:?})");
            if !ui.card_came(card, came)
                && let Card::Mounted(m) = ui.storage_mut()
            {
                log::warn!("sd: the card went before it was read");
                m.storage.refuse();
            }
        }
    }
    true
}

/// `update_card` at once, before the last saves: a card that's back since
/// the last check has to be mounted for them. It doesn't wait the way the
/// UI loop does after a card that went right after it came. An empty slot
/// costs 1.5 ms, a card that starts slowly up to 1.5 s, once a call.
fn settle_card(ui: &mut Ui<Card<'_>>) {
    let started = Instant::now();
    let check = || {
        ui.storage_mut().check_now();
        let changed = update_card(ui);
        match ui.storage_mut() {
            Card::Mounted(m) if m.storage.lost() => Found::Refused,
            Card::Mounted(_) if changed => Found::Mounted,
            Card::Mounted(_) => Found::AsBefore,
            Card::Missing(_) if changed => Found::Out,
            Card::Missing(_) => Found::Empty,
            Card::Lent => Found::Lent,
        }
    };
    settle(check, || started.elapsed() > SETTLE);
}

/// Saves everything before Kinda goes off or restarts, on a card that's
/// checked first.
fn save_all(ui: &mut Ui<Card<'_>>) {
    settle_card(ui);
    ui.flush();
    if !ui.storage_mut().usable() {
        // Perhaps it lost its power for a moment, just now: once more on a
        // new mount. What's saved already isn't saved again.
        settle_card(ui);
        ui.flush();
    }
}

/// `update_card` when it's due and no event is queued.
fn check_card(ui: &mut Ui<Card<'_>>, links: &Links, shown: Seen) {
    if !update_card(ui) {
        return;
    }
    if !shown.same_screen(&ui.seen()) {
        // A finger that's down aimed at a screen that's gone, and no input
        // was read meanwhile.
        links.drop_presses.signal(Dropped::AllButPowerHold);
    }
}

/// Passes a battery reading to the UI, and asks for power-off if it's
/// critical.
fn take_reading<S: Storage>(ui: &mut Ui<S>, links: &Links, reading: Option<gauge::Reading>, critical: &mut bool) {
    ui.set_battery(reading.map(battery_of));
    if reading.is_some_and(|r| r.critical()) {
        log::warn!("battery critical: {reading:?}");
        *critical = true;
        ui.battery_critical();
        links.power.signal(());
    }
}

/// The USB drive, from the moment its screen shows: closes the card, shares
/// it with a PC, and restarts Kinda when that's over, which reads the card
/// afresh. Nothing from before can then overwrite what the PC wrote.
///
/// It returns in two cases. There's no card, or it just came: the UI goes on.
/// Or Kinda goes to sleep: `power` is signaled, and the card is stored and no
/// longer used.
async fn usb_drive(ui: &mut Ui<Card<'_>>, view: &mut View<'_, '_>, port: &mut Option<usb::Port<'_>>, critical: &mut bool) {
    let shown = ui.seen();
    // Taken here, so it doesn't wait for a later drive if there's no card.
    #[cfg(feature = "remote")]
    let limit = remote::take_drive_limit();
    settle_card(ui);
    if !ui.wants_drive() {
        // A card was put in or taken out just now, and Home shows. Taps that
        // queued while the drive's screen was drawn didn't aim at that.
        view.handle_queued(ui, shown);
        view.links.drop_presses.signal(Dropped::AllButPowerHold);
        return;
    }
    if !ui.storage_mut().found() {
        ui.set_drive(UsbDrive::NoCard);
        return;
    }
    ui.lend_card();
    let (end, card) = match (ui.storage_mut().lend(), port.take()) {
        (Ok((mut card, blocks)), Some(port)) => {
            let end = share_card(
                ui,
                view,
                port,
                &mut card,
                blocks,
                critical,
                #[cfg(feature = "remote")]
                limit,
            )
            .await;
            // The PC's last writes, if its command was cut short.
            if let Err(e) = card.wait_stored() {
                log::warn!("usb: the card may not have stored the last blocks ({e:?})");
            }
            (end, Some(card))
        }
        // The port is only gone after a session, and Kinda restarts then.
        (Ok((card, _)), None) => (UsbDrive::Failed, Some(card)),
        (Err(card), _) => (UsbDrive::Failed, card),
    };
    ui.set_drive(end);
    // The error stays until the user has read it, or put a card in. The one
    // that failed has to go first, so this can't restart again and again.
    // Another card is new already.
    let mut seeker = card.map(|card| {
        let mut slot = Slot::new();
        if !card.swapped() {
            slot.cant_use();
        }
        Seeker::new(card, slot, None)
    });
    while end == UsbDrive::Failed && !ui.left_drive() && !sleeps(ui, view.links) {
        if seeker.as_mut().is_some_and(Seeker::look) {
            ui.set_drive(UsbDrive::Closing);
            break;
        }
        let due = seeker.as_ref().map(|s| s.due);
        let look = async {
            match due {
                Some(at) => Timer::at(at).await,
                None => core::future::pending().await,
            }
        };
        lap(ui, view, critical, look).await;
    }
    if sleeps(ui, view.links) {
        view.links.power.signal(());
        return;
    }
    // Should it fail, the restart draws Home anyway.
    view.redraw(ui).await;
    // The panel is off after its update. The port is back at once, but log
    // lines only show again after the restart.
    esp_hal::system::software_reset();
}

/// Whether Kinda is on its way to sleep.
fn sleeps<S: Storage>(ui: &Ui<S>, links: &Links) -> bool {
    ui.wants_sleep() || links.power.signaled()
}

/// Runs a USB session with `card` until the PC ejects it, the cable is
/// pulled, the card fails, or the user leaves or puts Kinda to sleep.
/// Returns what the drive's screen says next. The PC no longer has the card
/// when this returns.
async fn share_card(
    ui: &mut Ui<Card<'_>>,
    view: &mut View<'_, '_>,
    port: usb::Port<'_>,
    card: &mut sd::Card<'_>,
    blocks: u32,
    critical: &mut bool,
    #[cfg(feature = "remote")] limit: Option<Duration>,
) -> UsbDrive {
    let link = usb::Link::new();
    #[cfg(feature = "remote")]
    let (link, until) = remote::protect(link, limit);
    let mut session = pin!(usb::run(port, card, blocks, &link));
    // Set once the card is gone: until when the PC hears so.
    let mut gone_until: Option<Instant> = None;
    let end = loop {
        #[cfg(feature = "remote")]
        if until.is_some_and(|at| Instant::now() >= at) {
            break UsbDrive::Closing;
        }
        match link.end() {
            Some(End::Ejected) => break UsbDrive::Ejected,
            Some(End::Unplugged) => break UsbDrive::Closing,
            Some(End::CardGone) => {
                let until = *gone_until.get_or_insert_with(|| Instant::now() + GONE_GRACE);
                if Instant::now() >= until || ui.left_drive() || sleeps(ui, view.links) {
                    break UsbDrive::Failed;
                }
                ui.set_drive(UsbDrive::Failed);
            }
            None if ui.left_drive() || sleeps(ui, view.links) => break UsbDrive::Closing,
            None => {}
        }
        if link.connected() && gone_until.is_none() {
            ui.set_drive(UsbDrive::Connected);
        }
        // The session runs only while `lap` waits, not while it draws: a
        // card transfer (3 ms) inside a panel update would hold a phase back.
        let grace = async {
            match gone_until {
                Some(until) => Timer::at(until).await,
                None => core::future::pending().await,
            }
        };
        #[cfg(feature = "remote")]
        let grace = async {
            select(grace, remote::at(until)).await;
        };
        let news = async {
            select3(session.as_mut(), link.changed(), grace).await;
        };
        if let Some(reading) = lap(ui, view, critical, news).await {
            link.note(usb::Event::Power(reading.usb));
        }
    };
    usb::finish(session, &link, end == UsbDrive::Ejected).await;
    end
}

/// One lap of the UI loop while the card is lent: draws, then waits for an
/// input, a battery reading, the UI's deadline or `news`. Returns the
/// reading, if that came.
async fn lap(ui: &mut Ui<Card<'_>>, view: &mut View<'_, '_>, critical: &mut bool, news: impl Future<Output = ()>) -> Option<gauge::Reading> {
    let held = ui.holds_draws();
    if held {
        // The panel's high voltage doesn't wait for a file.
        view.screen.finish_rails_off(view.board).await;
    } else if view.redraw(ui).await {
        return None;
    }
    let links = view.links;
    let shown = ui.seen();
    // An update that was missed isn't tried while draws are held: its time,
    // once past, would only keep the loop from waiting.
    let retry_at = if held { view.screen.rails_off_at } else { view.retry_at() };
    let deadline = async {
        match ui.deadline().map(Instant::from_millis).into_iter().chain(retry_at).min() {
            Some(at) => Timer::at(at).await,
            None => core::future::pending().await,
        }
    };
    let woke = select4(links.power.wait(), links.events.receive(), links.battery.wait(), select(deadline, news)).await;
    ui.tick(Instant::now().as_millis());
    match woke {
        // `wait` took the signal: `ui_loop` has to see it too.
        Either4::First(()) => links.power.signal(()),
        Either4::Second(event) => {
            view.handle(ui, event);
            view.handle_queued(ui, shown);
        }
        Either4::Third(reading) => {
            take_reading(ui, links, reading, critical);
            return reading;
        }
        // `tick` did what was due.
        Either4::Fourth(_) => {}
    }
    None
}

/// Runs a due step of the library's work or of a held - or +, or the job
/// behind the "Loading" popup. It runs here only, woken by the deadline, and
/// the loop draws before taking more input (see `Ui::work`).
fn background_work<S: Storage>(ui: &mut Ui<S>, view: &mut View<'_, '_>, shown: Seen) {
    let links = view.links;
    let started = Instant::now();
    let loading = ui.loading();
    if ui.work() {
        let ms = started.elapsed().as_millis();
        match loading {
            Some(job) => {
                // Only here, not on each draw: TLSF counts the heap in use by
                // walking all its blocks, thousands after a large chapter.
                let heap = esp_alloc::HEAP.used() / 1024;
                log::info!("{job} took {ms} ms, heap {heap} KB");
                links.drop_presses.signal(Dropped::AllButPowerHold);
            }
            // The library's work, or a step of a held - or +.
            None => log::info!("background step in {ms} ms"),
        }
    }
    if shown.same_screen(&ui.seen()) {
        return;
    }
    // A finger that's down aimed at it too: the dictionary's answer may come
    // up under it, in place of the panel that showed the progress.
    links.drop_presses.signal(Dropped::AllButPowerHold);
    // Input queued during the step aimed at what was shown then. If the
    // popup came or went, taps would hit something unseen. While a job ran,
    // only holding POWER counts, as before it (`Ui::handle`).
    while let Ok(event) = links.events.try_receive() {
        let is_tap = matches!(event, Event::Tap(_) | Event::LongPress(_));
        if is_tap || loading.is_some() && event != Event::KeyHold(Key::Power) {
            links.private.log(log::Level::Info, event, format_args!(" dropped: the popup came or went"));
        } else {
            view.handle(ui, event);
        }
    }
}

/// How `screen.next` got its frame.
#[derive(Clone, Copy, Debug)]
enum Drawn {
    /// `Ui::render` drew it.
    Now,
    /// It's the page drawn ahead, swapped in.
    Ahead,
}

impl Drawn {
    /// What the draw log line adds.
    fn label(self) -> &'static str {
        match self {
            Drawn::Now => "",
            Drawn::Ahead => " (drawn ahead)",
        }
    }
}

/// Draws what changed into `screen.next`, or swaps in the page drawn ahead
/// when it's the one a forward turn shows (see `Ui::prerender`). Returns
/// how to show it and how it was drawn, or `None` if nothing changed.
fn draw<S: Storage>(ui: &mut Ui<S>, screen: &mut Screen) -> Option<(Refresh, Drawn)> {
    if let Some(refresh) = ui.take_prerendered() {
        core::mem::swap(&mut screen.next, &mut screen.ahead);
        return Some((refresh, Drawn::Ahead));
    }
    let Ok(refresh) = ui.render(&mut screen.next);
    refresh.map(|r| (r, Drawn::Now))
}

/// Draws the page a forward turn shows next into `screen.ahead`, so the
/// turn swaps it in, if `idle` and not going to sleep. It changes nothing
/// on screen: queued taps still aim at what's shown. Draws nothing when
/// that page is already there.
fn draw_ahead<S: Storage>(ui: &mut Ui<S>, screen: &mut Screen, idle: bool) {
    if !idle || ui.wants_sleep() {
        return;
    }
    let started = Instant::now();
    let Ok(drew) = ui.prerender(&mut screen.ahead);
    if drew {
        log::info!("next page drawn ahead in {} ms", started.elapsed().as_millis());
    }
}

/// Saves, shows the lock screen (not at a critical battery), puts the light
/// out and cuts power; restarts if the switch doesn't.
async fn power_off(
    ui: &mut Ui<Card<'_>>,
    screen: &mut Screen,
    panel: &mut Epd<'_>,
    board: &Shared<Board>,
    links: &Links,
    critical: bool,
    light: Light,
) -> ! {
    let Links { light: wanted_light, .. } = links;
    // Save the place first: the lock screen may decode a cover.
    // Then the lock screen, with a one-flash clear before the full GC16
    // (69 scans, about 0.9 s): faster updates left a ghost of the page (see
    // `Update::lock_screen`). Then the stats, the light out, and the power cut: the
    // switch takes up to 3 s of pulses. A critical battery skips the
    // draw: the cell may not last it. Nor a slow card.
    if critical {
        ui.flush();
        log::warn!("battery critical: no lock screen");
    } else {
        save_all(ui);
        ui.lock();
        let drawn = Instant::now();
        let Ok(_) = ui.render(&mut screen.next);
        log::info!("lock screen drawn in {} ms", drawn.elapsed().as_millis());
        let mut missed = Missed::new(LOCK_WAITS_MS);
        let last_try = Instant::now() + Duration::from_millis(LOCK_LIMIT_MS);
        while screen.update(panel, board, links, Update::lock_screen()).await != Outcome::Shown {
            missed.failed(Change::Screen, Instant::now().as_millis());
            let Some(at) = missed.try_at_ms().map(Instant::from_millis).filter(|&at| at <= last_try) else {
                log::error!("the lock screen didn't show");
                break;
            };
            Timer::at(at).await;
        }
    }
    ui.sleep();
    wanted_light.signal(Light { on: false, ..light });
    yield_now().await;
    log::info!("power off");
    Timer::after(Duration::from_millis(50)).await;
    let mut failed = false;
    loop {
        // Whatever `rails_off_at` says: the next chance may be `RETRY_OFF` away.
        if screen.rails_off_at.is_some() {
            screen.rails_off(board).await;
        }
        {
            let mut b = board.lock().await;
            let Board { bus, expander } = &mut *b;
            expander.power_off(bus).await;
        }
        // On USB the switch may not cut. The card is unmounted and the state
        // saved, so keep the lock screen until an input, then restart rather
        // than run on with no storage. Off USB, a cut that failed is tried
        // again every `RETRY_OFF`, so the cell isn't drained behind a screen
        // that looks off.
        if !failed {
            log::error!("power switch did not cut power: restarting at the next input");
            failed = true;
        }
        // Inputs from before the cut or during it don't count, nor does a key
        // still down: a second press of POWER, set to sleep, would restart
        // into Home. No await since the board's lock went, so the input loop
        // hasn't polled yet.
        links.drop_presses.signal(Dropped::All);
        while links.events.try_receive().is_ok() {}
        if let Either::First(_) = select(links.events.receive(), Timer::after(RETRY_OFF)).await {
            esp_hal::system::software_reset();
        }
    }
}
