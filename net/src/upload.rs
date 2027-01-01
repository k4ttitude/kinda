//! Sending files to Kinda from a browser: a web server with one page, and a
//! place to put files. Whoever is on the same network can reach it, and plain
//! HTTP is all browsers speak to a bare address. So every path starts with a
//! code that only Kinda's screen shows, files are only ever added, and it runs
//! only while that screen is up.
//!
//! The page sends each file as the body of a `PUT` of its own, so there's no
//! form data to take apart.

use alloc::{format, string::String, vec::Vec};
use core::{cell::Cell, future::Future};

use embedded_io_async::{Read, Write};

/// The longest request line and headers read.
const MAX_HEAD: usize = 8 << 10;
/// What's read from the connection, and handed on, at a time.
pub const PIECE: usize = 16 << 10;
/// The longest file name taken from a path, decoded, in bytes.
const MAX_NAME: usize = 500;
/// The page, with its script and styles in it.
const PAGE: &str = include_str!("upload.html");
/// After this many wrong codes, someone is guessing: with 9,000 codes, 1 in
/// 450 would hit.
const MAX_WRONG_CODES: u32 = 20;

/// Why a file wasn't taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not a kind of file Kinda reads.
    Kind,
    /// The card gave an error, is full, or isn't there.
    Card,
    /// Larger than a file on a FAT card can be.
    TooBig,
    /// Another browser is sending one. This one may come later.
    Busy,
}

impl Refusal {
    /// What the browser shows.
    const fn text(self) -> &'static str {
        match self {
            Refusal::Kind => "File type not supported. Use EPUB, TXT, TTF or OTF files.",
            Refusal::Card => "The file couldn't be saved. Check the SD card.",
            Refusal::TooBig => "This file is too large for the SD card.",
            Refusal::Busy => "Another file is being sent.",
        }
    }
}

/// What lets a browser in: the code, until someone tried too many others.
pub struct Door {
    code: String,
    wrong: Cell<u32>,
}

impl Door {
    pub fn new(code: String) -> Self {
        Self { code, wrong: Cell::new(0) }
    }

    /// Whether there were too many wrong codes. Nobody gets an answer then.
    pub fn is_shut(&self) -> bool {
        self.wrong.get() >= MAX_WRONG_CODES
    }

    /// What follows the code in `path`. `Err` if that isn't there.
    fn open<'p>(&self, path: &'p str) -> Result<&'p str, Served> {
        let path = path.strip_prefix('/').unwrap_or(path);
        let (code, rest) = path.split_at(path.find('/').unwrap_or(path.len()));
        if code == self.code {
            return Ok(rest);
        }
        // Browsers ask for icons of several names by themselves.
        if code.is_empty() || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Served::Nothing);
        }
        self.wrong.set(self.wrong.get().saturating_add(1));
        Err(Served::WrongCode)
    }
}

/// Where the files go.
pub trait Shelf {
    /// Whether another file is arriving.
    fn is_busy(&self) -> bool {
        false
    }
    /// A file called `name` comes, `size` bytes long.
    fn begin(&mut self, name: &str, size: u64) -> impl Future<Output = Result<(), Refusal>>;
    /// Its next bytes. The buffer comes back to be filled again.
    fn piece(&mut self, piece: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Refusal>>;
    /// All of it came.
    fn end(&mut self) -> impl Future<Output = Result<(), Refusal>>;
    /// The rest won't come: forget it.
    fn abort(&mut self) -> impl Future<Output = ()>;
}

/// What became of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    /// The browser got the page, so the user typed the address right.
    Page,
    /// A file arrived.
    File,
    /// A file didn't.
    NoFile,
    /// The path had another code.
    WrongCode,
    /// Nothing useful: an idle connection, or not HTTP.
    Nothing,
}

/// A request, read up to the end of its headers and perhaps some further.
pub struct Head {
    read: Vec<u8>,
    end: usize,
}

