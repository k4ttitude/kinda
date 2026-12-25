//! The remote control for tests: lines from a PC, over the serial port that
//! carries the log, act as touches and keys do. `tools/remote.py` sends
//! them, and `kinda_remote::command` lists them.
//!
//! Only with the `remote` feature, which no normal or release build has:
//! anyone with a cable could otherwise drive Kinda. Answers are log lines
//! that start with `remote:`.
//!
//! What it adds beyond input:
//! - A sandbox: after `sandbox on`, Kinda restarts and keeps its reading
//!   place, stats and settings in `/.kinda-test/`, which starts from what
//!   the user has. `sandbox off` restarts without it and deletes the folder.
//! - The USB drive, write-protected and with a time limit.
//! - An SD card that forgets its state or is out for a while.
//! - A watchdog: a hang restarts Kinda, so it can be flashed again.

use core::cell::Cell;

use embassy_sync::{
    blocking_mutex::{
        Mutex,
        raw::{CriticalSectionRawMutex, NoopRawMutex},
    },
    channel::Channel,
};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    peripherals::TIMG0,
    timer::timg::{MwdtStage, Wdt},
};
use kinda_panel::drive::Close;
use kinda_remote::{
    command::{Command, HELP, Tag, parse, tag},
    line::Lines,
    sandbox::{Sandbox, TEST_DIR},
};
use kinda_ui::{Ui, reader::Position, storage::Storage};

use crate::{Links, storage::SdStorage, usb::Link};

/// A command and the number its answer repeats.
type Request = (Tag, Command);

/// Commands for the UI loop. A full one refuses the next, and says so.
pub type Requests = Channel<NoopRawMutex, Request, 4>;

/// A hang this long restarts Kinda. The longest known work, opening a book in
/// a 1600-page chapter, takes 9 s.
const WATCHDOG_S: u64 = 60;
/// Bytes taken from the port per input poll: all its buffer holds.
const PORT_BYTES: usize = 64;

/// What tests changed, shared by the input loop, the UI loop and the SD
/// driver. All run on one executor and hold the lock for a copy only.
static TEST: Mutex<CriticalSectionRawMutex, Cell<Test>> = Mutex::new(Cell::new(Test { drive: None, reset_at: None, out: None, close: Close::Page, panel: PanelTest { gap: None, silent_until: None, ended: None } }));

#[derive(Clone, Copy)]
struct Test {
    /// The time limit of the USB drive that opens next.
    drive: Option<Duration>,
    /// When the card forgets its state.
    reset_at: Option<Instant>,
    /// From when to when the card is out.
    out: Option<(Instant, Instant)>,
    /// How closing the dictionary's panel is driven.
    close: Close,
    panel: PanelTest,
}

/// What tests do to panel updates.
#[derive(Clone, Copy)]
struct PanelTest {
    /// Each update waits until this long after the last one ended.
    gap: Option<Duration>,
    /// Until when the power chip answers nothing.
    silent_until: Option<Instant>,
    /// When the last update ended.
    ended: Option<Instant>,
}

/// Changes `TEST`.
fn change(f: impl FnOnce(&mut Test)) {
    TEST.lock(|cell| {
        let mut test = cell.get();
        f(&mut test);
        cell.set(test);
    });
}

/// Which files Kinda keeps its state in, over a restart (not over a power
/// cut). Any other value, such as noise after power-on, is `USERS`.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static mut FILES: u32 = USERS;
const USERS: u32 = 0;
/// The sandbox starts: what an earlier one left goes first.
const NEW_SANDBOX: u32 = 0x5A4D_0001;
const SANDBOX: u32 = 0x5A4D_0002;
/// The user's again, and the sandbox's files go.
const CLEAN_UP: u32 = 0x5A4D_0003;
/// The build that set `FILES`. Another one flashed since cleans up: its
/// user didn't ask for a sandbox.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static mut FILES_BUILD: u32 = 0;

fn files() -> u32 {
    // SAFETY: only the main task on core 0 touches it, and never through a reference.
    unsafe { (&raw const FILES).read_volatile() }
}

fn set_files(value: u32) {
    // SAFETY: as in `files`.
    unsafe { (&raw mut FILES).write_volatile(value) }
    // SAFETY: as in `files`.
    unsafe { (&raw mut FILES_BUILD).write_volatile(build()) }
}

/// Whether Kinda's own files are test copies.
fn sandboxed() -> bool {
    matches!(files(), NEW_SANDBOX | SANDBOX)
}

