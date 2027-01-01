//! The USB drive: the SD card as a disk on a PC, over the high-speed USB
//! controller. The protocol and the session's states are in `kinda_usb`;
//! this file adds the controller, the card and the switch that routes the
//! USB-C port.
//!
//! GPIO36 low routes the port to this controller, high to USB Serial/JTAG,
//! which carries the log and flashing (`UsbMassStorage.cpp` and
//! `MetalioEInk4PlusBoard.h` in freeink-sdk, MIT, do the same). `Route` puts
//! it back however a session ends.
//!
//! The controller's driver can be set up once per start only: it never
//! frees its endpoints, and a second setup panics. So `run` takes the
//! peripheral for good, and Kinda restarts after a session.

use core::{cell::Cell, future::Future, pin::Pin, task::Poll};

use embassy_futures::{
    join::join,
    poll_once,
    select::{Either, Either3, Either4, select, select3, select4},
};
use embassy_sync::{
    blocking_mutex::{self, raw::NoopRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_usb::{
    Builder, Config, Handler, UsbVersion,
    control::{InResponse, OutResponse, Recipient, Request, RequestType},
    driver::{EndpointIn, EndpointOut},
    types::InterfaceNumber,
};
use esp_hal::{
    efuse,
    gpio::{Level, Output, OutputConfig},
    peripherals::{GPIO36, USB_HS},
    usb::otg::{
        Usb,
        embassy_usb_device::{Config as DriverConfig, Driver},
    },
};
use kinda_usb::{
    PACKET, bot,
    scsi::{Blocks, Disk, SERIAL_LEN, Sense},
    session::{End, Session},
    transport::{self, CardError, Disconnected, Outcome, Pipe},
    watch::{WATCH_MS, Watch},
};

use crate::sd::{self, SdError};

pub use kinda_usb::session::Event;

/// Espressif's vendor id, and the product id their USB stack gives a device
/// that is only a mass storage disk.
const VENDOR: u16 = 0x303A;
const PRODUCT: u16 = 0x4002;
/// Mass storage, SCSI commands, Bulk-Only Transport.
const CLASS: u8 = 0x08;
const SUBCLASS_SCSI: u8 = 0x06;
const PROTOCOL_BULK_ONLY: u8 = 0x50;
/// The control endpoint's packet, which high speed fixes at 64 bytes.
const CONTROL_PACKET: usize = 64;
/// How long the PC still gets answers after it ejected the disk: the status
/// of the eject has to leave, and PCs ask once more whether a disk is there.
const EJECT_GRACE: Duration = Duration::from_millis(500);
/// How long a command that runs when Kinda wants the card back gets to end.
/// Linux sends 120 KB at a time, which takes about 35 ms to write; 1 MB would
/// take 300 ms (3.6 MB/s, measured with a 32 KB bounce buffer, now 16 KB).
const STOP_TIMEOUT: Duration = Duration::from_secs(1);

/// The peripherals a session takes.
pub struct Port<'d> {
    pub controller: USB_HS<'d>,
    pub switch: GPIO36<'d>,
}

/// What a running session and the UI loop tell each other. Both run on one
/// executor, so the lock is never contended.
pub struct Link {
    session: blocking_mutex::Mutex<NoopRawMutex, Cell<Session>>,
    /// The session's state changed.
    changed: Signal<NoopRawMutex, ()>,
    /// The bus was reset or the PC starts over: drop the command that runs.
    abort: Signal<NoopRawMutex, ()>,
    /// Kinda wants the card back (`finish`).
    stop: Signal<NoopRawMutex, ()>,
    /// The PC may only read: see `remote::protect`.
    #[cfg(feature = "remote")]
    pub write_protect: bool,
}

impl Link {
    pub const fn new() -> Self {
        Self {
            session: blocking_mutex::Mutex::new(Cell::new(Session::new())),
            changed: Signal::new(),
            abort: Signal::new(),
            stop: Signal::new(),
            #[cfg(feature = "remote")]
            write_protect: false,
        }
    }

    pub fn note(&self, event: Event) {
        let changed = self.session.lock(|cell| {
            let old = cell.get();
            let mut session = old;
            session.note(event);
            cell.set(session);
            (session.connected(), session.end()) != (old.connected(), old.end())
        });
        if changed {
            self.changed.signal(());
        }
    }

    pub fn connected(&self) -> bool {
        self.session.lock(Cell::get).connected()
    }

    pub fn end(&self) -> Option<End> {
        self.session.lock(Cell::get).end()
    }

    /// Waits until `connected` or `end` may have changed.
    pub async fn changed(&self) {
        self.changed.wait().await;
    }
}

/// Routes the USB-C port to the high-speed controller until dropped.
struct Route<'d>(Output<'d>);