/// Reads a request's line and headers. `None` if none came, or it was turned
/// away. A browser sends them at once: the caller sets a limit for it all.
pub async fn head<S: Read + Write>(stream: &mut S) -> Option<Head> {
    let mut read = Vec::with_capacity(1024);
    loop {
        if let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") {
            return Some(Head { read, end: end + 4 });
        }
        if read.len() > MAX_HEAD {
            answer(stream, 431, "text/plain", "Too long.").await;
            return None;
        }
        let mut piece = [0; 512];
        match stream.read(&mut piece).await {
            Ok(n @ 1..) => read.extend_from_slice(piece.get(..n).unwrap_or_default()),
            Ok(0) | Err(_) => return None,
        }
    }
}

/// Answers the request that starts with `head`. It waits as long as `stream`
/// and `shelf` do: the caller watches that files go on arriving.
pub async fn serve<S: Read + Write>(stream: &mut S, head: Head, door: &Door, shelf: &mut impl Shelf) -> Served {
    let Head { mut read, end: head } = head;
    // Here, not only where requests are taken: several may be on their way
    // when the last wrong code comes.
    if door.is_shut() {
        return Served::Nothing;
    }
    let Some(request) = read.get(..head).and_then(Request::parse) else {
        answer(stream, 400, "text/plain", "That wasn't a request.").await;
        return Served::Nothing;
    };
    let path = match door.open(request.path) {
        Ok(path) => path,
        Err(served) => {
            answer(stream, 404, "text/plain", "Page not found. Enter the full address shown on Kinda, including the number at the end.").await;
            return served;
        }
    };
    match (request.method, path) {
        ("GET", "" | "/") => {
            answer(stream, 200, "text/html; charset=utf-8", PAGE).await;
            Served::Page
        }
        // The page asks before it sends a file: one that's refused halfway
        // may never hear why.
        ("GET", "/free") => {
            let (status, text) = if shelf.is_busy() { (503, Refusal::Busy.text()) } else { (200, "Free") };
            answer(stream, status, "text/plain", text).await;
            Served::Nothing
        }
        ("PUT", path) => {
            let name = path.strip_prefix('/').and_then(percent_decoded);
            let (Some(name), Some(size)) = (name, request.size) else {
                answer(stream, 400, "text/plain", "The file needs a name and a size.").await;
                return Served::NoFile;
            };
            let start = read.split_off(head);
            match take(stream, shelf, &name, size, start).await {
                Ok(()) => {
                    answer(stream, 200, "text/plain", "Done").await;
                    Served::File
                }
                Err(why) => {
                    if let Some(why) = why {
                        // The page tries again after a 503.
                        let status = if why == Refusal::Busy { 503 } else { 422 };
                        answer(stream, status, "text/plain", why.text()).await;
                    }
                    Served::NoFile
                }
            }
        }
        _ => {
            answer(stream, 404, "text/plain", "Page not found.").await;
            Served::Nothing
        }
    }
}

/// Hands a file of `size` bytes to `shelf`; `start` of it was read already.
/// The error is why it was refused, or `None` if the connection broke.
async fn take<S: Read + Write>(stream: &mut S, shelf: &mut impl Shelf, name: &str, size: u64, mut start: Vec<u8>) -> Result<(), Option<Refusal>> {
    shelf.begin(name, size).await.map_err(Some)?;
    // What's behind the file's end belongs to nothing.
    start.truncate(usize::try_from(size).unwrap_or(usize::MAX));
    let mut left = size - start.len() as u64;
    let mut piece = start;
    piece.reserve_exact(PIECE.saturating_sub(piece.len()));
    loop {
        // Full pieces, so the card writes whole blocks.
        while left > 0 && piece.len() < PIECE {
            let have = piece.len();
            let want = usize::try_from(left).unwrap_or(usize::MAX).min(PIECE - have);
            piece.resize(have + want, 0);
            let got = match stream.read(piece.get_mut(have..).unwrap_or_default()).await {
                Ok(n) => n.min(want),
                Err(_) => 0,
            };
            piece.truncate(have + got);
            if got == 0 {
                shelf.abort().await;
                return Err(None);
            }
            left -= got as u64;
        }
        if !piece.is_empty() {
            piece = match shelf.piece(piece).await {
                Ok(buffer) => buffer,
                Err(why) => {
                    shelf.abort().await;
                    return Err(Some(why));
                }
            };
            piece.clear();
        }
        if left == 0 {
            return shelf.end().await.map_err(Some);
        }
    }
}

