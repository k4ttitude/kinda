//! The Wi-Fi radio. It's off unless a job the user started needs it, and it
//! goes off when that job ends, fails, runs out of time or is stopped: the
//! driver lives inside `Radio::run`, and dropping it switches the radio off.
//!
//! Almost no panel update runs meanwhile (see `net_job` in `main.rs`). The driver's
//! own tasks run on core 0 above everything of Kinda's, for longer than the
//! 130 µs a panel scan has to spare, so a phase would start late. Each job
//! that joins a network has one, for the icon that says it's connected, and
//! waits for it. File transfer shows its address in that one. It's drawn again
//! only once nothing arrived for some seconds, and never while a file does
//! (`Ui::holds_draws`).
//! Kinda sends and answers nothing during those updates, but the driver may
//! still delay a scan, and a pixel then keeps its voltage for longer. Whether
//! that shows hasn't been measured with a network joined.

use alloc::{boxed::Box, string::String, vec, vec::Vec};
use core::{cell::Cell, net::Ipv4Addr};

use embassy_futures::{
    join::join3,
    select::{Either, Either3, select, select3},
};
use embassy_net::{
    Config as NetConfig, IpAddress, Stack, StackResources,
    dns::DnsQueryType,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_sync::{
    blocking_mutex::raw::NoopRawMutex,
    channel::Channel,
    mutex::{Mutex, MutexGuard},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    peripherals::WIFI,
    rng::{Rng, Trng},
};
use esp_radio::wifi::{
    AuthenticationMethod, AuthenticationMethodConfig, Config, ConnectionError, ControllerConfig, DisconnectReason, Interface, Password, PowerSaveMode, WifiController, WifiError,
    scan::ScanConfig,
    sta::StationConfig,
};
use kinda_net::{
    kosync::{self, Account, ConnectError, Task as SyncTask},
    server::Server,
    sntp,
    tls::{Connection, Tls, Trust},
    upload::{self, Door, Refusal, Served, Shelf},
};
use kinda_ui::net::{Access, Done, Failure, Job, Lock, Network, Online, Ssid, net_fonts};

/// The radio's own heap: what the 64 KiB of internal SRAM that the
/// bootloader leaves has over after the SD card's bounce buffer. Wi-Fi
/// buffers and the driver's stacks have to be in internal SRAM; taken from
/// the other statics, the main stack would lose them.
const HEAP_BYTES: usize = esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE - crate::sd::BOUNCE_BYTES - ALIGNING;
/// Lost at most to the bounce buffer's 64-byte alignment.
const ALIGNING: usize = 64;
/// The radio doesn't start with less: what looking for networks took in the
/// lowest sample, 32,792 bytes (device, 2027-01-01), and a little more. A stack
/// for one of the driver's threads that doesn't fit is a panic, not an error.
/// The first start needs `HEAP_KEPT` on top.
const HEAP_NEEDED: usize = 33 << 10;
/// What the driver keeps from its first start on, until Kinda restarts: its
/// timer task, whose 8 KB stack is never given back ("the timer queue cannot
/// be stopped", `esp-radio-rtos-driver/src/timer.rs`). 8,648 bytes on the
/// device, and no more after six looks for networks. Joining one hasn't been
/// measured.
const HEAP_KEPT: usize = 8704;
// Or the radio would start only once.
const _: () = assert!(HEAP_BYTES - HEAP_KEPT >= HEAP_NEEDED);

/// A scan of all channels takes about 2 s.
const SCAN_LIMIT: Duration = Duration::from_secs(10);
/// One try to join a network. The driver gives up by itself sooner.
const JOIN_LIMIT: Duration = Duration::from_secs(15);
/// How often joining is tried. The first try often fails on a busy channel,
/// and a weak signal can look like a wrong password.
const JOIN_TRIES: u32 = 3;
const JOIN_AGAIN: Duration = Duration::from_millis(500);
/// For an address from the router.
const ADDRESS_LIMIT: Duration = Duration::from_secs(15);
const NAME_LIMIT: Duration = Duration::from_secs(6);
/// For one answer from a time server, and how many are asked.
const TIME_LIMIT: Duration = Duration::from_secs(3);
const TIME_TRIES: u32 = 3;
/// For a try to join that took too long to be called off.
const LEAVE_LIMIT: Duration = Duration::from_secs(2);
/// For a whole job, whatever it's made of. Each part has a limit of its own,
/// so this is for the one that was forgotten.
const JOB_LIMIT: Duration = Duration::from_secs(120);
/// For a server to take a connection, and for it to go on once it's silent.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const SILENCE_LIMIT: Duration = Duration::from_secs(15);
/// For a font: up to 3 MB in four files. The user can stop it sooner.
const FONTS_LIMIT: Duration = Duration::from_secs(10 * 60);
/// For all that's said to a sync server: up to two connections.
const SYNC_LIMIT: Duration = Duration::from_secs(45);
/// A socket's buffers, in PSRAM.
const RECEIVE_BYTES: usize = 8 << 10;
const SEND_BYTES: usize = 4 << 10;
/// For a request's line and headers, which browsers send at once. Without it
/// a few slow connections would keep everyone else out.
const HEAD_LIMIT: Duration = Duration::from_secs(10);
/// For the end of an answer to reach the browser.
const GOODBYE_LIMIT: Duration = Duration::from_secs(3);
/// File transfer with nothing coming in ends after this: the radio takes far
/// more of the battery than reading.
const IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);
const WATCH_EVERY: Duration = Duration::from_secs(2);
const HTTP_PORT: u16 = 80;
/// Sockets at once: the address, names, and three of a job's own.
const SOCKETS: usize = 5;
/// 15 dBm in quarters. At full power this board's radio gets thrown out of
/// networks (vault note "Metalio E-Ink 4 Plus hardware", from CrossPoint).
const TX_POWER: i8 = 15 * 4;

