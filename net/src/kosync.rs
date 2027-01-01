//! A KOReader sync client: one reading position per book and account, on a
//! server the user picks. Protocol notes with sources:
//! https://github.com/pid1/kosync-conformance (SPEC.md).

use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::{fmt, future::Future};

use embedded_io_async::{Read, Write};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use zeroize::Zeroizing;

use crate::{
    docid,
    http::{self, HttpError, Request, Response},
    secret::Secret,
    server::Server,
};

/// KOReader's own public server, its default too.
pub const DEFAULT_SERVER: &str = "https://sync.koreader.rocks";
/// What this device calls itself to the server and the user's other devices.
pub const DEVICE: &str = "Kinda";
/// The longest answer read. A position is a few hundred bytes.
const MAX_ANSWER: usize = 8 << 10;
/// The longest position and device name taken from a server.
const MAX_PROGRESS: usize = 2048;
const MAX_DEVICE: usize = 100;
/// The reference server picks its API version from this.
const ACCEPT: (&str, &str) = ("accept", "application/vnd.koreader.v1+json");

/// Who syncs where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub server: Server,
    pub user: String,
    /// The password's MD5, which is all the protocol ever sends or needs, so
    /// the password itself is never kept.
    pub key: Secret,
}

impl Account {
    /// `None` if the user name can't be one: the servers refuse an empty one
    /// and one with a colon, and a header can't carry all others.
    pub fn new(server: Server, user: &str, password: &Secret) -> Option<Self> {
        let fits = !user.is_empty() && !password.is_empty() && user.bytes().all(|b| b.is_ascii_graphic() && b != b':');
        fits.then(|| Self { server, user: String::from(user), key: Secret::new(docid::md5_hex(password.reveal())) })
    }
}

/// A place in a book, as KOReader writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// An XPointer: `/body/DocFragment[11]/body/div/p[7]/text().123`.
    pub progress: String,
    /// How far into the book, 0 to 1.
    pub percentage: f64,
}

/// What the server holds for a book.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub place: Place,
    /// The device that sent it, for the user to read.
    pub device: String,
    pub device_id: Option<String>,
    /// When, in seconds since 1970 by the server's clock.
    pub timestamp: Option<u64>,
}

/// Why no connection to the server came up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// No such host.
    Name,
    /// Nobody answers there.
    Refused,
    /// The certificate isn't good for this host: expired, self-signed, or
    /// someone else's.
    Certificate,
    /// It's out of date by the time Kinda knows, which may be wrong itself.
    Date,
    /// The secure connection failed for another reason.
    Secure,
    /// The time isn't known, so no certificate can be checked.
    NoClock,
}

/// Why a request to the server failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncError {
    Connect(ConnectError),
    Http(HttpError),
    /// Wrong user name or password.
    SignIn,
    /// Someone has this user name already.
    Taken,
    /// The server takes no new accounts.
    Closed,
    /// The server says no with this status, and nothing Kinda knows.
    Status(u16),
    /// The answer makes no sense: perhaps it isn't a sync server.
    Garbled,
}

impl From<HttpError> for SyncError {
    fn from(e: HttpError) -> Self {
        SyncError::Http(e)
    }
}

/// Opens connections to servers, with TLS where the address says so. Requests
/// wait as long as the connection does, so the caller sets a limit.
pub trait Connect {
    /// It may use buffers of `self`: one is open at a time.
    type Connection<'c>: Read + Write
    where
        Self: 'c;

    fn connect(&mut self, server: &Server) -> impl Future<Output = Result<Self::Connection<'_>, ConnectError>>;
}

