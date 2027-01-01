//! HTTPS connections, with the server's certificate always checked: who
//! signed it, for which host, and its dates. There's no way to turn that off.
//! An address with `http://` is the only way around it, and the user has to
//! type that.
//!
//! The crates are `rustls` and `rustls-rustcrypto`. They build for the chip
//! with Cargo alone and check whole certificate chains. `mbedtls-rs` needs
//! clang, cmake and ninja to build for it, and leaves the dates unchecked by
//! default. `embedded-tls` has only TLS 1.3. Both buffers and all of the
//! handshake's state are on the heap, which on the device is PSRAM.

use alloc::{sync::Arc, vec, vec::Vec};
use core::{task::Poll, time::Duration};

use embedded_io_async::{ErrorKind, ErrorType, Read, Write};
use rustls::{
    CertificateError, ClientConfig, RootCertStore,
    client::{Resumption, UnbufferedClientConnection},
    pki_types::{ServerName, UnixTime},
    time_provider::TimeProvider,
    unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus},
};

use crate::kosync::ConnectError;

/// What arrives is read here: one TLS record at most (16 KB and its frame)
/// and the start of the next.
const INCOMING: usize = (16 << 10) + 512 + 2048;
/// A handshake message may take several records, a chain of certificates for
/// one. More than this isn't a server Kinda wants to talk to.
const MAX_INCOMING: usize = 64 << 10;
/// The most text in one record sent.
const MAX_RECORD: usize = 4 << 10;
/// What a record adds to its text.
const RECORD_FRAME: usize = 64;

/// The time the certificates are checked at.
#[derive(Debug)]
struct Now(u64);

impl TimeProvider for Now {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(Duration::from_secs(self.0)))
    }
}

/// Whom to trust, and what time it is. One for all connections of a job.
#[derive(Clone)]
pub struct Trust(Arc<ClientConfig>);

impl Trust {
    /// The certificate authorities Mozilla trusts. `utc`: seconds since 1970.
    pub fn public(utc: u64) -> Result<Self, ConnectError> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Self::with_roots(roots, utc)
    }

    fn with_roots(roots: RootCertStore, utc: u64) -> Result<Self, ConnectError> {
        let mut config = ClientConfig::builder_with_details(Arc::new(rustls_rustcrypto::provider()), Arc::new(Now(utc)))
            .with_safe_default_protocol_versions()
            .map_err(|_| ConnectError::Secure)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        // A sync makes two connections at most, and a font four. Whether a
        // full handshake each time costs enough to resume them isn't known:
        // see `Tls::advance` for what was measured.
        config.resumption = Resumption::disabled();
        Ok(Self(Arc::new(config)))
    }
}

/// Why a secure connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlsError {
    /// The connection under it failed, or ended without saying goodbye.
    Lost,
    /// The server broke the protocol, or someone on the way did.
    Broken,
}

impl core::fmt::Display for TlsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            TlsError::Lost => "the connection was lost",
            TlsError::Broken => "the secure connection broke",
        })
    }
}

impl core::error::Error for TlsError {}

impl embedded_io_async::Error for TlsError {
    fn kind(&self) -> ErrorKind {
        match self {
            TlsError::Lost => ErrorKind::ConnectionReset,
            TlsError::Broken => ErrorKind::InvalidData,
        }
    }
}

/// A secure connection over `S`.
pub struct Tls<S> {
    stream: S,
    session: UnbufferedClientConnection,
    /// Received and not processed yet: the first `received` bytes.
    incoming: Vec<u8>,
    received: usize,
    /// Encrypted and not sent yet.
    outgoing: Vec<u8>,
    /// Decrypted and not read yet, from `read` on.
    plain: Vec<u8>,
    read: usize,
    /// The server said it sends no more.
    closed: bool,
}

/// What `Tls::advance` came to.
enum Advanced {
    /// The handshake is done, and nothing waits to be processed.
    Ready,
    /// More has to come from the server first.
    NeedsMore,
}

/// Why `Tls::advance` failed.
enum Failed {
    Lost,
    Tls(rustls::Error),
    /// Something that doesn't happen in a client like this one.
    Unexpected,
}