/// Gives the heap the radio's part of the internal SRAM. Call it once, after
/// the PSRAM's: an allocation that may go anywhere takes the first region
/// with room, and this one is for the radio.
pub fn add_heap() {
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: HEAP_BYTES);
}

/// How the driver shares out its buffers. Its defaults are for throughput and
/// may take more than `HEAP_BYTES` at once: 10 receive buffers of 1.6 KB for
/// good, and up to 32 frames each way. Kinda sends and reads a few KB at a
/// time. The 6 fixed ones are 10 KB. The 8 + 8 others, 26 KB, come and go with
/// the frames, and don't all fit at once: looking for networks left 7,624
/// bytes at its lowest (device, 2027-01-01). A frame to send that finds no
/// room waits for some, and Kinda sends no other meanwhile (`tx_retry` in
/// esp-radio). How the closed part of the driver takes it when receiving
/// isn't known, nor how much is left with a network joined.
fn buffers() -> ControllerConfig {
    ControllerConfig::default()
        .with_static_rx_buf_num(6)
        .with_dynamic_rx_buf_num(8)
        .with_rx_queue_size(8)
        .with_dynamic_tx_buf_num(8)
        .with_tx_queue_size(8)
}

pub struct Radio {
    wifi: WIFI<'static>,
    /// A start was tried, so the driver may have what it keeps.
    started: bool,
}

impl Radio {
    pub fn new(wifi: WIFI<'static>) -> Self {
        Self { wifi, started: false }
    }