/// Makes `account` on its server.
pub async fn register(net: &mut impl Connect, account: &Account) -> Result<(), SyncError> {
    #[derive(Serialize)]
    struct New<'a> {
        username: &'a str,
        /// The MD5, as in every other request.
        password: &'a str,
    }
    let new = New { username: &account.user, password: account.key.reveal() };
    let body = Zeroizing::new(serde_json::to_vec(&new).map_err(|_| SyncError::Garbled)?);
    let answer = send(net, &account.server, &Request { method: "POST", path: "/users/create", headers: &[ACCEPT], body: Some(&body) }).await?;
    /// 402 means two things; the code tells which.
    const TAKEN: u32 = 2002;
    const CLOSED: u32 = 2005;
    match (answer.status, error_code(&answer.body)) {
        (200 | 201, _) => Ok(()),
        (402, Some(CLOSED)) | (403, Some(CLOSED) | None) => Err(SyncError::Closed),
        (402, Some(TAKEN) | None) | (409, _) => Err(SyncError::Taken),
        (status, _) => Err(SyncError::Status(status)),
    }
}

/// Checks the user name and password.
pub async fn sign_in(net: &mut impl Connect, account: &Account) -> Result<(), SyncError> {
    let answer = ask(net, account, "GET", "/users/auth", None).await?;
    // A page that isn't a sync server's may answer 200 to anything.
    if is_object(&answer) { Ok(()) } else { Err(SyncError::Garbled) }
}

/// The place the server holds for `document`, if any device sent one.
pub async fn pull(net: &mut impl Connect, account: &Account, document: &str) -> Result<Option<Remote>, SyncError> {
    let path = format!("/syncs/progress/{document}");
    match ask(net, account, "GET", &path, None).await {
        Ok(body) => remote(&body),
        // The reference server answers 200 and `{}` for a book it doesn't
        // know; some others answer 404.
        Err(SyncError::Status(404)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Puts `place` on the server as the one for `document`.
pub async fn push(net: &mut impl Connect, account: &Account, document: &str, place: &Place, device_id: &str) -> Result<(), SyncError> {
    #[derive(Serialize)]
    struct Put<'a> {
        document: &'a str,
        progress: &'a str,
        percentage: f64,
        device: &'a str,
        device_id: &'a str,
    }
    let put = Put { document, progress: &place.progress, percentage: rounded(place.percentage), device: DEVICE, device_id };
    let body = serde_json::to_vec(&put).map_err(|_| SyncError::Garbled)?;
    ask(net, account, "PUT", "/syncs/progress", Some(&body)).await.map(drop)
}

/// What to do on a sync server.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    /// Check the user name and password.
    SignIn,
    /// Make the account.
    Register,
    /// Send the place of `document` unless the server has another.
    Sync { document: String, place: Place, device_id: String },
    /// Send it over the place `seen` there, which the user gave up. If
    /// another device sent one since, they're asked again.
    Send { document: String, place: Place, device_id: String, seen: Box<Place> },
}

/// Does `task`. `Synced::Sent` also says that an account is good.
pub async fn run(net: &mut impl Connect, account: &Account, task: &Task) -> Result<Synced, SyncError> {
    match task {
        Task::SignIn => sign_in(net, account).await?,
        Task::Register => register(net, account).await?,
        Task::Sync { document, place, device_id } => return sync(net, account, document, place, device_id).await,
        Task::Send { document, place, device_id, seen } => {
            if let Some(remote) = pull(net, account, document).await?
                && remote.place != **seen
                && remote.place.progress != place.progress
            {
                return Ok(Synced::Other(remote));
            }
            push(net, account, document, place, device_id).await?;
        }
    }
    Ok(Synced::Sent)
}

/// What a sync came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Synced {
    /// The server has this device's place now.
    Sent,
    /// It had the same place already.
    Same,
    /// It has another place, and nothing was changed: the user has to choose.
    Other(Remote),
}

/// How far behind the server this device may be and still overwrite a place
/// it sent itself: about what a change of the font moves a page's start.
const SLIPPED: f64 = 0.005;

