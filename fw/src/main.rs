//! Kinda firmware for the Metalio E-Ink 4 Plus (ESP32-S31).

#![no_std]
#![no_main]

extern crate alloc;

mod board;
mod disk;
mod epd;
mod gauge;
mod light;
mod sd;
mod storage;
mod tps;

use alloc::vec::Vec;
use core::{cell::Cell, ops::Range};

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config as I2cConfig, I2c},
    lcd_cam::{LcdCam, lcd::dpi::Dpi},
    rmt::{Rmt, RmtConfig, TxConfig},
    sdmmc::{Config as SdConfig, SdHostController, SlotConfig},
    time::Rate,
    timer::timg::TimerGroup,
};

use board::{Bus, Expander};
use embedded_graphics::prelude::Point;
use epd::Epd;
use kinda_panel::{
    FrameRow,
    image::{self, Gray, PairTable, Skip},
    ripple::{Ripple, Sweep},
    waveform::{self, AlignedCut},
};
use embassy_futures::{
    join::join3,
    select::{Either, Either4, select, select4},
    yield_now,
};
use embassy_sync::{
    blocking_mutex::{self, raw::NoopRawMutex},
    channel::Channel,
    mutex::Mutex,
    signal::Signal,
};
use kinda_ui::{
    Event, Gestures, Inputs, Key, Refresh, Turn, Ui,
    device::{AlignedScope, Display, PageTurn},
    light::Light,
    power::Battery,
    storage::{NoCard, Storage, StorageError},
};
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

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    // esp-hal starts the S31 at 160 MHz; text shaping and rasterizing want all 320.
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::max()));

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
    let storage = mount_card(slot);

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
        updating: Updating::new(),
    };
    // In .bss (internal RAM), built in place: 64 KB is too much for the stack.
    static PAIRS: ConstStaticCell<PairTable> = ConstStaticCell::new(PairTable([0; 65536]));
    // Aligned's table, rebuilt when its tuning changes: 2,304 bytes of
    // internal RAM, read once per phase by `PairTable::build`.
    static ALIGNED: ConstStaticCell<waveform::FastTable> = ConstStaticCell::new(waveform::GC16_FAST);
    // Each `Gray` is 415,872 bytes on the heap, the PSRAM: three of them.
    let mut screen = Screen { shown: Gray::new(), next: Gray::new(), ahead: Gray::new(), pairs: PAIRS.take(), aligned: ALIGNED.take(), aligned_cut: None };
    let started = Instant::now();
    let mut ui = Ui::new(storage);
    log::info!("ui ready in {} ms (state, recent books, covers)", started.elapsed().as_millis());
    // About shows the firmware crate's version: the one release tags carry.
    ui.set_version(env!("CARGO_PKG_VERSION"));
    ui.set_battery(first_reading.ok().map(battery_of));
    if first_reading.as_ref().is_ok_and(gauge::Reading::critical) {
        // Too low to boot: save nothing new, sleep before the panel draws.
        log::warn!("battery critical at boot: {first_reading:?}");
        links.power.signal(());
    }
    // The saved light comes on before the first draw.
    // Not when the battery is too low to boot: it powers off at once.
    if !links.power.signaled() {
        links.light.signal(ui.light());
    }
    join3(
        input_loop(&board, &boot_key, &links),
        ui_loop(ui, &mut screen, &mut panel, &board, &links, links.power.signaled()),
        light::run(cool, warm, &links.light),
    )
    .await;
}

/// The card's storage, or why there's none (the library then says so).
#[expect(clippy::large_enum_variant, reason = "one value for the whole run")]
enum Card<'d> {
    Mounted(storage::SdStorage<'d>),
    Missing,
}