    /// Does `job`, from the radio's start to its end. Every wait in it has a
    /// limit, and so has all of it. Dropping the future stops the job and the
    /// radio.
    /// Whoever runs the job has to answer `desk`.
    pub async fn run(&mut self, job: &Job, desk: &Desk) -> Done {
        let done = async {
            match job {
                Job::Look => self.look().await.map(Done::Found),
                Job::Join(access) => self.join(access, desk).await.map(Done::Joined),
                Job::Time { networks } => self.time(networks, desk).await.map(Done::Time),
                Job::Sync { networks, account, task, utc } => self.sync(networks, account, task, *utc, desk).await,
                Job::Serve { networks } => self.serve(networks, desk).await,
                Job::Fonts { networks, offer, missing, utc } => self.fonts(networks, usize::from(*offer), missing, *utc, desk).await,
            }
        };
        // File transfer runs until someone stops it: `serve` sees to that. No
        // timer for it: one of `Duration::MAX` panics, as it ends past the
        // last `Instant`.
        let limit = match job {
            Job::Serve { .. } => None,
            Job::Fonts { .. } => Some(FONTS_LIMIT),
            Job::Look | Job::Join(_) | Job::Time { .. } | Job::Sync { .. } => Some(JOB_LIMIT),
        };
        let done = match limit {
            None => done.await,
            Some(limit) => with_timeout(limit, done).await.unwrap_or(Err(Failure::TimedOut)),
        };
        done.unwrap_or_else(Done::Failed)
    }

    /// Turns the radio on. It's off once the controller is dropped. Both
    /// block Kinda's other loops for as long as the log line says: no panel
    /// update runs, and an input made meanwhile is only read late.
    fn on(&mut self) -> Result<WifiController<'_>, Failure> {
        let free = esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into());
        if free < if self.started { HEAP_NEEDED } else { HEAP_NEEDED + HEAP_KEPT } {
            log::error!("wifi: only {free} bytes of the radio's heap are free");
            return Err(Failure::Radio);
        }
        if free < HEAP_BYTES - HEAP_KEPT {
            // It still starts, but not for ever if this goes on.
            log::warn!("wifi: the driver kept more than its timer task: {free} bytes of its heap are free");
        }
        let started = Instant::now();
        // Before the start: one that fails halfway may leave the timer task too.
        self.started = true;
        let mut radio = WifiController::new(self.wifi.reborrow(), buffers()).map_err(radio_error)?;
        // Without these two it may still work.
        if let Err(e) = radio.set_max_tx_power(TX_POWER) {
            log::warn!("wifi: setting the power failed: {e:?}");
        }
        // It's on for seconds: saving power would only make them more.
        if let Err(e) = radio.set_power_saving(PowerSaveMode::None) {
            log::warn!("wifi: turning power saving off failed: {e:?}");
        }
        log::info!("wifi: radio on in {} ms", started.elapsed().as_millis());
        Ok(radio)
    }

    async fn look(&mut self) -> Result<Vec<Network>, Failure> {
        let mut radio = self.on()?;
        scan(&mut radio).await
    }

    /// Joins a network and gets an address.
    async fn join(&mut self, access: &Access, desk: &Desk) -> Result<Online, Failure> {
        let mut radio = self.on()?;
        connect(&mut radio, access).await?;
        online(&radio, async |_, address| {
            desk.connected().await;
            Ok(Online { address })
        })
        .await
    }

    /// Joins one of `networks` and asks for the time.
    async fn time(&mut self, networks: &[Access], desk: &Desk) -> Result<Option<u64>, Failure> {
        let mut radio = self.on()?;
        connect_any(&mut radio, networks).await?;
        online(&radio, async |stack, _| {
            desk.connected().await;
            Ok(network_time(stack).await)
        })
        .await
    }

    /// Joins one of `networks` and does `task` on the account's server. `utc`
    /// is about what time it is, for when no time server answers.
    async fn sync(&mut self, networks: &[Access], account: &Account, task: &SyncTask, utc: Option<u64>, desk: &Desk) -> Result<Done, Failure> {
        let mut radio = self.on()?;
        connect_any(&mut radio, networks).await?;
        online(&radio, async |stack, _| {
            desk.connected().await;
            let (mut dialer, asked) = Dialer::with_time(stack, utc).await;
            let synced = with_timeout(SYNC_LIMIT, kosync::run(&mut dialer, account, task)).await.map_err(|_| Failure::TimedOut)?.map_err(Failure::Sync)?;
            Ok(Done::Synced { synced, utc: asked })
        })
        .await
    }
}