/// Sends `place` to the server unless it has another one. A place this device
/// sent earlier is simply replaced, but not by one further back: that may be a
/// device that lost its own (a new card), and then the server has the only
/// copy.
pub async fn sync(net: &mut impl Connect, account: &Account, document: &str, place: &Place, device_id: &str) -> Result<Synced, SyncError> {
    if let Some(remote) = pull(net, account, document).await? {
        if remote.place.progress == place.progress {
            return Ok(Synced::Same);
        }
        let own = remote.device_id.as_deref() == Some(device_id);
        if !own || place.percentage + SLIPPED < remote.place.percentage {
            return Ok(Synced::Other(remote));
        }
    }
    push(net, account, document, place, device_id).await?;
    Ok(Synced::Sent)
}

/// What tells this device from the user's others, for a chip without an id of
/// its own (`DeviceKey::device_id`). It's made from the MAC address, and
/// whoever tries all 16 million of a maker's can work that out.
pub fn device_id(mac: [u8; 6]) -> String {
    docid::md5_hex(&format!("kinda {}", docid::hex(&mac))).to_ascii_uppercase()
}

/// KOReader sends and compares percentages with four decimals.
pub fn rounded(percentage: f64) -> f64 {
    // Positive and at most 10,000 after the clamp, so cutting after adding a
    // half rounds, and the cast fits.
    f64::from((percentage.clamp(0.0, 1.0) * 10_000.0 + 0.5) as u32) / 10_000.0
}

/// A request with the account's headers. The body of a 200 answer.
async fn ask(net: &mut impl Connect, account: &Account, method: &str, path: &str, body: Option<&[u8]>) -> Result<Vec<u8>, SyncError> {
    let headers = [ACCEPT, ("x-auth-user", account.user.as_str()), ("x-auth-key", account.key.reveal())];
    let answer = send(net, &account.server, &Request { method, path, headers: &headers, body }).await?;
    match answer.status {
        200..=202 => Ok(answer.body),
        401 => Err(SyncError::SignIn),
        status => Err(SyncError::Status(status)),
    }
}

async fn send(net: &mut impl Connect, server: &Server, request: &Request<'_>) -> Result<Response, SyncError> {
    let mut connection = net.connect(server).await.map_err(SyncError::Connect)?;
    Ok(http::exchange(&mut connection, server, request, MAX_ANSWER).await?)
}

/// The `code` in an error's body.
fn error_code(body: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    struct Error {
        code: u32,
    }
    serde_json::from_slice::<Error>(body).ok().map(|e| e.code)
}

/// A position as the server sends it. Servers differ: some send numbers as
/// text, or a page number where others have text.
#[derive(Deserialize)]
struct Stored {
    #[serde(default, deserialize_with = "loose_number")]
    percentage: Option<f64>,
    #[serde(default, deserialize_with = "loose_text")]
    progress: Option<String>,
    #[serde(default, deserialize_with = "loose_text")]
    device: Option<String>,
    #[serde(default, deserialize_with = "loose_text")]
    device_id: Option<String>,
    #[serde(default, deserialize_with = "loose_number")]
    timestamp: Option<f64>,
}

/// Whether `body` is a whole JSON object. Reading into `serde_json::Value`
/// would tell too, but by recursion: a few KB of nested brackets from a
/// server would take more stack than the device has.
fn is_object(body: &[u8]) -> bool {
    body.trim_ascii_start().starts_with(b"{") && serde_json::from_slice::<IgnoredAny>(body).is_ok()
}