/// The start of the ELF file's SHA-256, which espflash writes into the
/// image: `sha256sum` of a build's ELF starts with the same digits.
fn build() -> u32 {
    let [a, b, c, d, ..] = *crate::ESP_APP_DESC.app_elf_sha256();
    u32::from_be_bytes([a, b, c, d])
}

/// `card`'s files, or test copies of Kinda's own while the sandbox is on.
pub fn sandbox(mut card: SdStorage<'_>) -> Sandbox<SdStorage<'_>> {
    let mode = files();
    if matches!(mode, NEW_SANDBOX | CLEAN_UP) {
        match card.delete_folder(TEST_DIR) {
            Ok(()) => {
                // `tools/remote.py` waits for this line.
                log::info!("remote: {TEST_DIR} is gone");
                set_files(if mode == NEW_SANDBOX { SANDBOX } else { USERS });
            }
            // Tried again at the next mount.
            Err(e) => log::warn!("remote: deleting {TEST_DIR} failed ({e:?})"),
        }
    }
    Sandbox::new(card, matches!(mode, NEW_SANDBOX | SANDBOX))
}

/// The port's receiving side and the watchdog.
pub struct Remote {
    lines: Lines,
    watchdog: Wdt<TIMG0<'static>>,
}

impl Remote {
    pub fn start(mut watchdog: Wdt<TIMG0<'static>>) -> Self {
        watchdog.set_timeout(MwdtStage::Stage0, esp_hal::time::Duration::from_secs(WATCHDOG_S));
        watchdog.enable();
        // SAFETY: as in `files`.
        let set_by = unsafe { (&raw const FILES_BUILD).read_volatile() };
        if matches!(files(), NEW_SANDBOX | SANDBOX) && set_by != build() {
            log::warn!("remote: another build's sandbox ends");
            set_files(CLEAN_UP);
        }
        let files = if sandboxed() { "test copies" } else { "the user's" };
        log::warn!("remote: ready, test build {:08x} of {}; state files: {files}; last reset: {:?}", build(), env!("CARGO_PKG_VERSION"), esp_hal::system::reset_reason());
        Self { lines: Lines::new(), watchdog }
    }

    /// Feeds the watchdog and acts on the lines that came. Call it once per
    /// input poll.
    pub fn poll(&mut self, links: &Links) {
        self.watchdog.feed();
        for _ in 0..PORT_BYTES {
            let Some(byte) = read_byte() else { break };
            match self.lines.push(byte) {
                None => continue,
                Some(Err(e)) => log::warn!("remote: error {e:?}"),
                Some(Ok(line)) => {
                    let (tag, line) = tag(line);
                    match parse(line) {
                        Ok(command) => take(tag, command, links),
                        Err(e) => log::warn!("remote: {tag}error {}", e.text()),
                    }
                }
            }
            // The answers of many lines in one poll would start a phase late.
            // The rest waits in the port, and then in the PC.
            if links.updating.running() {
                break;
            }
        }
    }
}

/// The next byte the PC sent. `esp_log` holds the port's driver for sending;
/// receiving is only these two registers.
fn read_byte() -> Option<u8> {
    // SAFETY: nothing else reads the receive buffer, and reading it doesn't
    // affect sending.
    let port = unsafe { &*esp32s31::USB_DEVICE::ptr() };
    port.ep1_conf().read().serial_out_ep_data_avail().bit_is_set().then(|| port.ep1().read().rdwr_byte().bits())
}

/// Does `command`, or passes it on to the UI loop.
fn take(tag: Tag, command: Command, links: &Links) {
    let now = Instant::now();
    let sent = match command {
        Command::Input(event) => links.events.try_send(event).is_ok(),
        Command::CardReset => {
            change(|t| t.reset_at = Some(now));
            true
        }
        Command::CardOut { for_ms, in_ms } => {
            let from = now + Duration::from_millis(u64::from(in_ms));
            change(|t| (t.reset_at, t.out) = (Some(from), Some((from, from + Duration::from_millis(u64::from(for_ms))))));
            true
        }
        Command::PanelGap { us } => {
            change(|t| t.panel.gap = (us > 0).then_some(Duration::from_micros(u64::from(us))));
            true
        }
        Command::PanelSilent { ms } => {
            change(|t| t.panel.silent_until = Some(now + Duration::from_millis(u64::from(ms))));
            true
        }
        command @ (Command::Open { .. } | Command::Status | Command::Sandbox(_) | Command::Drive { .. } | Command::Lookup { .. } | Command::Help) => {
            // It answers when it's done.
            if links.requests.try_send((tag, command)).is_err() {
                log::warn!("remote: {tag}error busy");
            }
            return;
        }
    };
    if sent {
        log::info!("remote: {tag}ok");
    } else {
        log::warn!("remote: {tag}error the event queue is full");
    }
}

/// Whether `request` ends with a restart, and so saves first.
pub fn restarts(request: &Request) -> bool {
    matches!(request.1, Command::Sandbox(_))
}

/// Does what needs the UI, or no panel update running.
pub fn serve<S: Storage>(ui: &mut Ui<S>, (tag, command): Request) {
    match command {
        Command::Open { chapter, offset, path } => match ui.open_at(&path, Position { chapter, offset }) {
            Ok(()) => log::info!("remote: {tag}ok {}", ui.describe()),
            Err(why) => log::warn!("remote: {tag}error {why}"),
        },
        Command::Status => log::info!("remote: {tag}ok {}", ui.describe()),
        Command::Sandbox(on) => {
            log::info!("remote: {tag}ok restarting");
            // Saves and unmounts, as before power-off.
            ui.sleep();
            set_files(if on { NEW_SANDBOX } else { CLEAN_UP });
            esp_hal::system::software_reset();
        }
        Command::Drive { seconds } => {
            ui.open_drive();
            if ui.wants_drive() {
                change(|t| t.drive = Some(Duration::from_secs(u64::from(seconds))));
                log::info!("remote: {tag}ok the drive opens, write-protected, for {seconds} s at most");
            } else {
                log::warn!("remote: {tag}error the drive didn't open");
            }
        }
        Command::Lookup { close, clean } => {
            change(|t| t.close = close);
            ui.set_clean_lookups(clean);
            log::info!("remote: {tag}ok {close:?}, a full refresh after: {clean}");
        }
        Command::Help => {
            for line in HELP {
                log::info!("remote: {line}");
            }
            log::info!("remote: {tag}ok");
        }
        // `take` did these.
        Command::Input(_) | Command::CardReset | Command::CardOut { .. } | Command::PanelGap { .. } | Command::PanelSilent { .. } => {}
    }
}

/// The time limit of the drive that opens now, if the `drive` command
/// opened it; once.
pub fn take_drive_limit() -> Option<Duration> {
    let mut drive = None;
    change(|t| drive = t.drive.take());
    drive
}

/// Write-protects a USB session that the `drive` command opened, which has a
/// `limit`, and any session in the sandbox: a test changes nothing of the
/// user's. Also says when it ends at the latest.
pub fn protect(mut link: Link, limit: Option<Duration>) -> (Link, Option<Instant>) {
    link.write_protect = limit.is_some() || sandboxed();
    (link, limit.map(|limit| Instant::now() + limit))
}

/// Waits until `at`, or for ever.
pub async fn at(at: Option<Instant>) {
    match at {
        Some(at) => Timer::at(at).await,
        None => core::future::pending().await,
    }
}

/// How closing the dictionary's panel is driven.
pub fn lookup_close() -> Close {
    TEST.lock(Cell::get).close
}

/// Waits until the gap a test set after the last panel update has passed, and
/// logs the gap there was. Call it right before the panel's power goes on.
pub async fn hold_update() {
    let PanelTest { gap, ended, .. } = TEST.lock(Cell::get).panel;
    let Some(ended) = ended else { return };
    if let Some(gap) = gap {
        Timer::at(ended + gap).await;
        log::info!("remote: panel power goes on {} us after the last update", ended.elapsed().as_micros());
    }
}

/// Notes that a panel update ended now.
pub fn update_ended() {
    change(|t| t.panel.ended = Some(Instant::now()));
}

/// Whether the panel's power chip has to look as if it doesn't answer.
pub fn chip_is_silent() -> bool {
    TEST.lock(Cell::get).panel.silent_until.is_some_and(|until| Instant::now() < until)
}

/// Whether the card counts as out now.
pub fn card_is_out() -> bool {
    let now = Instant::now();
    TEST.lock(Cell::get).out.is_some_and(|(from, to)| (from..to).contains(&now))
}

/// Whether the card has to forget its state now; true once.
pub fn take_card_reset() -> bool {
    let due = TEST.lock(Cell::get).reset_at.is_some_and(|at| Instant::now() >= at);
    if due {
        change(|t| t.reset_at = None);
    }
    due
}