impl Radio {
    /// Joins one of `networks` and gets the `missing` files of a font.
    async fn fonts(&mut self, networks: &[Access], offer: usize, missing: &[bool; 4], utc: Option<u64>, desk: &Desk) -> Result<Done, Failure> {
        let offer = net_fonts::OFFERS.get(offer).ok_or(Failure::Radio)?;
        let files = offer.files.iter().zip(missing).filter(|(_, missing)| **missing).map(|(file, _)| file);
        let mut radio = self.on()?;
        connect_any(&mut radio, networks).await?;
        online(&radio, async |stack, _| {
            desk.connected().await;
            let (mut dialer, _) = Dialer::with_time(stack, utc).await;
            net_fonts::download(&mut dialer, files.clone(), &mut ToCard(desk)).await.map_err(Failure::Font)?;
            Ok(Done::Fonts)
        })
        .await
    }

    /// Joins one of `networks` and takes files from browsers there. Ends with
    /// an error only, or when it's dropped.
    async fn serve(&mut self, networks: &[Access], desk: &Desk) -> Result<Done, Failure> {
        let mut radio = self.on()?;
        connect_any(&mut radio, networks).await?;
        online(&radio, async |stack, [a, b, c, d]| {
            // Four digits, never with a zero in front. True random, as the
            // radio is on.
            let code = alloc::format!("{}", 1000 + Rng::new().random() % 9000);
            desk.say(Said::Ready(alloc::format!("http://{a}.{b}.{c}.{d}/{code}"))).await;
            let session = Session { desk, door: Door::new(code), one_file: Mutex::new(()), last: Cell::new(Instant::now()) };
            // Browsers open connections they then don't use: one of those
            // mustn't keep the real one out.
            let servers = join3(session.listen(stack), session.listen(stack), session.listen(stack));
            match select(servers, session.watch()).await {
                Either::First(_) => Err(Failure::Radio),
                Either::Second(why) => Err(why),
            }
        })
        .await
    }
}

/// How the job, which has the radio, and the UI loop, which has the card
/// and the screen, talk: one says something and waits for the answer.
pub struct Desk {
    said: Channel<NoopRawMutex, Said, 1>,
    answer: Signal<NoopRawMutex, Result<Vec<u8>, Refusal>>,
}

/// What a job says. `Desk::answer` takes each but `Ready` and `Visited`.
pub enum Said {
    /// It's on a network (file transfer says `Ready`).
    Connected,
    /// It runs, at this address.
    Ready(String),
    /// A browser opened the page.
    Visited,
    Begin { name: String, size: u64 },
    /// Part of the file. The answer gives the buffer back.
    Piece(Vec<u8>),
    End,
    Abort,
}

impl Desk {
    pub const fn new() -> Self {
        Self { said: Channel::new(), answer: Signal::new() }
    }

    /// What the job says next.
    pub async fn listen(&self) -> Said {
        self.said.receive().await
    }

    pub fn answer(&self, answer: Result<Vec<u8>, Refusal>) {
        self.answer.signal(answer);
    }

    /// Has the icon drawn. Returns only once that was tried, so that no server
    /// waits for the panel, and a job that's over at once still shows it.
    async fn connected(&self) {
        #[expect(clippy::let_underscore_must_use, reason = "only files are refused")]
        let _ = self.ask(Said::Connected).await;
    }

    async fn say(&self, said: Said) {
        self.said.send(said).await;
    }

    async fn ask(&self, said: Said) -> Result<Vec<u8>, Refusal> {
        self.answer.reset();
        self.say(said).await;
        self.answer.wait().await
    }
}

/// What the listening sockets share.
struct Session<'a> {
    desk: &'a Desk,
    door: Door,
    /// Held while a file arrives: the card takes one at a time.
    one_file: Mutex<NoopRawMutex, ()>,
    /// When something last came in.
    last: Cell<Instant>,
}