impl<'d> Route<'d> {
    fn to_controller(switch: GPIO36<'d>) -> Self {
        Self(Output::new(switch, Level::Low, OutputConfig::default()))
    }
}

impl Drop for Route<'_> {
    fn drop(&mut self) {
        // The pin stays driven, high, until the restart releases it.
        self.0.set_high();
    }
}

/// Hears what the PC does to the device, and answers the class requests.
struct Control<'a> {
    link: &'a Link,
    interface: Option<InterfaceNumber>,
}

impl Control<'_> {
    /// Whether `req` is a mass storage request to the disk's interface.
    fn is_ours(&self, req: Request) -> bool {
        req.request_type == RequestType::Class && req.recipient == Recipient::Interface && self.interface.is_some_and(|i| u16::from(u8::from(i)) == req.index)
    }
}

impl Handler for Control<'_> {
    // The driver doesn't wake an endpoint that waits when the bus is reset
    // or set up again, so each of these drops the command by hand.
    fn reset(&mut self) {
        self.link.abort.signal(());
    }

    fn configured(&mut self, configured: bool) {
        self.link.abort.signal(());
        self.link.note(Event::Configured(configured));
    }

    fn set_alternate_setting(&mut self, _: InterfaceNumber, _: u8) {
        self.link.abort.signal(());
    }

    fn suspended(&mut self, suspended: bool) {
        self.link.note(Event::Suspended(suspended));
    }

    fn control_out(&mut self, req: Request, _: &[u8]) -> Option<OutResponse> {
        if !self.is_ours(req) {
            return None;
        }
        // Also the class's own reset (0xFF). After it the PC restarts the
        // packet numbering of both endpoints, which the driver can't, and an
        // answer may still wait to be sent. Refused, the PC resets the port
        // instead, and that clears everything.
        Some(OutResponse::Rejected)
    }

    fn control_in<'a>(&'a mut self, req: Request, buf: &'a mut [u8]) -> Option<InResponse<'a>> {
        if !self.is_ours(req) {
            return None;
        }
        match buf.first_chunk_mut::<1>() {
            Some(answer) if req.request == bot::REQUEST_MAX_LUN => {
                // The highest unit number: there's one unit, 0.
                *answer = [0];
                Some(InResponse::Accepted(answer))
            }
            _ => Some(InResponse::Rejected),
        }
    }
}

/// The two bulk endpoints.
struct Bulk<I, O> {
    to_pc: I,
    from_pc: O,
}

impl<I: EndpointIn, O: EndpointOut> Pipe for Bulk<I, O> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Disconnected> {
        self.from_pc.read(buf).await.map_err(|_| Disconnected)
    }

    async fn write(&mut self, packet: &[u8]) -> Result<(), Disconnected> {
        self.to_pc.write(packet).await.map_err(|_| Disconnected)
    }
}

/// The SD card, with its bounce buffer in internal SRAM as the transfer
/// buffer: a block goes from the card's DMA to the USB FIFO without a copy
/// in between. The card and USB take turns, at 11 and 10 MB/s, so a PC read
/// 5 MB/s with a 32 KB buffer (measured; not yet with the 16 KB one).
///
/// Each transfer blocks, as every use of the SD driver does: a read for
/// about 1.7 ms (16 KB at 25 MHz, 4 bits), a write also while the card stores
/// it, which may take 500 ms, and an error for as long as it takes to
/// identify the card again, up to 1.5 s.
struct SharedCard<'a, 'd>(&'a mut sd::Card<'d>);