/// A number or a text, whatever a server sends for it. All else is skipped
/// without recursion, and reads as `None`.
enum Loose {
    Number(f64),
    Text(String),
    None,
}

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Loose;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("anything")
            }

            fn visit_f64<E>(self, n: f64) -> Result<Loose, E> {
                Ok(Loose::Number(n))
            }

            #[expect(clippy::cast_precision_loss, reason = "times and percentages are far below 2^53")]
            fn visit_u64<E>(self, n: u64) -> Result<Loose, E> {
                Ok(Loose::Number(n as f64))
            }

            #[expect(clippy::cast_precision_loss, reason = "as above")]
            fn visit_i64<E>(self, n: i64) -> Result<Loose, E> {
                Ok(Loose::Number(n as f64))
            }

            fn visit_str<E>(self, s: &str) -> Result<Loose, E> {
                Ok(Loose::Text(String::from(s)))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Loose, E> {
                Ok(Loose::None)
            }

            fn visit_unit<E>(self) -> Result<Loose, E> {
                Ok(Loose::None)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Loose, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Loose::None)
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Loose, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Loose::None)
            }
        }
        d.deserialize_any(Any)
    }
}

fn loose_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Loose::deserialize(d)? {
        Loose::Number(n) => Some(n),
        Loose::Text(s) => s.trim().parse().ok(),
        Loose::None => None,
    }
    .filter(|n: &f64| n.is_finite()))
}

fn loose_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Loose::deserialize(d)? {
        Loose::Text(s) => Some(s),
        // A page number: "56".
        Loose::Number(n) => Some(format!("{n}")),
        Loose::None => None,
    })
}