impl Session<'_> {
    /// Answers one browser after the other.
    async fn listen(&self, stack: Stack<'_>) {
        let (mut received, mut sent) = (vec![0; RECEIVE_BYTES], vec![0; SEND_BYTES]);
        loop {
            let mut socket = TcpSocket::new(stack, &mut received, &mut sent);
            socket.set_timeout(Some(SILENCE_LIMIT));
            if let Err(e) = socket.accept(HTTP_PORT).await {
                log::warn!("upload: a connection failed: {e:?}");
                Timer::after(JOIN_AGAIN).await;
                continue;
            }
            let mut shelf = ToDesk { session: self, turn: None };
            let served = match with_timeout(HEAD_LIMIT, upload::head(&mut socket)).await {
                Ok(Some(head)) => upload::serve(&mut socket, head, &self.door, &mut shelf).await,
                Ok(None) | Err(_) => Served::Nothing,
            };
            drop(shelf);
            // What became of it, not what it was: names are private.
            log::info!("upload: {served:?}");
            match served {
                Served::Page => {
                    self.last.set(Instant::now());
                    self.desk.say(Said::Visited).await;
                }
                Served::File | Served::NoFile => self.last.set(Instant::now()),
                Served::WrongCode | Served::Nothing => {}
            }
            // The answer has to leave before the socket goes. A browser still
            // sending a file that was refused, or sent with an old code, has
            // to get that far too: cut off, some never read the answer.
            socket.close();
            let goodbye = async {
                let mut rest = [0; 256];
                while matches!(served, Served::NoFile | Served::WrongCode) && matches!(socket.read(&mut rest).await, Ok(1..)) {}
                socket.flush().await
            };
            if !matches!(with_timeout(GOODBYE_LIMIT, goodbye).await, Ok(Ok(()))) {
                socket.abort();
            }
        }
    }

    /// Ends when nobody needs the server any more, or someone abuses it.
    async fn watch(&self) -> Failure {
        loop {
            Timer::after(WATCH_EVERY).await;
            if self.door.is_shut() {
                log::warn!("upload: too many wrong codes");
                return Failure::Guessed;
            }
            // Also in the middle of a file, if its next piece takes as long.
            if self.last.get().elapsed() > IDLE_LIMIT {
                return Failure::Idle;
            }
        }
    }
}

/// Hands a file to the UI loop, one at a time.
struct ToDesk<'s> {
    session: &'s Session<'s>,
    turn: Option<MutexGuard<'s, NoopRawMutex, ()>>,
}

impl Shelf for ToDesk<'_> {
    async fn begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        // Not waiting for it: a browser that hears nothing for 15 s is cut off.
        self.turn = Some(self.session.one_file.try_lock().map_err(|_| Refusal::Busy)?);
        self.session.last.set(Instant::now());
        self.session.desk.ask(Said::Begin { name: String::from(name), size }).await.map(drop)
    }

    fn is_busy(&self) -> bool {
        self.session.one_file.try_lock().is_err()
    }

    async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
        self.session.last.set(Instant::now());
        self.session.desk.ask(Said::Piece(piece)).await
    }

    async fn end(&mut self) -> Result<(), Refusal> {
        let ended = self.session.desk.ask(Said::End).await.map(drop);
        self.turn = None;
        ended
    }

    async fn abort(&mut self) {
        #[expect(clippy::let_underscore_must_use, reason = "the file is given up either way")]
        let _ = self.session.desk.ask(Said::Abort).await;
        self.turn = None;
    }
}

/// Hands a downloaded file to the UI loop.
struct ToCard<'a>(&'a Desk);

impl Shelf for ToCard<'_> {
    async fn begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        self.0.ask(Said::Begin { name: String::from(name), size }).await.map(drop)
    }

    async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
        self.0.ask(Said::Piece(piece)).await
    }

    async fn end(&mut self) -> Result<(), Refusal> {
        self.0.ask(Said::End).await.map(drop)
    }

    async fn abort(&mut self) {
        #[expect(clippy::let_underscore_must_use, reason = "the file is given up either way")]
        let _ = self.0.ask(Said::Abort).await;
    }
}