/// Sends a whole answer. A browser that's gone is no concern of anyone's.
async fn answer(stream: &mut (impl Read + Write), status: u16, kind: &str, body: &str) {
    let reason = if status == 200 { "OK" } else { "No" };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'\r\n\r\n",
        body.len()
    );
    let sent = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        stream.flush().await
    };
    #[expect(clippy::let_underscore_must_use, reason = "the browser hung up: there's nobody to tell")]
    let _ = sent.await;
}

/// The parts of a request that matter here.
struct Request<'a> {
    method: &'a str,
    /// Without a query.
    path: &'a str,
    /// The body's size, if it's told.
    size: Option<u64>,
}

impl<'a> Request<'a> {
    fn parse(head: &'a [u8]) -> Option<Self> {
        let mut lines = core::str::from_utf8(head).ok()?.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, path, version) = (first.next()?, first.next()?, first.next()?);
        if first.next().is_some() || !version.starts_with("HTTP/1.") || !path.starts_with('/') {
            return None;
        }
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        let mut size = None;
        for line in lines.filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                let value = value.trim();
                let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
                // A second one, which may differ, is nobody's honest request.
                if !digits || size.replace(value.parse().ok()?).is_some() {
                    return None;
                }
            }
            // In chunks, whose sizes would end up in the file. No browser
            // sends a file so.
            if name.eq_ignore_ascii_case("transfer-encoding") {
                return None;
            }
        }
        Some(Self { method, path, size })
    }
}