impl Storage for Card<'_> {
    fn books(&mut self) -> Result<alloc::vec::Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(s) => s.books(),
            Card::Missing => NoCard.books(),
        }
    }

    fn fonts(&mut self) -> Result<alloc::vec::Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(s) => s.fonts(),
            Card::Missing => NoCard.fonts(),
        }
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<alloc::string::String>, StorageError> {
        match self {
            Card::Mounted(s) => s.files(dir, keep, max),
            Card::Missing => NoCard.files(dir, keep, max),
        }
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        match self {
            Card::Mounted(s) => s.remove(path),
            Card::Missing => NoCard.remove(path),
        }
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        match self {
            Card::Mounted(s) => s.size(path),
            Card::Missing => NoCard.size(path),
        }
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        match self {
            Card::Mounted(s) => s.read_at(path, offset, buf),
            Card::Missing => NoCard.read_at(path, offset, buf),
        }
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        match self {
            Card::Mounted(s) => s.write(path, data),
            Card::Missing => NoCard.write(path, data),
        }
    }

    fn close(&mut self) {
        if let Card::Mounted(s) = self {
            s.close();
        }
    }
}

/// Identifies the card, finds its FAT volume and mounts it.
fn mount_card(slot: esp_hal::sdmmc::Slot<'_, 0, esp_hal::Blocking>) -> Card<'_> {
    // Built in place in .bss: `StaticCell::init` built the 32 KB value on the stack first.
    static BOUNCE: ConstStaticCell<sd::Bounce> = ConstStaticCell::new(sd::Bounce([0; sd::BOUNCE_BLOCKS * sd::BLOCK]));
    let bounce = BOUNCE.take();
    let started = Instant::now();
    let mut card = match sd::Card::init(slot, bounce) {
        Ok(card) => card,
        Err(e) => {
            log::warn!("sd: no card ({e:?})");
            return Card::Missing;
        }
    };
    let (start, sectors) = match disk::find_volume(&mut card) {
        Ok(disk::Volume::Fat { start, sectors }) => (start, sectors),
        Ok(other) => {
            log::warn!("sd: {other:?} volume; Kinda reads FAT32");
            return Card::Missing;
        }
        Err(e) => {
            log::warn!("sd: reading the partition table failed ({e:?})");
            return Card::Missing;
        }
    };
    match storage::SdStorage::mount(disk::Disk::new(card, start, sectors)) {
        Ok(s) => {
            log::info!("sd: mounted in {} ms", started.elapsed().as_millis());
            Card::Mounted(s)
        }
        Err(e) => {
            log::warn!("sd: mount failed ({e:?})");
            Card::Missing
        }
    }
}

/// The I²C bus and the expander, shared by the input poller and the panel's
/// power sequence.
struct Board {
    bus: Bus,
    expander: Expander,
}

type Shared<T> = Mutex<NoopRawMutex, T>;
type Events = Channel<NoopRawMutex, Event, 16>;
/// Raised by the input loop when POWER is held: the UI loop saves, then cuts power.
type PowerOff = Signal<NoopRawMutex, ()>;
/// The latest battery reading, `None` if the gauge didn't answer.
type BatterySignal = Signal<NoopRawMutex, Option<gauge::Reading>>;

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
    /// UI loop to input loop: a panel update is running.
    updating: Updating,
}

/// Whether a panel update is running. While it is, the input loop leaves the
/// gauge and the charger alone: a gauge read takes 3.3 ms on the bus
/// (measured), more than the `POLL_SPARE_US` a phase leaves the poller, so
/// one that lands in an update starts a phase late and drives it longer.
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

/// Clears `Updating` when dropped.
struct UpdateRunning<'a>(&'a Updating);

impl Drop for UpdateRunning<'_> {
    fn drop(&mut self) {
        self.0.0.lock(|c| c.set(false));
    }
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