/// Joins the first of `networks` that's in reach.
async fn connect_any(radio: &mut WifiController<'_>, networks: &[Access]) -> Result<(), Failure> {
    // With one saved, joining it tells as fast whether it's there.
    let access = match networks {
        [only] => only,
        _ => {
            let found = scan(radio).await?;
            networks.iter().find(|n| found.iter().any(|f| f.ssid == n.ssid)).ok_or(Failure::OutOfReach)?
        }
    };
    connect(radio, access).await
}

/// The networks nearby.
async fn scan(radio: &mut WifiController<'_>) -> Result<Vec<Network>, Failure> {
    let config = ScanConfig::default();
    let found = with_timeout(SCAN_LIMIT, radio.scan_async(&config)).await.map_err(|_| Failure::TimedOut)?.map_err(radio_error)?;
    // How many, never which: the names tell where the user is.
    log::info!("wifi: {} networks found", found.len());
    #[cfg(feature = "radio-test")]
    for ap in &found {
        log::info!("radio test: a network on channel {} at {} dBm", ap.channel, ap.signal_strength);
    }
    Ok(found.into_iter().filter_map(|ap| Some(Network { ssid: Ssid::new(ap.ssid.as_bytes())?, lock: lock_of(ap.auth_method), dbm: ap.signal_strength })).collect())
}

/// Gets an address in the network `radio` joined, then does `work` with the
/// network stack and that address, until it ends or the network drops Kinda.
async fn online<T>(radio: &WifiController<'_>, work: impl AsyncFnOnce(Stack<'_>, [u8; 4]) -> Result<T, Failure>) -> Result<T, Failure> {
    let rng = Rng::new();
    // Random while the radio is on.
    let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());
    let mut resources = Box::new(StackResources::<SOCKETS>::new());
    let interface = Interface::try_station().ok_or(Failure::Radio)?;
    let (stack, mut runner) = embassy_net::new(interface, NetConfig::dhcpv4(embassy_net::DhcpConfig::default()), &mut *resources, seed);
    let work = async {
        with_timeout(ADDRESS_LIMIT, stack.wait_config_up()).await.map_err(|_| Failure::NoAddress)?;
        let address = stack.config_v4().ok_or(Failure::NoAddress)?.address.address().octets();
        log::info!("wifi: the router gave an address");
        work(stack, address).await
    };
    match select3(runner.run(), work, radio.wait_for_disconnect_async()).await {
        Either3::First(never) => never,
        Either3::Second(done) => done,
        Either3::Third(why) => {
            log::warn!("wifi: the network dropped Kinda: {:?}", why.map(|info| info.reason));
            Err(Failure::Refused)
        }
    }
}

/// Opens connections for `kosync`.
struct Dialer<'s> {
    stack: Stack<'s>,
    /// What's needed to trust a server: made for the first that needs it.
    trust: Option<Trust>,
    utc: Option<u64>,
    /// For the one connection open at a time.
    received: Vec<u8>,
    sent: Vec<u8>,
}

impl<'s> Dialer<'s> {
    fn new(stack: Stack<'s>, utc: Option<u64>) -> Self {
        Self { stack, trust: None, utc, received: vec![0; RECEIVE_BYTES], sent: vec![0; SEND_BYTES] }
    }

    /// One that knows the time, as certificates are checked against it: what
    /// a time server says, which comes back too. `utc` is Kinda's own, if it has any: it
    /// may be wrong, but it's the best there is when no server answers.
    async fn with_time(stack: Stack<'s>, utc: Option<u64>) -> (Self, Option<u64>) {
        let asked = network_time(stack).await.filter(|&asked| {
            let likely = sntp::is_likely(asked, utc);
            if !likely {
                log::warn!("wifi: the time server's answer is far behind Kinda's clock, and isn't used");
            }
            likely
        });
        (Self::new(stack, asked.or(utc.filter(|&utc| utc >= sntp::EARLIEST_UNIX_S))), asked)
    }