/// `%E1%BB%87` and the like as text. `None` if it isn't text, or too long.
fn percent_decoded(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if out.len() == MAX_NAME {
            return None;
        }
        out.push(if b == b'%' {
            let digit = |b: Option<u8>| char::from(b?).to_digit(16);
            let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
            u8::try_from(high << 4 | low).ok()?
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Script, block_on};

    #[derive(Default)]
    struct Box_ {
        files: Vec<(String, Vec<u8>)>,
        open: Option<(String, u64, Vec<u8>)>,
        aborted: u32,
        /// Refuse from this many bytes on.
        full_at: Option<usize>,
        pieces: Vec<usize>,
        busy: bool,
    }

    impl Shelf for Box_ {
        fn is_busy(&self) -> bool {
            self.busy
        }

        async fn begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
            if name == "busy.epub" {
                return Err(Refusal::Busy);
            }
            if !name.ends_with(".epub") {
                return Err(Refusal::Kind);
            }
            assert!(self.open.replace((name.into(), size, vec![])).is_none());
            Ok(())
        }

        async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
            let (_, _, data) = self.open.as_mut().unwrap();
            data.extend_from_slice(&piece);
            self.pieces.push(piece.len());
            if self.full_at.is_some_and(|full| data.len() > full) { Err(Refusal::Card) } else { Ok(piece) }
        }

        async fn end(&mut self) -> Result<(), Refusal> {
            let (name, size, data) = self.open.take().unwrap();
            assert_eq!(data.len() as u64, size);
            self.files.push((name, data));
            Ok(())
        }

        async fn abort(&mut self) {
            self.open = None;
            self.aborted += 1;
        }
    }

    fn served(request: &[u8], piece: usize, shelf: &mut Box_) -> (Served, String) {
        let mut stream = Script::new(request, piece);
        let served = through(&Door::new("4821".into()), &mut stream, shelf);
        (served, String::from_utf8(stream.sent).unwrap())
    }

    fn through(door: &Door, stream: &mut Script, shelf: &mut Box_) -> Served {
        block_on(async {
            match head(stream).await {
                Some(head) => serve(stream, head, door, shelf).await,
                None => Served::Nothing,
            }
        })
    }

    #[test]
    fn guessing_shuts_the_door() {
        let door = Door::new("4821".into());
        let ask = |path: &str| {
            let mut stream = Script::new(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(), 99);
            let served = through(&door, &mut stream, &mut Box_::default());
            (served, !stream.sent.is_empty())
        };
        // What browsers ask for by themselves is no guess, however often.
        for _ in 0..MAX_WRONG_CODES {
            for path in ["/favicon.ico", "/apple-touch-icon.png", "/", "/robots.txt"] {
                assert_eq!(ask(path), (Served::Nothing, true), "{path}");
            }
        }
        for guess in 1000..1000 + MAX_WRONG_CODES {
            assert!(!door.is_shut());
            assert_eq!(ask(&format!("/{guess}")), (Served::WrongCode, true));
        }
        // From the last one on not even the right one helps.
        assert!(door.is_shut());
        assert_eq!(ask("/4821"), (Served::Nothing, false));
    }

    fn put(name: &str, size: &str, body: &[u8]) -> Vec<u8> {
        [format!("PUT /4821/{name} HTTP/1.1\r\nHost: 192.168.1.23\r\ncontent-length: {size}\r\n\r\n").as_bytes(), body].concat()
    }

    #[test]
    fn a_file_arrives_whole_whatever_way_its_cut() {
        let body: Vec<u8> = (0..50_000u32).map(|i| (i % 253) as u8).collect();
        for piece in [1, 100, 1460, 1 << 20] {
            let mut shelf = Box_::default();
            let (served, answer) = served(&put("L%E1%BB%A5c%20V%C3%A2n.epub", "50000", &body), piece, &mut shelf);
            assert!(served == Served::File && answer.starts_with("HTTP/1.1 200 OK\r\n") && answer.ends_with("\r\n\r\nDone"));
            assert!(shelf.files == [("Lục Vân.epub".into(), body.clone())]);
            // Full pieces but the last.
            assert!(shelf.pieces.split_last().unwrap().1.iter().all(|&n| n == PIECE), "{:?}", shelf.pieces);
        }
        // An empty one, and one with more behind it.
        let mut shelf = Box_::default();
        assert_eq!(served(&put("a.epub", "0", b"xyz"), 99, &mut shelf).0, Served::File);
        assert_eq!(served(&put("b.epub", "2", b"xyz"), 99, &mut shelf).0, Served::File);
        assert_eq!(shelf.files, [("a.epub".into(), vec![]), ("b.epub".into(), b"xy".to_vec())]);
    }

    #[test]
    fn a_file_cut_short_or_refused_leaves_nothing() {
        let mut shelf = Box_::default();
        assert_eq!(served(&put("a.epub", "50000", &vec![7; 40_000]), 999, &mut shelf), (Served::NoFile, String::new()));
        assert_eq!((shelf.files.len(), shelf.aborted, shelf.open.is_none()), (0, 1, true));
        let mut shelf = Box_ { full_at: Some(20_000), ..Box_::default() };
        let (served_, answer) = served(&put("a.epub", "50000", &vec![7; 50_000]), 999, &mut shelf);
        assert!(served_ == Served::NoFile && answer.starts_with("HTTP/1.1 422") && answer.ends_with(Refusal::Card.text()));
        assert_eq!((shelf.files.len(), shelf.aborted), (0, 1));
        let (served_, answer) = served(&put("a.exe", "3", b"abc"), 999, &mut Box_::default());
        assert!(served_ == Served::NoFile && answer.ends_with(Refusal::Kind.text()));
        let (served_, answer) = served(&put("busy.epub", "3", b"abc"), 999, &mut Box_::default());
        assert!(served_ == Served::NoFile && answer.starts_with("HTTP/1.1 503"));
        for (busy, status) in [(false, "HTTP/1.1 200"), (true, "HTTP/1.1 503")] {
            let (served_, answer) = served(b"GET /4821/free HTTP/1.1\r\n\r\n", 99, &mut Box_ { busy, ..Box_::default() });
            assert!(served_ == Served::Nothing && answer.starts_with(status), "{answer}");
        }
    }

    #[test]
    fn the_page_needs_the_code() {
        let get = |path: &str| served(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(), 99, &mut Box_::default());
        for path in ["/4821", "/4821/", "/4821?from=qr"] {
            let (served, answer) = get(path);
            assert!(served == Served::Page && answer.ends_with(PAGE), "{path}");
        }
        for path in ["/", "/4822", "/482", "/48210", "/x/4821", "//4821"] {
            let (served, answer) = get(path);
            assert!(matches!(served, Served::WrongCode | Served::Nothing) && answer.starts_with("HTTP/1.1 404") && !answer.contains("4821"), "{path}: {served:?}");
        }
        assert_eq!(get("/favicon.ico").0, Served::Nothing);
        // Nothing is taken without it either.
        let mut shelf = Box_::default();
        let request = b"PUT /1111/a.epub HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc";
        assert_eq!(served(request, 99, &mut shelf).0, Served::WrongCode);
        assert!(shelf.files.is_empty() && shelf.aborted == 0);
    }

    #[test]
    fn bad_requests_are_turned_away() {
        for bad in [
            &b"\r\n\r\n"[..],
            b"GET\r\n\r\n",
            b"GET /4821\r\n\r\n",
            b"GET 4821 HTTP/1.1\r\n\r\n",
            b"GET /4821 HTTP/1.1 x\r\n\r\n",
            b"GET /4821 HTTP/2\r\n\r\n",
            b"GET /4821 HTTP/1.1\r\nno colon\r\n\r\n",
            b"\xFF\xFE /4821 HTTP/1.1\r\n\r\n",
            b"PUT /4821/a.epub HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
            b"PUT /4821/a.epub HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
            b"PUT /4821/a.epub HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n",
            b"PUT /4821/a.epub HTTP/1.1\r\n\r\nno size",
            b"PUT /4821/a.epub HTTP/1.1\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n",
            b"PUT /4821/%zz.epub HTTP/1.1\r\nContent-Length: 1\r\n\r\na",
            b"PUT /4821/%F.epub HTTP/1.1\r\nContent-Length: 1\r\n\r\na",
            b"PUT /4821/%FF.epub HTTP/1.1\r\nContent-Length: 1\r\n\r\na",
        ] {
            let mut shelf = Box_::default();
            let (served, answer) = served(bad, 7, &mut shelf);
            assert!(matches!(served, Served::Nothing | Served::NoFile) && answer.starts_with("HTTP/1.1 400"), "{}", String::from_utf8_lossy(bad));
            assert!(shelf.files.is_empty() && shelf.open.is_none());
        }
        let name = "a".repeat(MAX_NAME + 1);
        assert_eq!(served(&put(&name, "1", b"a"), 99, &mut Box_::default()).0, Served::NoFile);
        let endless = [b"GET /4821 HTTP/1.1\r\nX: ".to_vec(), vec![b'x'; 100_000]].concat();
        assert!(served(&endless, 999, &mut Box_::default()).1.starts_with("HTTP/1.1 431"));
        // Hung up before the end, at any byte.
        let whole = b"GET /4821 HTTP/1.1\r\nHost: x\r\n\r\n";
        for cut in 0..whole.len() {
            assert_eq!(served(&whole[..cut], 5, &mut Box_::default()), (Served::Nothing, String::new()));
        }
    }
}
