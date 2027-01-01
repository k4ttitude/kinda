//! The Wi-Fi radio. It's off unless a job the user started needs it, and it
//! goes off when that job ends, fails, runs out of time or is stopped: the
//! driver lives inside `Radio::run`, and dropping it switches the radio off.
//!
//! No panel update runs meanwhile (see `net_job` in `main.rs`). The driver's
//! own tasks run on core 0 above everything of Kinda's, for longer than the
//! 130 µs a panel scan has to spare, so a phase would start late.

use alloc::{boxed::Box, vec, vec::Vec};
use core::net::Ipv4Addr;

use embassy_futures::select::{Either3, select3};
use embassy_net::{
    Config as NetConfig, IpAddress, Stack, StackResources,
    dns::DnsQueryType,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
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
};
use kinda_ui::net::{Access, Done, Failure, Job, Lock, Network, Online, Ssid};

/// The radio's own heap: what the 64 KiB of internal SRAM that the
/// bootloader leaves has over after the SD card's bounce buffer. Wi-Fi
/// buffers and the driver's stacks have to be in internal SRAM; taken from
/// the other statics, the main stack would lose them.
const HEAP_BYTES: usize = esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE - crate::sd::BOUNCE_BYTES - ALIGNING;
/// Lost at most to the bounce buffer's 64-byte alignment.
const ALIGNING: usize = 64;
/// The radio doesn't start with less. Each start gets the whole heap, so this
/// only catches a driver that kept some of it.
const HEAP_NEEDED: usize = HEAP_BYTES - 4096;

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
/// For all that's said to a sync server: up to two connections.
const SYNC_LIMIT: Duration = Duration::from_secs(45);
/// A socket's buffers, in PSRAM.
const RECEIVE_BYTES: usize = 8 << 10;
const SEND_BYTES: usize = 4 << 10;
/// Sockets at once: the address, names, and two of a job's own.
const SOCKETS: usize = 4;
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
/// time. 6 + 8 + 8 buffers are 35 KB at the very most, all at once. That
/// leaves about 14 KB for the driver's stacks, its management frames and the
/// rest. Whether it's enough hasn't been measured on the device yet.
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
}

impl Radio {
    pub fn new(wifi: WIFI<'static>) -> Self {
        Self { wifi }
    }

    /// Does `job`, from the radio's start to its end. Every wait in it has a
    /// limit, and so has all of it. Dropping the future stops the job and the
    /// radio.
    pub async fn run(&mut self, job: &Job) -> Done {
        let done = async {
            match job {
                Job::Look => self.look().await.map(Done::Found),
                Job::Join(access) => self.join(access).await.map(Done::Joined),
                Job::Sync { networks, account, task, utc } => self.sync(networks, account, task, *utc).await,
            }
        };
        with_timeout(JOB_LIMIT, done).await.unwrap_or(Err(Failure::TimedOut)).unwrap_or_else(Done::Failed)
    }

    /// Turns the radio on. It's off once the controller is dropped. Both
    /// block Kinda's other loops for as long as the log line says: no panel
    /// update runs, and an input made meanwhile is only read late.
    fn on(&mut self) -> Result<WifiController<'_>, Failure> {
        // A stack for one of the driver's threads that doesn't fit is a
        // panic, not an error. All of the heap is free when nothing leaked.
        let free = esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into());
        if free < HEAP_NEEDED {
            log::error!("wifi: only {free} bytes of the radio's heap are free");
            return Err(Failure::Radio);
        }
        let started = Instant::now();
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

    /// Joins a network, gets an address and asks for the time.
    async fn join(&mut self, access: &Access) -> Result<Online, Failure> {
        let mut radio = self.on()?;
        connect(&mut radio, access).await?;
        online(&radio, async |stack, address| Ok(Online { address, utc: network_time(stack).await })).await
    }

    /// Joins one of `networks` and does `task` on the account's server. `utc`
    /// is about what time it is, for when no time server answers.
    async fn sync(&mut self, networks: &[Access], account: &Account, task: &SyncTask, utc: Option<u64>) -> Result<Done, Failure> {
        let mut radio = self.on()?;
        // With one saved, joining it tells as fast whether it's there.
        let access = match networks {
            [only] => only,
            _ => {
                let found = scan(&mut radio).await?;
                networks.iter().find(|n| found.iter().any(|f| f.ssid == n.ssid)).ok_or(Failure::OutOfReach)?
            }
        };
        connect(&mut radio, access).await?;
        online(&radio, async |stack, _| {
            // First of all: a certificate is checked against the time.
            let asked = network_time(stack).await;
            // Kinda's clock may be wrong, but it's the best there is.
            let utc = asked.or(utc.filter(|&utc| utc >= sntp::EARLIEST_UNIX_S));
            let mut dialer = Dialer::new(stack, utc);
            let synced = with_timeout(SYNC_LIMIT, kosync::run(&mut dialer, account, task)).await.map_err(|_| Failure::TimedOut)?.map_err(Failure::Sync)?;
            Ok(Done::Synced { synced, utc: asked })
        })
        .await
    }
}

/// The networks nearby.
async fn scan(radio: &mut WifiController<'_>) -> Result<Vec<Network>, Failure> {
    let config = ScanConfig::default();
    let found = with_timeout(SCAN_LIMIT, radio.scan_async(&config)).await.map_err(|_| Failure::TimedOut)?.map_err(radio_error)?;
    // How many, never which: the names tell where the user is.
    log::info!("wifi: {} networks found", found.len());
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
        let started = Instant::now();
        let secure = Tls::connect(socket, &server.host, &trust).await;
        log::info!("wifi: secure connection {} in {} ms", if secure.is_ok() { "made" } else { "refused" }, started.elapsed().as_millis());
        Ok(Connection::Secure(Box::new(secure?)))
    }
}

/// Random bytes for TLS, from the chip's true random numbers: it has those
/// only while the radio is on. Without them there's no TLS, rather than one
/// with keys that could be guessed.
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