    async fn address(&self, host: &str) -> Result<IpAddress, ConnectError> {
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            return Ok(IpAddress::Ipv4(address));
        }
        match with_timeout(NAME_LIMIT, self.stack.dns_query(host, DnsQueryType::A)).await {
            Ok(Ok(found)) => found.first().copied().ok_or(ConnectError::Name),
            Ok(Err(_)) | Err(_) => Err(ConnectError::Name),
        }
    }
}

impl kosync::Connect for Dialer<'_> {
    type Connection<'c>
        = Connection<TcpSocket<'c>>
    where
        Self: 'c;

    async fn connect(&mut self, server: &Server) -> Result<Connection<TcpSocket<'_>>, ConnectError> {
        let address = self.address(&server.host).await?;
        let trust = match (&self.trust, server.secure) {
            (_, false) => None,
            (Some(trust), true) => Some(trust.clone()),
            (None, true) => {
                let trust = Trust::public(self.utc.ok_or(ConnectError::NoClock)?)?;
                self.trust = Some(trust.clone());
                Some(trust)
            }
        };
        let mut socket = TcpSocket::new(self.stack, &mut self.received, &mut self.sent);
        socket.set_timeout(Some(SILENCE_LIMIT));
        with_timeout(CONNECT_LIMIT, socket.connect((address, server.port))).await.map_err(|_| ConnectError::Refused)?.map_err(|e| {
            log::warn!("wifi: the server didn't take the connection: {e:?}");
            ConnectError::Refused
        })?;
        let Some(trust) = trust else { return Ok(Connection::Plain(socket)) };
        if Trng::try_new().is_err() {
            log::error!("wifi: no true random numbers, so no secure connection");
            return Err(ConnectError::Secure);
        }
        let started = Instant::now();
        let secure = Tls::connect(socket, &server.host, &trust).await;
        log::info!("wifi: secure connection {} in {} ms", if secure.is_ok() { "made" } else { "refused" }, started.elapsed().as_millis());
        Ok(Connection::Secure(Box::new(secure?)))
    }
}

/// Random bytes for TLS, from the chip's true random numbers: it has those
/// only while the radio is on. Without them `rustls-rustcrypto` panics, rather
/// than make keys that could be guessed, so `Dialer::connect` looks first.
fn random_bytes(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    let trng = Trng::try_new().map_err(|_| getrandom::Error::UNSUPPORTED)?;
    trng.read(buf);
    Ok(())
}
getrandom::register_custom_getrandom!(random_bytes);

/// Joins the network, in a few tries.
async fn connect(radio: &mut WifiController<'_>, access: &Access) -> Result<(), Failure> {
    let authentication = match &access.password {
        None => AuthenticationMethodConfig::Open,
        // The least that's taken: WPA3 networks are joined as such.
        Some(password) => AuthenticationMethodConfig::Wpa2Personal(Password::try_from(password.reveal()).map_err(|_| Failure::Password)?),
    };
    let ssid = access.ssid.as_bytes().try_into().map_err(|_| Failure::OutOfReach)?;
    let station = StationConfig::default().with_ssid(ssid).with_authentication(authentication);
    radio.set_config(&Config::Station(station)).map_err(radio_error)?;
    let mut failure = Failure::TimedOut;
    for round in 1..=JOIN_TRIES {
        failure = match with_timeout(JOIN_LIMIT, radio.connect_async()).await {
            Ok(Ok(_)) => return Ok(()),
            Ok(Err(ConnectionError::Failed(info))) => {
                log::warn!("wifi: joining failed, try {round}: {:?}", info.reason);
                why_refused(info.reason, access.password.is_some())
            }
            Ok(Err(e)) => {
                log::warn!("wifi: joining failed, try {round}: {e:?}");
                Failure::Radio
            }
            Err(_) => {
                log::warn!("wifi: joining took too long, try {round}");
                // The driver is still at it, and would refuse the next try.
                // That one tells whether this worked.
                let left = with_timeout(LEAVE_LIMIT, radio.disconnect_async()).await;
                log::info!("wifi: called off: {}", matches!(left, Ok(Ok(_))));
                Failure::TimedOut
            }
        };
        Timer::after(JOIN_AGAIN).await;
    }
    Err(failure)
}