impl<S: Read + Write> Tls<S> {
    /// Makes `stream` secure, for the server named `host`.
    pub async fn connect(stream: S, host: &str, trust: &Trust) -> Result<Self, ConnectError> {
        let name = ServerName::try_from(host).map_err(|_| ConnectError::Name)?.to_owned();
        let session = UnbufferedClientConnection::new(trust.0.clone(), name).map_err(|_| ConnectError::Secure)?;
        let mut tls = Self { stream, session, incoming: vec![0; INCOMING], received: 0, outgoing: Vec::new(), plain: Vec::new(), read: 0, closed: false };
        loop {
            match tls.advance(&mut None).await {
                Ok(Advanced::Ready) => return Ok(tls),
                Ok(Advanced::NeedsMore) if !tls.closed => tls.receive().await.map_err(|_| ConnectError::Secure)?,
                Err(Failed::Tls(rustls::Error::InvalidCertificate(why))) => return Err(certificate_error(&why)),
                Ok(Advanced::NeedsMore) | Err(Failed::Lost | Failed::Tls(_) | Failed::Unexpected) => return Err(ConnectError::Secure),
            }
        }
    }

    /// Processes what came in, and sends what has to go out, until the
    /// session waits for something. Takes `text` and sends it encrypted once
    /// the session can.
    ///
    /// A step of the handshake computes without a pause. The longest checks
    /// all of a server's signatures, two or three. On the device (2027-01-01)
    /// one takes 49 ms with P-256. The default sync server has three with
    /// P-384 (2027-01-01), which wasn't measured: from the key exchange's
    /// times, 24 ms with P-256 and 131 with P-384, it may be 270 ms each, so
    /// 0.8 s in all. The fonts' server has RSA, not measured either. No panel
    /// update runs meanwhile, but inputs wait, so they get their turn between
    /// the steps.
    async fn advance(&mut self, text: &mut Option<&[u8]>) -> Result<Advanced, Failed> {
        loop {
            if self.session.is_handshaking() {
                pause().await;
            }
            let incoming = self.incoming.get_mut(..self.received).ok_or(Failed::Unexpected)?;
            let UnbufferedStatus { mut discard, state } = self.session.process_tls_records(incoming);
            let mut done = None;
            #[expect(clippy::wildcard_enum_match_arm, reason = "`ReadEarlyData` is a server's, and rustls may add others")]
            match state.map_err(Failed::Tls)? {
                ConnectionState::EncodeTlsData(mut state) => {
                    encode(&mut self.outgoing, |buf| match state.encode(buf) {
                        Ok(n) => Ok(n),
                        Err(EncodeError::InsufficientSize(size)) => Err(Some(size.required_size)),
                        Err(EncodeError::AlreadyEncoded) => Err(None),
                    })?;
                }
                ConnectionState::TransmitTlsData(state) => {
                    self.stream.write_all(&self.outgoing).await.map_err(|_| Failed::Lost)?;
                    self.stream.flush().await.map_err(|_| Failed::Lost)?;
                    self.outgoing.clear();
                    state.done();
                }
                ConnectionState::BlockedHandshake => done = Some(Advanced::NeedsMore),
                ConnectionState::WriteTraffic(mut state) => {
                    if let Some(text) = text.take() {
                        encode(&mut self.outgoing, |buf| match state.encrypt(text, buf) {
                            Ok(n) => Ok(n),
                            Err(EncryptError::InsufficientSize(size)) => Err(Some(size.required_size)),
                            Err(EncryptError::EncryptExhausted) => Err(None),
                        })?;
                        self.stream.write_all(&self.outgoing).await.map_err(|_| Failed::Lost)?;
                        self.outgoing.clear();
                    }
                    done = Some(Advanced::Ready);
                }
                ConnectionState::ReadTraffic(mut state) => {
                    while let Some(record) = state.next_record() {
                        let record = record.map_err(Failed::Tls)?;
                        discard += record.discard;
                        self.plain.extend_from_slice(record.payload);
                    }
                }
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    self.closed = true;
                    done = Some(Advanced::NeedsMore);
                }
                _ => return Err(Failed::Unexpected),
            }
            if discard > 0 {
                let left = self.received.checked_sub(discard).ok_or(Failed::Unexpected)?;
                self.incoming.copy_within(discard..self.received, 0);
                self.received = left;
            }
            if let Some(done) = done {
                return Ok(done);
            }
        }
    }

    /// Waits for more from the server.
    async fn receive(&mut self) -> Result<(), TlsError> {
        if self.received == self.incoming.len() {
            if self.incoming.len() >= MAX_INCOMING {
                return Err(TlsError::Broken);
            }
            self.incoming.resize((self.incoming.len() * 2).min(MAX_INCOMING), 0);
        }
        let room = self.incoming.get_mut(self.received..).unwrap_or_default();
        match self.stream.read(room).await {
            // Without a goodbye, someone may have cut the answer short.
            Ok(0) | Err(_) => Err(TlsError::Lost),
            Ok(n) => {
                self.received += n.min(self.incoming.len() - self.received);
                Ok(())
            }
        }
    }
}