/// How an update drives the panel. Following CrossPoint on this panel: page
/// turns and taps drive every pixel with the trimmed `GC16`, since driving
/// only the changed ones leaves traces of earlier pages (DU and the trimmed
/// `GC16` on changed pixels left ghosts, a gradient of blacks and halos).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drive {
    /// Clear to white, then GC16 from white: the first update after boot.
    Full,
    /// GC16 on every pixel: the cleanest update, with a full flash.
    Gc16,
    /// Trimmed GC16 on every pixel: a new screen or page.
    Fast,
    /// Trimmed GC16 on every pixel of the changed region, from the first
    /// phase a pixel there needs: taps and overlays. Phases 16 to 35 for a
    /// change from black to white, 21 to 35 for white to black only.
    Tap,
    /// Aligned (`waveform::aligned_into` with this cut) on every pixel, from
    /// the first phase a pixel needs to the last: a reader page turn with
    /// the aligned style (`PageTurn::Aligned`). The cut shows in the update
    /// log line, `Aligned(N=12, All)`.
    Aligned(AlignedCut),
    /// Clear-then-draw on every pixel, in bands that start one tick after
    /// another the way `Sweep` says (`kinda_panel::ripple`): a reader page
    /// turn with the sweep style (`PageTurn::Sweep`).
    Sweep(Sweep),
}

impl Drive {
    /// Screen changes since the last full GC16 after this drive, from
    /// `before`. Only a screen change drives `Fast`; taps don't count.
    fn since_full(self, before: u32) -> u32 {
        match self {
            Drive::Full | Drive::Gc16 => 0,
            Drive::Fast | Drive::Aligned(_) | Drive::Sweep(_) => before.saturating_add(1),
            Drive::Tap => before,
        }
    }

    /// The table this drive runs and the pixels it leaves alone; `aligned`
    /// is Aligned's table, built for this drive's cut.
    fn waveform(self, aligned: &waveform::FastTable) -> (&[waveform::Phase], Skip) {
        match self {
            // The panel is white after the clear: no need to flash white again.
            Drive::Full => (&waveform::GC16, Skip::White),
            Drive::Gc16 => (&waveform::GC16, Skip::Nothing),
            Drive::Fast | Drive::Tap => (&waveform::GC16_FAST, Skip::Nothing),
            Drive::Aligned(_) => (aligned, Skip::Nothing),
            Drive::Sweep(_) => (&waveform::CLEAR_DRAW, Skip::Nothing),
        }
    }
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
    esp_hal::system::software_reset()
}

/// One gate row on the bus, in µs: 338 clocks at 20 MHz.
const ROW_US: f32 = 16.9;
/// A scan from its start to the next one's: the frame (686 rows) and the
/// start and CKV overhead.
const SCAN_US: u32 = 11_800;
/// Time each phase leaves the input poller: an I²C read of the keys and one
/// of touch, at most 0.23 ms each (measured). The gauge and the charger wait
/// for the update to end (see `Updating`).
const POLL_SPARE_US: u32 = 1_500;

/// No-op phases a `Fast` update scans before the first phase that drives a
/// pixel. Each costs one phase period, about 18 ms. A guess from the page
/// turn plan, with no datasheet reason behind it: taps start at the first
/// driven phase and look right. Set it to 0 once a device test shows the
/// first driven phase lands the same.
// `ui/examples/frame_bench.rs` copies it: keep the two the same.
const FAST_LEAD_PHASES: usize = 1;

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
    /// Aligned's table (`waveform::aligned_into`) for `aligned_cut`, built
    /// on the first Aligned turn and again only when its tuning changes.
    aligned: &'static mut waveform::FastTable,
    aligned_cut: Option<AlignedCut>,
}

/// What `drive_phases` and `drive_ripple` build frames from: the image on
/// the panel, the one to show, and the lookup table.
struct Frames<'a> {
    old: &'a Gray,
    new: &'a Gray,
    pairs: &'a mut PairTable,
}