/// The time from a server on the internet, in seconds since 1970, UTC.
/// `None` if none answers in time.
async fn network_time(stack: Stack<'_>) -> Option<u64> {
    let found = with_timeout(NAME_LIMIT, stack.dns_query(sntp::HOST, DnsQueryType::A)).await;
    let Ok(Ok(servers)) = found else {
        log::warn!("wifi: no time server found");
        return None;
    };
    let (mut from, mut to) = ([PacketMetadata::EMPTY; 2], [PacketMetadata::EMPTY; 2]);
    let (mut received, mut sent) = ([0; 2 * sntp::PACKET], [0; sntp::PACKET]);
    let mut socket = UdpSocket::new(stack, &mut from, &mut received, &mut to, &mut sent);
    socket.bind(0).ok()?;
    let rng = Rng::new();
    for server in servers.iter().cycle().take(TIME_TRIES as usize) {
        let cookie = u64::from(rng.random()) << 32 | u64::from(rng.random());
        // The sending too: a packet nobody takes (no way to the internet)
        // stays in the socket, and the next one waits for its place.
        let answer = async {
            if let Err(e) = socket.send_to(&sntp::request(cookie), (*server, sntp::PORT)).await {
                log::warn!("wifi: asking for the time failed: {e:?}");
            }
            let mut packet = [0; sntp::PACKET];
            loop {
                // Anything else that arrives is skipped, until the time's up.
                if let Ok((n, _)) = socket.recv_from(&mut packet).await
                    && let Some(utc) = packet.get(..n).and_then(|p| sntp::parse(p, cookie))
                {
                    return utc;
                }
            }
        };
        if let Ok(utc) = with_timeout(TIME_LIMIT, answer).await {
            log::info!("wifi: a time server answered");
            return Some(utc);
        }
    }
    log::warn!("wifi: no time server answered");
    None
}

fn radio_error(e: WifiError) -> Failure {
    log::error!("wifi: {e:?}");
    Failure::Radio
}

/// Why the network didn't take Kinda, as far as the driver can tell.
fn why_refused(reason: DisconnectReason, has_password: bool) -> Failure {
    #[expect(clippy::wildcard_enum_match_arm, reason = "esp-radio's enum has over 60 reasons and may get more")]
    match reason {
        DisconnectReason::NoAccessPointFound
        | DisconnectReason::NoAccessPointFoundWithCompatibleSecurity
        | DisconnectReason::NoAccessPointFoundInAuthmodeThreshold
        | DisconnectReason::NoAccessPointFoundInRssiThreshold => Failure::OutOfReach,
        // A router can't say "wrong password": the exchange just fails.
        DisconnectReason::FourWayHandshakeTimeout | DisconnectReason::HandshakeTimeout | DisconnectReason::AuthenticationFailed if has_password => Failure::Password,
        _ => Failure::Refused,
    }
}

fn lock_of(method: Option<AuthenticationMethod>) -> Lock {
    // Whatever else there is, now or later, Kinda can't join.
    match method {
        Some(AuthenticationMethod::None) => Lock::Open,
        Some(
            AuthenticationMethod::Wpa2Personal
            | AuthenticationMethod::WpaWpa2Personal
            | AuthenticationMethod::Wpa3Personal
            | AuthenticationMethod::Wpa2Wpa3Personal
            | AuthenticationMethod::Wpa3ExtPsk
            | AuthenticationMethod::Wpa3ExtPskMixed,
        ) => Lock::Password,
        _ => Lock::Unsupported,
    }
}