/// Appends what `write` encodes to `out`, which grows if it asks for more
/// room (`Err(Some(size))`).
fn encode(out: &mut Vec<u8>, mut write: impl FnMut(&mut [u8]) -> Result<usize, Option<usize>>) -> Result<(), Failed> {
    let start = out.len();
    let mut room = MAX_RECORD + RECORD_FRAME;
    // Once to learn the size, once more with it.
    for _ in 0..2 {
        out.resize(start + room, 0);
        match write(out.get_mut(start..).unwrap_or_default()) {
            Ok(n) => {
                out.truncate(start + n);
                return Ok(());
            }
            Err(Some(size)) if size <= MAX_INCOMING => room = size,
            Err(_) => break,
        }
    }
    Err(Failed::Unexpected)
}

/// What to tell the user. No case lets the connection go on. A signature of a
/// kind Kinda can't check is its own limit, not the certificate's fault.
fn certificate_error(why: &CertificateError) -> ConnectError {
    log_reason(why);
    #[expect(clippy::wildcard_enum_match_arm, reason = "the rest are faults of the certificate itself, and rustls may add others")]
    match why {
        CertificateError::Expired | CertificateError::ExpiredContext { .. } | CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => ConnectError::Date,
        CertificateError::UnsupportedSignatureAlgorithmContext { .. } | CertificateError::UnsupportedSignatureAlgorithmForPublicKeyContext { .. } => ConnectError::Secure,
        _ => ConnectError::Certificate,
    }
}