fn card_error(e: SdError) -> CardError {
    match e {
        SdError::NoCard | SdError::InitTimeout | SdError::Swapped | SdError::Lost => CardError::Gone,
        SdError::Bus(_) | SdError::Busy => CardError::Failed,
    }
}

impl transport::Card for SharedCard<'_, '_> {
    fn buffer(&mut self) -> &mut [u8] {
        self.0.bounce()
    }

    fn read(&mut self, run: Blocks) -> Result<(), CardError> {
        self.0.read_bounce(run.first, usize::from(run.count)).map_err(card_error)
    }

    fn write(&mut self, run: Blocks) -> Result<(), CardError> {
        self.0.store_bounce(run.first, usize::from(run.count)).map_err(card_error)
    }

    fn sync(&mut self) -> Result<(), CardError> {
        self.0.wait_stored().map_err(card_error)
    }
}

/// The chip's MAC address in hex: a serial number no other Kinda has, so a
/// PC knows this one again.
fn serial() -> [u8; SERIAL_LEN] {
    let mac = efuse::base_mac_address();
    let digits = mac.as_bytes().iter().flat_map(|b| [b >> 4, b & 0xF]);
    let mut serial = [b'0'; SERIAL_LEN];
    for (to, digit) in serial.iter_mut().zip(digits) {
        *to = if digit < 10 { b'0' + digit } else { b'A' + digit - 10 };
    }
    serial
}

/// Shares `card`, of `blocks` blocks, with the PC on the other end of the
/// cable until `finish`. The card has stored every write the PC was told
/// about by then. Dropping the future ends the session at once, and routes
/// the port back too.
///
/// While this isn't polled, during a panel update, the PC waits.
pub async fn run(port: Port<'_>, card: &mut sd::Card<'_>, blocks: u32, link: &Link) {
    let serial = serial();
    // One OUT endpoint of each kind: control and bulk.
    let mut out_packets = [0; CONTROL_PACKET + PACKET];
    let mut descriptor = [0; 64];
    let mut bos = [0; 16];
    let mut control_data = [0; CONTROL_PACKET];
    let mut control = Control { link, interface: None };

    let mut config = Config::new(VENDOR, PRODUCT);
    config.manufacturer = Some("Kinda");
    config.product = Some("Kinda SD card");
    config.serial_number = core::str::from_utf8(&serial).ok();
    // The class is the interface's, and there's one interface.
    config.composite_with_iads = false;
    config.device_class = 0;
    config.device_sub_class = 0;
    config.device_protocol = 0;
    config.bcd_usb = UsbVersion::Two;
    config.self_powered = true;
    config.max_power = 500;

    let driver = Driver::new(Usb::new_hs(port.controller), &mut out_packets, DriverConfig::default());
    let mut builder = Builder::new(driver, config, &mut descriptor, &mut bos, &mut [], &mut control_data);
    let mut function = builder.function(CLASS, SUBCLASS_SCSI, PROTOCOL_BULK_ONLY);
    let mut interface = function.interface();
    control.interface = Some(interface.interface_number());
    let mut setting = interface.alt_setting(CLASS, SUBCLASS_SCSI, PROTOCOL_BULK_ONLY, None);
    // Fits: 512.
    let to_pc = setting.endpoint_bulk_in(None, PACKET as u16);
    let from_pc = setting.endpoint_bulk_out(None, PACKET as u16);
    drop(function);
    builder.handler(&mut control);
    let mut device = builder.build();

    log::info!("usb: the port is a drive of {blocks} blocks from here on, without a log");
    // Last, so it's dropped first: the PC sees the cable go before the
    // controller does.
    let _route = Route::to_controller(port.switch);
    let serve = serve(Bulk { to_pc, from_pc }, Disk::new(blocks, serial), SharedCard(card), link);
    match select(device.run(), serve).await {
        Either::First(never) => never,
        Either::Second(()) => {}
    }
}