fn remote(body: &[u8]) -> Result<Option<Remote>, SyncError> {
    // serde would read `[]` as an object with every field missing.
    if !is_object(body) {
        return Err(SyncError::Garbled);
    }
    let stored: Stored = serde_json::from_slice(body).map_err(|_| SyncError::Garbled)?;
    // KOReader itself tells an unknown book by this field missing.
    let Some(percentage) = stored.percentage else { return Ok(None) };
    // An odd one must not end syncing for this book: the user sees about
    // where it is, and may send their own over it.
    let percentage = percentage.clamp(0.0, 1.0);
    let progress = stored.progress.filter(|p| p.len() <= MAX_PROGRESS).unwrap_or_default();
    let mut device: String = stored.device.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    if let Some((cut, _)) = device.char_indices().nth(MAX_DEVICE) {
        device.truncate(cut);
    }
    // Past 2^53 or negative: not a time.
    let timestamp = stored.timestamp.filter(|t| (0.0..9e15).contains(t)).map(|t| t as u64);
    Ok(Some(Remote { place: Place { progress, percentage }, device, device_id: stored.device_id, timestamp }))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    use super::*;
    use crate::testing::{Script, block_on};

    const DOC: &str = "59d481d168cca6267322f150c5f6a2a3";

    fn account(user: &str, password: &str) -> Account {
        Account::new(Server::parse("books.home").unwrap(), user, &Secret::from(password)).unwrap()
    }

    /// Answers each connection with the next of `answers`.
    struct Answers(Vec<&'static str>);

    impl Connect for Answers {
        type Connection<'c> = Script;

        async fn connect(&mut self, _: &Server) -> Result<Script, ConnectError> {
            if self.0.is_empty() { Err(ConnectError::Refused) } else { Ok(Script::new(self.0.remove(0).as_bytes(), 50)) }
        }
    }

    fn pulled(body: &str) -> Result<Option<Remote>, SyncError> {
        remote(body.as_bytes())
    }

    /// A sync server in memory, as the reference one behaves (SPEC.md, 5).
    #[derive(Default)]
    struct Shelf {
        users: HashMap<String, String>,
        places: HashMap<(String, String), serde_json::Value>,
    }

    impl Shelf {
        fn answer(&mut self, request: &str) -> (u16, String) {
            let (head, body) = request.split_once("\r\n\r\n").unwrap();
            let mut lines = head.lines();
            let mut first = lines.next().unwrap().split(' ');
            let (method, path) = (first.next().unwrap(), first.next().unwrap());
            let headers: HashMap<_, _> = lines.map(|l| l.split_once(": ").unwrap()).collect();
            if headers.get("accept") != Some(&"application/vnd.koreader.v1+json") {
                return (412, r#"{"message":"Invalid Accept header format.","code":101}"#.into());
            }
            let json: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            if (method, path) == ("POST", "/users/create") {
                let user = json["username"].as_str().unwrap().to_string();
                if self.users.contains_key(&user) {
                    return (402, r#"{"message":"Username is already registered.","code":2002}"#.into());
                }
                self.users.insert(user, json["password"].as_str().unwrap().into());
                return (201, "{}".into());
            }
            let user = headers.get("x-auth-user").copied().unwrap_or_default();
            if self.users.get(user).map(String::as_str) != headers.get("x-auth-key").copied() {
                return (401, r#"{"message":"Unauthorized","code":2001}"#.into());
            }
            match (method, path.strip_prefix("/syncs/progress/")) {
                ("GET", Some(doc)) => (200, self.places.get(&(user.into(), doc.into())).map_or("{}".into(), |p| p.to_string().replace('/', "\\/"))),
                ("PUT", _) => {
                    let mut json = json;
                    json["timestamp"] = 1_798_804_800.into();
                    self.places.insert((user.into(), json["document"].as_str().unwrap().into()), json);
                    (200, "{}".into())
                }
                _ => (200, r#"{"authorized":"OK"}"#.into()),
            }
        }
    }

    /// A connection to a `Shelf`, which answers once it's read from.
    struct ToShelf(Rc<RefCell<Shelf>>, Vec<u8>, Option<Script>);

    impl embedded_io_async::ErrorType for ToShelf {
        type Error = core::convert::Infallible;
    }

    impl Read for ToShelf {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
            let Self(shelf, sent, script) = self;
            let script = script.get_or_insert_with(|| {
                let (status, body) = shelf.borrow_mut().answer(core::str::from_utf8(sent).unwrap());
                Script::new(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes(), 33)
            });
            script.read(buf).await
        }
    }

    impl Write for ToShelf {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
            self.1.extend_from_slice(buf);
            Ok(buf.len())
        }

        async fn flush(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    impl Connect for Rc<RefCell<Shelf>> {
        type Connection<'c> = ToShelf;

        async fn connect(&mut self, _: &Server) -> Result<ToShelf, ConnectError> {
            Ok(ToShelf(self.clone(), vec![], None))
        }
    }

    #[test]
    fn an_account_and_a_place_go_to_the_server_and_back() {
        let mut net = Rc::new(RefCell::new(Shelf::default()));
        let me = account("minh", "hoa-sen");
        block_on(async {
            assert_eq!(sign_in(&mut net, &me).await, Err(SyncError::SignIn), "no such account yet");
            register(&mut net, &me).await.unwrap();
            assert_eq!(register(&mut net, &me).await, Err(SyncError::Taken));
            sign_in(&mut net, &me).await.unwrap();
            assert_eq!(sign_in(&mut net, &account("minh", "other")).await, Err(SyncError::SignIn));

            assert_eq!(pull(&mut net, &me, DOC).await, Ok(None), "never read");
            let place = Place { progress: "/body/DocFragment[11]/body/div/p[7]/text().123".into(), percentage: 0.421_349 };
            push(&mut net, &me, DOC, &place, "A1B2").await.unwrap();
            let back = pull(&mut net, &me, DOC).await.unwrap().unwrap();
            assert_eq!(back.place, Place { percentage: 0.4213, ..place });
            assert_eq!((back.device.as_str(), back.device_id.as_deref(), back.timestamp), ("Kinda", Some("A1B2"), Some(1_798_804_800)));
            assert_eq!(push(&mut net, &account("minh", "other"), DOC, &back.place, "A1B2").await, Err(SyncError::SignIn));
        });
        // Only the MD5 of the password went out.
        assert_eq!(net.borrow().users["minh"], docid::md5_hex("hoa-sen"));
    }

    /// Another device's place, or this one's own from further on, is never
    /// overwritten without asking.
    #[test]
    fn a_sync_never_overwrites_another_place() {
        let mut net = Rc::new(RefCell::new(Shelf::default()));
        let me = account("minh", "hoa-sen");
        let at = |percentage: f64| Place { progress: format!("/body/DocFragment[1]/body/p[{}]/text()[1].0", (percentage * 1000.0) as u32), percentage };
        block_on(async {
            register(&mut net, &me).await.unwrap();
            assert_eq!(sync(&mut net, &me, DOC, &at(0.2), "kinda").await, Ok(Synced::Sent), "nothing there yet");
            assert_eq!(sync(&mut net, &me, DOC, &at(0.2), "kinda").await, Ok(Synced::Same));
            assert_eq!(sync(&mut net, &me, DOC, &at(0.3), "kinda").await, Ok(Synced::Sent), "read on");
            assert_eq!(sync(&mut net, &me, DOC, &at(0.298), "kinda").await, Ok(Synced::Sent), "another font");
            // This device lost its place.
            let Ok(Synced::Other(own)) = sync(&mut net, &me, DOC, &at(0.0), "kinda").await else { panic!("asked") };
            assert_eq!(own.place.percentage, 0.298);
            // Another device read on, or back.
            for theirs in [0.5, 0.1] {
                push(&mut net, &me, DOC, &at(theirs), "kobo").await.unwrap();
                let Ok(Synced::Other(other)) = sync(&mut net, &me, DOC, &at(0.3), "kinda").await else { panic!("asked") };
                assert_eq!(other.place, at(theirs));
                assert_eq!(pull(&mut net, &me, DOC).await.unwrap().unwrap().place, at(theirs), "still there");
            }
            // The user stays at their place, having seen 0.1. Another device
            // sends 0.7 before that: they're asked again.
            let send = |seen: f64| Task::Send { document: DOC.into(), place: at(0.3), device_id: "kinda".into(), seen: Box::new(at(seen)) };
            push(&mut net, &me, DOC, &at(0.7), "kobo").await.unwrap();
            let Ok(Synced::Other(other)) = run(&mut net, &me, &send(0.1)).await else { panic!("asked") };
            assert_eq!(other.place, at(0.7));
            assert_eq!(pull(&mut net, &me, DOC).await.unwrap().unwrap().place, at(0.7), "still there");
            assert_eq!(run(&mut net, &me, &send(0.7)).await, Ok(Synced::Sent));
            assert_eq!(pull(&mut net, &me, DOC).await.unwrap().unwrap().place, at(0.3));
            assert_eq!(sync(&mut net, &account("minh", "x"), DOC, &at(0.3), "kinda").await, Err(SyncError::SignIn));
        });
        let id = device_id([1, 2, 3, 4, 5, 6]);
        assert!(id.len() == 32 && id != device_id([1, 2, 3, 4, 5, 7]) && !id.contains("010203"));
    }

    #[test]
    fn user_names_the_protocol_cant_carry_are_refused() {
        let server = Server::parse("books.home").unwrap();
        for (user, password) in [("", "x"), ("a:b", "x"), ("a b", "x"), ("Hà", "x"), ("a\r\nb", "x"), ("minh", "")] {
            assert!(Account::new(server.clone(), user, &Secret::from(password)).is_none(), "{user:?}");
        }
        assert!(!format!("{:?}", account("minh", "hoa-sen")).contains(&docid::md5_hex("hoa-sen")));
    }

    #[test]
    fn each_refusal_says_what_it_was() {
        let me = account("minh", "x");
        let create = |answer: &'static str| block_on(register(&mut Answers(vec![answer]), &me));
        assert_eq!(create("HTTP/1.1 402 X\r\n\r\n{\"code\":2005}"), Err(SyncError::Closed));
        assert_eq!(create("HTTP/1.1 403 X\r\n\r\nno"), Err(SyncError::Closed));
        assert_eq!(create("HTTP/1.1 402 X\r\n\r\n{\"code\":2002}"), Err(SyncError::Taken));
        assert_eq!(create("HTTP/1.1 403 X\r\n\r\n{\"code\":2003}"), Err(SyncError::Status(403)));
        assert_eq!(block_on(sign_in(&mut Answers(vec![]), &me)), Err(SyncError::Connect(ConnectError::Refused)));
        assert_eq!(block_on(sign_in(&mut Answers(vec!["HTTP/1.1 200 OK\r\n\r\n<html>"]), &me)), Err(SyncError::Garbled));
        assert_eq!(block_on(sign_in(&mut Answers(vec!["HTTP/1.1 502 X\r\n\r\n"]), &me)), Err(SyncError::Status(502)));
        assert_eq!(block_on(pull(&mut Answers(vec!["HTTP/1.1 404 X\r\n\r\n"]), &me, DOC)), Ok(None));
        assert_eq!(block_on(pull(&mut Answers(vec!["HTTP/1.1 200 X\r\nContent-Length: 9000\r\n\r\n"]), &me, DOC)), Err(SyncError::Http(HttpError::TooBig)));
    }

    #[test]
    fn answers_of_other_servers_read_too() {
        let place = pulled(r#"{"percentage":"0.5","progress":56,"device":null,"timestamp":"1798804800","extra":[1]}"#).unwrap().unwrap();
        assert_eq!((place.place.percentage, place.place.progress.as_str(), place.device.as_str(), place.timestamp), (0.5, "56", "", Some(1_798_804_800)));
        for none in ["{}", r#"{"document":"x"}"#, r#"{"percentage":null}"#, r#"{"percentage":"NaN"}"#] {
            assert_eq!(pulled(none), Ok(None), "{none}");
        }
        // An odd place is still one the user can choose, or send theirs over.
        let long = format!(r#"{{"percentage":1.0001,"progress":"{}"}}"#, "x".repeat(MAX_PROGRESS + 1));
        assert_eq!(pulled(&long).unwrap().unwrap().place, Place { progress: String::new(), percentage: 1.0 });
        assert_eq!(pulled(r#"{"percentage":-0.1}"#).unwrap().unwrap().place.percentage, 0.0);
    }

    #[test]
    fn bad_answers_are_errors() {
        for bad in ["", "[]", "5", "null", "{"] {
            assert_eq!(pulled(bad), Err(SyncError::Garbled), "{bad}");
        }
        // Nested as deep as an answer can be, in a field that's read, in
        // one that isn't, and never closed. On a stack like the device's.
        let deep = |open: &str, close: &str| format!("{}{}", open.repeat(1000), close.repeat(1000));
        let answers = [
            (format!(r#"{{"percentage":{}}}"#, deep("[", "]")), Ok(None)),
            (format!(r#"{{"device":{},"percentage":null}}"#, deep(r#"{"a":"#, "}").replace(":}", ":1}")), Ok(None)),
            (format!(r#"{{"other":{}}}"#, deep("[", "]")), Ok(None)),
            ("[".repeat(8000), Err(SyncError::Garbled)),
            (format!(r#"{{"percentage":{}"#, "[".repeat(8000)), Err(SyncError::Garbled)),
        ];
        let small = std::thread::Builder::new().stack_size(64 << 10);
        small.spawn(move || answers.into_iter().for_each(|(body, expected)| assert_eq!(pulled(&body), expected))).unwrap().join().unwrap();
        // A device name is shown: no line breaks, and not pages of it.
        let name = format!(r#"{{"percentage":0.5,"device":"a\n{}"}}"#, "ế".repeat(500));
        assert_eq!(pulled(&name).unwrap().unwrap().device.chars().count(), MAX_DEVICE);
    }

    #[test]
    fn percentages_round_as_koreader_does() {
        for (from, to) in [(0.42134, 0.4213), (0.42135, 0.4214), (0.0, 0.0), (1.0, 1.0), (1.7, 1.0), (-1.0, 0.0)] {
            assert_eq!(rounded(from), to);
        }
    }
}