/// Lets Kinda's other tasks run.
async fn pause() {
    let mut paused = false;
    core::future::poll_fn(|cx| {
        if core::mem::replace(&mut paused, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// What was wrong with the certificate, in words without the host's name.
fn log_reason(why: &CertificateError) {
    #[expect(clippy::wildcard_enum_match_arm, reason = "the rest are faults of the certificate itself, and rustls may add others")]
    let why = match why {
        CertificateError::Expired | CertificateError::ExpiredContext { .. } => "it's expired",
        CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => "it's not valid yet",
        CertificateError::UnknownIssuer => "nobody known signed it",
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => "it's for another host",
        _ => "it's not good",
    };
    log::warn!("tls: the server's certificate was refused: {why}");
}

impl<S> ErrorType for Tls<S> {
    type Error = TlsError;
}

impl<S: Read + Write> Read for Tls<S> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, TlsError> {
        loop {
            let waiting = self.plain.get(self.read..).unwrap_or_default();
            if !waiting.is_empty() || buf.is_empty() {
                let n = waiting.len().min(buf.len());
                let (to, from) = (buf.get_mut(..n).unwrap_or_default(), waiting.get(..n).unwrap_or_default());
                to.copy_from_slice(from);
                self.read += n;
                return Ok(n);
            }
            (self.read, self.plain) = (0, core::mem::take(&mut self.plain));
            self.plain.clear();
            if self.closed {
                return Ok(0);
            }
            self.advance(&mut None).await.map_err(traffic_error)?;
            if self.plain.is_empty() && !self.closed {
                self.receive().await?;
            }
        }
    }
}

impl<S: Read + Write> Write for Tls<S> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, TlsError> {
        let piece = buf.get(..buf.len().min(MAX_RECORD)).unwrap_or_default();
        if piece.is_empty() {
            return Ok(0);
        }
        let mut text = Some(piece);
        while text.is_some() {
            match self.advance(&mut text).await.map_err(traffic_error)? {
                Advanced::Ready => {}
                Advanced::NeedsMore if self.closed => return Err(TlsError::Lost),
                Advanced::NeedsMore => self.receive().await?,
            }
        }
        Ok(piece.len())
    }

    async fn flush(&mut self) -> Result<(), TlsError> {
        self.stream.flush().await.map_err(|_| TlsError::Lost)
    }
}

#[expect(clippy::needless_pass_by_value, reason = "for `map_err`")]
fn traffic_error(e: Failed) -> TlsError {
    match e {
        Failed::Lost => TlsError::Lost,
        Failed::Tls(_) | Failed::Unexpected => TlsError::Broken,
    }
}

/// A connection that's secure or, if the user asked for `http://`, plain.
pub enum Connection<S> {
    /// Boxed: its state is over a KB.
    Secure(alloc::boxed::Box<Tls<S>>),
    Plain(S),
}

impl<S: Read + Write> ErrorType for Connection<S> {
    type Error = TlsError;
}

impl<S: Read + Write> Read for Connection<S> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, TlsError> {
        match self {
            Connection::Secure(tls) => tls.read(buf).await,
            Connection::Plain(stream) => stream.read(buf).await.map_err(|_| TlsError::Lost),
        }
    }
}

impl<S: Read + Write> Write for Connection<S> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, TlsError> {
        match self {
            Connection::Secure(tls) => tls.write(buf).await,
            Connection::Plain(stream) => stream.write(buf).await.map_err(|_| TlsError::Lost),
        }
    }

    async fn flush(&mut self) -> Result<(), TlsError> {
        match self {
            Connection::Secure(tls) => tls.flush().await,
            Connection::Plain(stream) => stream.flush().await.map_err(|_| TlsError::Lost),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        io::{Read as _, Write as _},
        rc::Rc,
    };

    use rustls::{
        ServerConfig, ServerConnection, SupportedProtocolVersion,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
        version::{TLS12, TLS13},
    };

    use super::*;
    use crate::testing::block_on;

    const CA: &[u8] = include_bytes!("../testdata/ca.der");
    const EC: (&[u8], &[u8]) = (include_bytes!("../testdata/server.der"), include_bytes!("../testdata/server.key.der"));
    const RSA: (&[u8], &[u8]) = (include_bytes!("../testdata/rsa.der"), include_bytes!("../testdata/rsa.key.der"));
    /// 2027-07-01: the certificates are good for 2027.
    const IN_2027: u64 = 1_814_400_000;
    const IN_2029: u64 = 1_877_472_000;
    const IN_2026: u64 = 1_782_864_000;

    /// A TLS server at the other end, in memory. It answers each line with
    /// `reply`, and breaks what it sends as told.
    struct Server {
        tls: ServerConnection,
        reply: Vec<u8>,
        asked: Vec<u8>,
        /// Encrypted bytes on their way to the client.
        out: Vec<u8>,
        /// How much the client gets at a time.
        piece: usize,
        /// Flip a bit in this byte of all that's sent.
        damage: Option<usize>,
        /// Hang up after this many bytes.
        cut: Option<usize>,
        sent: usize,
        goodbye: bool,
    }

    #[derive(Clone)]
    struct Link(Rc<RefCell<Server>>);

    fn server((cert, key): (&'static [u8], &'static [u8]), version: &'static SupportedProtocolVersion, reply: &[u8]) -> Link {
        let config = ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(cert)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
            .unwrap();
        let tls = ServerConnection::new(Arc::new(config)).unwrap();
        Link(Rc::new(RefCell::new(Server { tls, reply: reply.to_vec(), asked: vec![], out: vec![], piece: 700, damage: None, cut: None, sent: 0, goodbye: true })))
    }

    impl ErrorType for Link {
        type Error = ErrorKind;
    }

    impl Read for Link {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, ErrorKind> {
            let s = &mut *self.0.borrow_mut();
            while s.tls.wants_write() {
                s.tls.write_tls(&mut s.out).unwrap();
            }
            let left = s.cut.map_or(usize::MAX, |cut| cut.saturating_sub(s.sent));
            let n = buf.len().min(s.piece).min(s.out.len()).min(left);
            for (i, (to, from)) in buf.iter_mut().zip(s.out.drain(..n)).enumerate() {
                *to = from ^ u8::from(s.damage == Some(s.sent + i));
            }
            s.sent += n;
            Ok(n)
        }
    }

    impl Write for Link {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, ErrorKind> {
            let s = &mut *self.0.borrow_mut();
            let mut input = buf;
            while !input.is_empty() {
                s.tls.read_tls(&mut input).unwrap();
                if s.tls.process_new_packets().is_err() {
                    return Ok(buf.len());
                }
                // Nothing to read yet is an error here.
                if s.tls.reader().read_to_end(&mut s.asked).is_err() && s.asked.ends_with(b"\n") && !s.reply.is_empty() {
                    let reply = core::mem::take(&mut s.reply);
                    // More than its buffer holds at once.
                    for part in reply.chunks(8000) {
                        s.tls.writer().write_all(part).unwrap();
                        while s.tls.wants_write() {
                            s.tls.write_tls(&mut s.out).unwrap();
                        }
                    }
                    if s.goodbye {
                        s.tls.send_close_notify();
                    }
                }
            }
            Ok(buf.len())
        }

        async fn flush(&mut self) -> Result<(), ErrorKind> {
            Ok(())
        }
    }

    fn trust(utc: u64) -> Trust {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(CA)).unwrap();
        Trust::with_roots(roots, utc).unwrap()
    }

    /// Asks `link` for its reply, as the client would.
    fn ask(link: &Link, host: &str, trust: &Trust) -> Result<Result<Vec<u8>, TlsError>, ConnectError> {
        block_on(async {
            let mut tls = Tls::connect(link.clone(), host, trust).await?;
            let mut got = vec![];
            let mut buf = [0; 999];
            Ok(async {
                tls.write_all(b"hello\n").await?;
                loop {
                    match tls.read(&mut buf).await? {
                        0 => return Ok(got),
                        n => got.extend_from_slice(&buf[..n]),
                    }
                }
            }
            .await)
        })
    }

    #[test]
    fn talks_to_a_server_it_trusts() {
        // Longer than a record, and than all buffers.
        let long: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
        for (cert, version) in [(EC, &TLS13), (EC, &TLS12), (RSA, &TLS13), (RSA, &TLS12)] {
            for (reply, piece) in [(&b"hi"[..], 1), (&long, 1400), (&long, 100_000)] {
                let link = server(cert, version, reply);
                link.0.borrow_mut().piece = piece;
                let got = ask(&link, "books.test", &trust(IN_2027)).unwrap().unwrap();
                assert!(got == reply, "{version:?}: {} of {} bytes", got.len(), reply.len());
                assert_eq!(link.0.borrow().asked, b"hello\n");
            }
        }
    }

    #[test]
    fn refuses_a_certificate_that_isnt_good() {
        let refused = |host: &str, trust: &Trust| ask(&server(EC, &TLS13, b"hi"), host, trust).err();
        assert_eq!(refused("other.test", &trust(IN_2027)), Some(ConnectError::Certificate), "another host's");
        assert_eq!(refused("books.test", &trust(IN_2029)), Some(ConnectError::Date), "expired");
        assert_eq!(refused("books.test", &trust(IN_2026)), Some(ConnectError::Date), "not valid yet");
        assert_eq!(refused("books.test", &Trust::public(IN_2027).unwrap()), Some(ConnectError::Certificate), "signed by nobody known");
        assert_eq!(refused("192.168.1.5", &trust(IN_2027)), Some(ConnectError::Certificate), "an address");
        // Nothing was asked of any of them.
        let link = server(EC, &TLS12, b"hi");
        assert!(ask(&link, "other.test", &trust(IN_2027)).is_err());
        assert!(link.0.borrow().asked.is_empty());
    }

    /// Any bit changed on the way ends the connection, with an error.
    #[test]
    fn a_changed_bit_never_gets_through() {
        let trust = trust(IN_2027);
        for version in [&TLS13, &TLS12] {
            let whole = server(EC, version, b"the reply");
            ask(&whole, "books.test", &trust).unwrap().unwrap();
            let size = whole.0.borrow().sent;
            for at in (0..size).step_by(7) {
                let link = server(EC, version, b"the reply");
                link.0.borrow_mut().damage = Some(at);
                if let Ok(Ok(got)) = ask(&link, "books.test", &trust) {
                    // A record's own version number means nothing, and is
                    // the only thing nobody checks.
                    assert_eq!(got, b"the reply", "{version:?} byte {at} of {size}");
                }
            }
        }
    }

    #[test]
    fn a_connection_cut_short_is_an_error_and_never_hangs() {
        let trust = trust(IN_2027);
        // RSA: its signatures always have the same length.
        let whole = server(RSA, &TLS13, b"the reply");
        ask(&whole, "books.test", &trust).unwrap().unwrap();
        let size = whole.0.borrow().sent;
        for cut in (0..size).step_by(13) {
            let link = server(RSA, &TLS13, b"the reply");
            link.0.borrow_mut().cut = Some(cut);
            assert!(!matches!(ask(&link, "books.test", &trust), Ok(Ok(_))), "cut at {cut} of {size}");
        }
        // All of it, but no goodbye: it may have been longer.
        let link = server(EC, &TLS13, b"the reply");
        link.0.borrow_mut().goodbye = false;
        assert_eq!(ask(&link, "books.test", &trust), Ok(Err(TlsError::Lost)));
    }

    #[test]
    fn a_server_that_doesnt_speak_tls_is_an_error() {
        for answer in [&b"HTTP/1.1 400 Bad Request\r\n\r\n"[..], b"SSH-2.0-OpenSSH_9.9\r\n", &vec![0x16; 100_000], &vec![0; 100_000], b""] {
            let stream = crate::testing::Script::new(answer, 5000);
            assert!(matches!(block_on(Tls::connect(stream, "books.test", &trust(IN_2027))), Err(ConnectError::Secure)));
        }
        let long = "a".repeat(300);
        let stream = crate::testing::Script::new(b"", 1);
        assert!(matches!(block_on(Tls::connect(stream, &long, &trust(IN_2027))), Err(ConnectError::Name)));
    }

    /// The real world's certificates: whether RustCrypto reads the chains
    /// public servers send, and the roots cover them. Sends no request.
    #[test]
    #[ignore = "needs the internet: cargo test -p kinda-net --features tls -- --ignored"]
    fn public_servers_are_trusted() {
        struct Host(std::net::TcpStream);
        impl ErrorType for Host {
            type Error = ErrorKind;
        }
        impl Read for Host {
            async fn read(&mut self, buf: &mut [u8]) -> Result<usize, ErrorKind> {
                self.0.read(buf).map_err(|_| ErrorKind::Other)
            }
        }
        impl Write for Host {
            async fn write(&mut self, buf: &[u8]) -> Result<usize, ErrorKind> {
                self.0.write(buf).map_err(|_| ErrorKind::Other)
            }
            async fn flush(&mut self) -> Result<(), ErrorKind> {
                Ok(())
            }
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let trust = Trust::public(now).unwrap();
        let connect = |host: &str| {
            let stream = std::net::TcpStream::connect((host, 443)).ok()?;
            Some(block_on(Tls::connect(Host(stream), host, &trust)).map(|_| ()))
        };
        for host in ["sync.koreader.rocks", "github.com", "raw.githubusercontent.com", "letsencrypt.org", "www.google.com", "www.cloudflare.com", "www.microsoft.com", "www.amazon.com"] {
            println!("{host}: {:?}", connect(host));
        }
        for host in ["expired.badssl.com", "self-signed.badssl.com", "wrong.host.badssl.com", "untrusted-root.badssl.com"] {
            let refused = connect(host);
            println!("{host}: {refused:?}");
            assert!(!matches!(refused, Some(Ok(()))), "{host}");
        }
    }
}