impl Screen {
    /// Powers the panel, turns `shown` into `next` in gate rows `rows` and
    /// chunks `chunks` with `drive`, and powers it off again. A tap starts at
    /// the first phase a pixel in its region needs; a fast update also starts
    /// there (less `FAST_LEAD_PHASES`) and ends at the last phase that
    /// drives one. Returns whether the panel shows `next` now. Pixels
    /// outside `chunks` must be the same in both images.
    ///
    /// A pixel holds its last scan's voltage until it's scanned again, so a
    /// phase drives from its scan to the next one. Every phase therefore
    /// starts a fixed period after the last: a scan, or the time a frame
    /// takes to build if that's longer. The next phase's frame is built row
    /// by row behind the scan, and the input poller runs in the waits.
    async fn update(
        &mut self,
        panel: &mut Epd<'_>,
        board: &Shared<Board>,
        updating: &Updating,
        drive: Drive,
        rows: Range<usize>,
        chunks: Range<usize>,
    ) -> bool {
        // Named, not `_`: a `_` pattern drops the guard at once.
        let _running = updating.start();
        let started = Instant::now();
        if let Drive::Aligned(cut) = drive
            && self.aligned_cut != Some(cut)
        {
            waveform::aligned_into(self.aligned, cut);
            self.aligned_cut = Some(cut);
        }
        let (all_phases, skip) = drive.waveform(self.aligned);
        // The phases before `phases` leave each pixel of the region alone,
        // and so do those after it for the page drives (`Fast`, `Aligned`,
        // `Sweep`), which also scan `FAST_LEAD_PHASES` no-op phases first.
        let phases = match drive {
            Drive::Tap => image::first_phase(all_phases, &self.shown, &self.next, rows.clone(), chunks.clone())..all_phases.len(),
            Drive::Fast | Drive::Aligned(_) | Drive::Sweep(_) => image::driven_phases(all_phases, &self.shown, &self.next, rows.clone(), chunks.clone(), FAST_LEAD_PHASES),
            Drive::Full | Drive::Gc16 => 0..all_phases.len(),
        };
        let from_phase = phases.start;
        // Both helpers return a range inside the waveform. If one ever
        // didn't, the whole waveform still shows `next`.
        let waveform = all_phases.get(phases.clone()).unwrap_or_else(|| {
            log::error!("phases {phases:?} outside the {} of the waveform", all_phases.len());
            all_phases
        });
        // A region that holds a change always has a phase (the trimmed GC16
        // drives every change); with none, there's nothing to show.
        if waveform.is_empty() {
            self.shown.copy_rows(&self.next, rows);
            return true;
        }
        let powered = {
            let mut b = board.lock().await;
            let Board { bus, expander } = &mut *b;
            tps::power_on(bus, expander).await
        };
        let shown = powered.is_ok();
        let mut period = Duration::from_ticks(0);
        let mut times = BuildTimes::default();
        match powered {
            Ok(_) => {
                panel.output_on();
                if drive == Drive::Full {
                    panel.clear().await;
                    self.shown.clear_white();
                }
                let frames = Frames { old: &self.shown, new: &self.next, pairs: &mut *self.pairs };
                period = match drive {
                    Drive::Sweep(sweep) => Self::drive_ripple(frames, panel, waveform, sweep, rows.clone(), chunks.clone(), &mut times).await,
                    Drive::Full | Drive::Gc16 | Drive::Fast | Drive::Aligned(_) | Drive::Tap => Self::drive_phases(frames, panel, waveform, skip, rows.clone(), chunks.clone(), &mut times).await,
                };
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
        // One line per update: the old text first, so greps for it still match.
        // The build fields are zero when the panel didn't power on.
        let BuildTimes { driven, white, first_table, first, table_max, rewritten_max, scans, tables } = times;
        log::info!(
            "{drive:?} update of gate rows {rows:?}, chunks {chunks:?} in {} ms ({} phases from {from_phase}, of {} us); \
             frames: {driven} driven and {white} white chunks, first frame {} us (table {} us), \
             later tables up to {} us, rows rewritten up to {} us after the planned phase start; \
             {scans} scans, {tables} tables",
            started.elapsed().as_millis(),
            waveform.len(),
            period.as_micros(),
            first.as_micros(),
            first_table.as_micros(),
            table_max.as_micros(),
            rewritten_max.as_micros()
        );
        shown
    }

    /// The phases of `update` with the panel powered and the gate driver
    /// on: the first frame, timed row by row to set the period between
    /// phases, then every phase in `waveform`, each next frame rebuilt
    /// behind the scan. Fills the frame parts of `times` and returns the
    /// period.
    async fn drive_phases(
        frames: Frames<'_>,
        panel: &mut Epd<'_>,
        waveform: &[waveform::Phase],
        skip: Skip,
        rows: Range<usize>,
        chunks: Range<usize>,
        times: &mut BuildTimes,
    ) -> Duration {
        let Some(first_frame) = waveform.first() else { return Duration::from_ticks(0) };
        let Frames { old, new, pairs } = frames;
        let active = old.active(new, rows.clone(), chunks.clone(), skip);
        // The first frame, timing each row: the period between phases
        // follows from how the rewrite behind a scan will go.
        let built = Instant::now();
        pairs.build(first_frame, skip);
        times.first_table = built.elapsed();
        times.tables = 1;
        let period = timed_frame(panel, rows.clone(), built, times, |row, words| old.phase_row(new, pairs, &active, rows.start, row, words));
        let mut start = Instant::now();
        let mut late = Duration::from_ticks(0);
        for (i, phase) in waveform.iter().enumerate() {
            wait_until(start).await;
            // From the phase's planned start: a late start eats the slack too.
            let planned = start;
            late = late.max(Instant::now() - start);
            start += period;
            match waveform.get(i + 1) {
                Some(next) if next != phase => {
                    times.tables = times.tables.saturating_add(1);
                    panel.scan_rewriting(rows.clone(), |row, words| {
                        if row == rows.start {
                            let t = Instant::now();
                            pairs.build(next, skip);
                            times.table_max = times.table_max.max(t.elapsed());
                        }
                        old.phase_row(new, pairs, &active, rows.start, row, words);
                    });
                    times.rewritten_max = times.rewritten_max.max(planned.elapsed());
                }
                _ => panel.scan(),
            }
        }
        // End the last phase's drive if it drives.
        if waveform.last().is_some_and(|p| p.iter().flatten().any(|&b| b != 0)) {
            wait_until(start).await;
            panel.scan_noop();
        }
        if late > Duration::from_micros(500) {
            log::warn!("a phase started {} us late", late.as_micros());
        }
        times.scans = waveform.len();
        // Counted after the phases: inside the first frame it would
        // lengthen the period it explains (16 KB of PSRAM masks).
        (times.driven, times.white) = (active.driven_chunks(), active.white_chunks());
        period
    }

    /// `drive_phases` for `Drive::Sweep`: the ticks of a ripple through
    /// `waveform`, each band of gate rows running its own phase
    /// (`kinda_panel::ripple`). A tick is a scan, as a phase is there, and
    /// the next tick's frame is rebuilt behind it the same way; the table is
    /// rebuilt where a band starts whose phase it doesn't hold.
    async fn drive_ripple(
        frames: Frames<'_>,
        panel: &mut Epd<'_>,
        waveform: &[waveform::Phase],
        sweep: Sweep,
        rows: Range<usize>,
        chunks: Range<usize>,
        times: &mut BuildTimes,
    ) -> Duration {
        let skip = Skip::Nothing;
        let Frames { old, new, pairs } = frames;
        let active = old.active(new, rows.clone(), chunks, skip);
        let mut ripple = Ripple::new(waveform, skip);
        // The period comes from the frame that builds the most tables. The
        // first tick runs one band, so timing it would start later ticks
        // late.
        let costliest = ripple.plan(ripple.costliest_tick(), sweep);
        // Each table build timed, as `drive_phases` times its one: the
        // costliest frame's slowest as the first frame's table, later ones
        // in `table_max`. Two `Instant::now` per build, not per row.
        let mut first_table = Duration::from_ticks(0);
        let period = timed_frame(panel, rows.clone(), Instant::now(), times, |row, words| {
            ripple.row_with(&costliest, old, new, pairs, &active, rows.start, row, words, |pairs, phase, skip| {
                let t = Instant::now();
                pairs.build(phase, skip);
                first_table = first_table.max(t.elapsed());
            });
        });
        times.first_table = first_table;
        let mut table_max = Duration::from_ticks(0);
        let mut timed_build = |pairs: &mut PairTable, phase: &waveform::Phase, skip: Skip| {
            let t = Instant::now();
            pairs.build(phase, skip);
            table_max = table_max.max(t.elapsed());
        };
        // Then the first tick's frame: one band of rows, no-ops elsewhere.
        // Before the first scan that adds about a sixth of a frame to what
        // a plain update builds.
        let first = ripple.plan(0, sweep);
        for (row, words) in rows.clone().zip(&mut panel.frame_rows_mut()[rows.clone()]) {
            ripple.row_with(&first, old, new, pairs, &active, rows.start, row, words, &mut timed_build);
        }
        let ticks = ripple.ticks();
        let mut start = Instant::now();
        let mut late = Duration::from_ticks(0);
        for tick in 0..ticks {
            wait_until(start).await;
            // From the tick's planned start: a late start eats the slack too.
            let planned = start;
            late = late.max(Instant::now() - start);
            start += period;
            match ripple.next_frame(tick, sweep, rows.clone()) {
                Some(next) => {
                    panel.scan_rewriting(rows.clone(), |row, words| ripple.row_with(&next, old, new, pairs, &active, rows.start, row, words, &mut timed_build));
                    times.rewritten_max = times.rewritten_max.max(planned.elapsed());
                }
                None => panel.scan(),
            }
        }
        // End the last tick's drive if it drives (the last bands' last phase).
        if ripple.ends_driving() {
            wait_until(start).await;
            panel.scan_noop();
        }
        if late > Duration::from_micros(500) {
            log::warn!("a tick started {} us late", late.as_micros());
        }
        (times.scans, times.tables, times.table_max) = (ticks, ripple.builds(), table_max);
        (times.driven, times.white) = (active.driven_chunks(), active.white_chunks());
        period
    }
}

/// Builds frame rows `rows` with `build(row, words)`, timing each row from
/// `built`, and returns the period between phases that lets a rewrite
/// like it follow the scan (`image::phase_period`). Sets `times.first` to
/// the whole build.
fn timed_frame(panel: &mut Epd<'_>, rows: Range<usize>, built: Instant, times: &mut BuildTimes, mut build: impl FnMut(usize, &mut FrameRow)) -> Duration {
    let mut row_done = Vec::with_capacity(rows.len());
    for (row, words) in rows.clone().zip(&mut panel.frame_rows_mut()[rows.clone()]) {
        build(row, words);
        row_done.push(built.elapsed().as_micros() as u32);
    }
    times.first = built.elapsed();
    let period_us = image::phase_period(&row_done, rows.start, ROW_US, SCAN_US, POLL_SPARE_US);
    Duration::from_micros(u64::from(period_us))
}

/// Where one update's frame building goes, for its update log line: the
/// phase period follows the first frame's build, and a later phase can't
/// start before its rows are rewritten. Timed per phase, never per row: an
/// `Instant::now` per row would slow the rewrite it measures.
#[derive(Default)]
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
    /// Scans that drove the panel (phases, or a sweep's ticks), and
    /// `PairTable` builds: one per phase that differs from the one before,
    /// up to one per band a tick for a sweep.
    scans: usize,
    tables: u32,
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
async fn input_loop(board: &Shared<Board>, boot_key: &Input<'_>, links: &Links) -> ! {
    let Links { events, power, battery, updating, .. } = links;
    let mut gestures = Gestures::new();
    let mut inputs = Inputs::default();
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
async fn ui_loop<S: Storage>(
    mut ui: Ui<S>,
    screen: &mut Screen,
    panel: &mut Epd<'_>,
    board: &Shared<Board>,
    links: &Links,
    // The battery is already too low: power off without the lock screen.
    mut critical: bool,
) -> ! {
    let Links { events, power, battery, light: wanted_light, updating } = links;
    let mut light = ui.light();
    // The first update clears the panel; later ones follow the UI's refresh.
    let mut first = true;
    // Screen changes (the `Fast` drive) since the last full GC16 (see `Display::full_due`).
    let mut since_full = 0u32;
    loop {
        // POWER pressed, or the sleep time passed: go the power-off way.
        if ui.wants_sleep() && !power.signaled() {
            power.signal(());
        }
        // The light changes before the panel shows the new value.
        if ui.light() != light {
            light = ui.light();
            wanted_light.signal(light);
            // Let the frontlight task apply it before the draw.
            yield_now().await;
        }
        let drawn = Instant::now();
        // Going to sleep (a critical battery at boot): don't spend the cell on a draw.
        let drew = if power.signaled() { None } else { draw(&mut ui, screen) };
        if let Some((refresh, how)) = drew {
            let heap = esp_alloc::HEAP.used() / 1024;
            let (ms, how) = (drawn.elapsed().as_millis(), how.label());
            log::info!("{:?}: {refresh:?}, drawn in {ms} ms{how}, heap {heap} KB", ui.screen());
            let changed = screen.shown.changed_rows(&screen.next);
            let all = (0..epd::GATE_ROWS, 0..image::CHUNKS);
            // Taps (and overlays opening or closing) drive only their region,
            // which may hold gray text: the trimmed GC16 draws it.
            let update = match (refresh, changed) {
                _ if first => Some((Drive::Full, all)),
                (_, None) => None,
                (Refresh::Screen | Refresh::Turn(_), Some(_)) if ui.display().full_due(since_full) => Some((Drive::Gc16, all)),
                (Refresh::Turn(turn), Some(_)) => Some((turn_drive(ui.display(), turn), all)),
                (Refresh::Screen, Some(_)) => Some((Drive::Fast, all)),
                (Refresh::Partial, Some(rows)) => {
                    // Only taps look for the changed chunks: a page turn would read the whole page again.
                    let chunks = screen.shown.changed_chunks(&screen.next, rows.clone());
                    Some((Drive::Tap, image::tap_region(rows, chunks)))
                }
            };
            if let Some((drive, (rows, chunks))) = update
                && screen.update(panel, board, updating, drive, rows, chunks).await
            {
                first = false;
                since_full = drive.since_full(since_full);
            }
            ui.persist();
        }
        // Idle until the next input, and only with none queued. The draw
        // doesn't yield: the input poller stops for it (50 to 85 ms on a
        // text page), as it does for any draw, so a tap that starts and
        // ends inside it is missed. A forward turn gains that draw back.
        draw_ahead(&mut ui, screen, !power.signaled() && events.is_empty());
        // What the user sees: a tap aims at the screen and any overlay on it.
        let shown = (ui.screen(), ui.overlay(), ui.modal());
        let deadline = async {
            match ui.deadline() {
                Some(ms) => Timer::at(Instant::from_millis(ms)).await,
                None => core::future::pending().await,
            }
        };
        // Power-off first: it mustn't wait behind queued events.
        let woke = select4(power.wait(), events.receive(), battery.wait(), deadline).await;
        ui.tick(Instant::now().as_millis());
        match woke {
            Either4::Third(reading) => {
                ui.set_battery(reading.map(battery_of));
                if reading.is_some_and(|r| r.critical()) {
                    log::warn!("battery critical: {reading:?}");
                    critical = true;
                    power.signal(());
                }
                continue;
            }
            Either4::Fourth(()) => {
                // Background work (the library) runs here only, and the
                // loop draws before taking more input (see `Ui::work`).
                let started = Instant::now();
                if ui.work() {
                    log::info!("library step in {} ms", started.elapsed().as_millis());
                }
                // Taps queued during the step aimed at what was shown then:
                // if the popup came or went, they'd hit something unseen.
                if (ui.screen(), ui.overlay(), ui.modal()) != shown {
                    while let Ok(event) = events.try_receive() {
                        if matches!(event, Event::Tap(_) | Event::LongPress(_)) {
                            log::info!("dropped {event:?}: the popup came or went");
                        } else {
                            ui.handle(event);
                        }
                    }
                }
                continue;
            }
            Either4::Second(event) => {
                let started = Instant::now();
                ui.handle(event);
                let ms = started.elapsed().as_millis();
                // Opening a book or loading fonts shows here.
                if ms >= 20 {
                    log::info!("{event:?} took {ms} ms");
                }
            }
            Either4::First(()) => power_off(&mut ui, screen, panel, board, links, critical, light).await,
        }
        // Events that queued during the update. Taps aim at what the user
        // sees, so once the screen has changed, later taps are dropped: they
        // would hit a screen that was never shown. Keys and swipes still count.
        while !power.signaled()
            && !ui.wants_sleep()
            && let Ok(event) = events.try_receive()
        {
            let is_tap = matches!(event, Event::Tap(_) | Event::LongPress(_));
            if is_tap && (ui.screen(), ui.overlay(), ui.modal()) != shown {
                log::info!("dropped {event:?}: the screen or overlay changed");
                continue;
            }
            ui.handle(event);
        }
    }
}

// The UI's tuning choices are the cut phases the panel crate builds and
// tests (`ui` can't depend on `kinda-panel`, so each keeps its own list).
const _: () = {
    let (ui, panel) = (kinda_ui::device::ALIGNED_CUT_FROM, waveform::ALIGNED_CUT_PHASES);
    assert!(ui.len() == panel.len());
    let mut i = 0;
    while i < ui.len() {
        assert!(ui[i] as usize == panel[i]);
        i += 1;
    }
};

/// How a reader page turned `turn` drives the panel with the page turn
/// style and Aligned's tuning in `display` (when the full GC16 isn't due).
fn turn_drive(display: Display, turn: Turn) -> Drive {
    match display.page_turn {
        PageTurn::Fade => Drive::Fast,
        PageTurn::Aligned => Drive::Aligned(AlignedCut {
            from_phase: usize::from(display.aligned_cut_from),
            scope: match display.aligned_scope {
                AlignedScope::Edges => waveform::AlignedScope::Edges,
                AlignedScope::All => waveform::AlignedScope::All,
            },
        }),
        PageTurn::Sweep => Drive::Sweep(match turn {
            Turn::Forward => Sweep::Forward,
            Turn::Back => Sweep::Back,
        }),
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
async fn power_off<S: Storage>(
    ui: &mut Ui<S>,
    screen: &mut Screen,
    panel: &mut Epd<'_>,
    board: &Shared<Board>,
    links: &Links,
    critical: bool,
    light: Light,
) -> ! {
    let Links { light: wanted_light, updating, .. } = links;
    // Save the place first: the lock screen may decode a cover.
    // Then the lock screen, with the trimmed GC16 page turns use:
    // the full GC16 took 1230 ms against 710 and showed the lock
    // screen about 0.5 s later. Then the stats, the light out, and
    // the power cut: the switch takes up to 3 s of pulses. A
    // critical battery skips the draw: the cell may not last it.
    ui.flush();
    if critical {
        log::warn!("battery critical: no lock screen");
    } else {
        ui.lock();
        let drawn = Instant::now();
        let Ok(_) = ui.render(&mut screen.next);
        log::info!("lock screen drawn in {} ms", drawn.elapsed().as_millis());
        screen.update(panel, board, updating, Drive::Fast, 0..epd::GATE_ROWS, 0..image::CHUNKS).await;
    }
    ui.sleep();
    wanted_light.signal(Light { on: false, ..light });
    yield_now().await;
    log::info!("power off");
    Timer::after(Duration::from_millis(50)).await;
    let mut b = board.lock().await;
    let Board { bus, expander } = &mut *b;
    expander.power_off(bus).await;
    drop(b);
    // On USB the switch may not cut. The card is unmounted and the state
    // saved, so keep the lock screen until an input, then restart rather
    // than run on with no storage. Inputs queued during the lock screen's
    // update don't count. Off USB, a cut that failed is tried again every
    // `RETRY_OFF`, so the cell isn't drained behind a screen that looks off.
    log::error!("power switch did not cut power: restarting at the next input");
    while links.events.try_receive().is_ok() {}
    loop {
        match select(links.events.receive(), Timer::after(RETRY_OFF)).await {
            Either::First(_) => esp_hal::system::software_reset(),
            Either::Second(()) => {
                let mut b = board.lock().await;
                let Board { bus, expander } = &mut *b;
                expander.power_off(bus).await;
            }
        }
    }
}