/// Ends `session`, a `run` that may be in the middle of a command: lets the
/// PC have its last answers if `ejected`, and the command that runs its end.
/// Drop the session after it.
pub async fn finish(mut session: Pin<&mut impl Future<Output = ()>>, link: &Link, ejected: bool) {
    if ejected && with_timeout(EJECT_GRACE, session.as_mut()).await.is_ok() {
        return;
    }
    link.stop.signal(());
    if with_timeout(STOP_TIMEOUT, session).await.is_err() {
        log::warn!("usb: a command was cut short");
    }
}

/// The checks that the card is still in, between the PC's commands: a PC
/// that only has the disk open reads nothing for minutes.
struct CardWatch {
    watch: Watch,
    /// `None` once the card is gone.
    next: Option<Instant>,
}

impl CardWatch {
    fn new() -> Self {
        Self { watch: Watch::new(), next: Some(Instant::now()) }
    }

    /// Waits until the next check.
    async fn due(&self) {
        match self.next {
            Some(at) => Timer::at(at).await,
            None => core::future::pending().await,
        }
    }

    /// Checks the card. If it's gone, the PC hears so from now on, and the
    /// session is over.
    fn check(&mut self, card: &mut SharedCard<'_, '_>, disk: &mut Disk, link: &Link) {
        if self.watch.still_there(&mut *card.0, sd::Card::answers, sd::Card::find_again) {
            self.next = Some(Instant::now() + Duration::from_millis(u64::from(WATCH_MS)));
        } else {
            self.next = None;
            disk.fail(Sense::NO_MEDIUM);
            disk.remove();
            link.note(Event::Command(Outcome::CardGone));
        }
    }
}

/// Runs the PC's commands until Kinda wants the card (`finish`).
async fn serve<I: EndpointIn, O: EndpointOut>(mut bulk: Bulk<I, O>, mut disk: Disk, mut card: SharedCard<'_, '_>, link: &Link) {
    #[cfg(feature = "remote")]
    if link.write_protect {
        disk.write_protect();
    }
    let mut packet = [0; PACKET];
    let mut watch = CardWatch::new();
    loop {
        // Until the PC sets the device up.
        loop {
            let enabled = join(bulk.from_pc.wait_enabled(), bulk.to_pc.wait_enabled());
            match select3(link.stop.wait(), enabled, watch.due()).await {
                Either3::First(()) => return,
                Either3::Second(_) => break,
                Either3::Third(()) => watch.check(&mut card, &mut disk, link),
            }
        }
        link.abort.reset();
        // A packet left from before a reset isn't a command. The PC sends
        // none until it has asked about the units, so this drops no new one.
        while let Poll::Ready(Ok(_)) = poll_once(bulk.read(&mut packet)) {}
        loop {
            let n = match select4(link.stop.wait(), link.abort.wait(), bulk.read(&mut packet), watch.due()).await {
                Either4::First(()) => return,
                Either4::Second(()) | Either4::Third(Err(Disconnected)) => break,
                Either4::Third(Ok(n)) => n,
                // No command runs here, so no transfer either.
                Either4::Fourth(()) => {
                    watch.check(&mut card, &mut disk, link);
                    continue;
                }
            };
            let Some(command) = packet.get(..n).and_then(bot::Command::parse) else {
                // The PC gets no answer, and resets the device when it has
                // waited long enough.
                continue;
            };
            let run = transport::execute(&mut disk, &command, &mut bulk, &mut card, &mut packet);
            match select(link.abort.wait(), run).await {
                Either::First(()) | Either::Second(Err(Disconnected)) => break,
                Either::Second(Ok(outcome)) => link.note(Event::Command(outcome)),
            }
        }
    }
}
