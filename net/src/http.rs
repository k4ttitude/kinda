//! One HTTP/1.1 request and its answer over a connection that's already
//! open. Kinda closes the connection after each: it sends one or two
//! requests in a row, and a server that hangs up is then never a surprise.

use alloc::{string::String, vec::Vec};
use core::fmt::Write as _;

use embedded_io_async::{Read, Write};
use zeroize::Zeroizing;

use crate::server::Server;

/// The longest status line and headers read.
const MAX_HEAD: usize = 8 << 10;
/// The most "100 Continue" and the like before the real answer.
const MAX_INTERIM: u32 = 4;
/// What's read from the connection at a time.
const PIECE: usize = 1024;
/// The longest line of a chunked body that isn't data: a size with its
/// extensions, or a trailer.
const MAX_LINE: u32 = 1024;
/// The most trailers read after a chunked body.
const MAX_TRAILERS: u32 = 32;

/// A request without the parts every one has (`Host`, `Connection` and the
/// body's length).
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub method: &'a str,
    /// After the server's own path: `/users/auth`.
    pub path: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    /// Sent as JSON if there is one.
    pub body: Option<&'a [u8]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Why there's no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The connection failed or ended early.
    Lost,
    /// The answer isn't HTTP, or not one this client reads.
    Garbled,
    /// The answer is larger than asked for.
    TooBig,
    /// A header or path holds a character that would change the request.
    BadRequest,
    /// Whoever takes the body gave up (a full card).
    Refused,
}

/// Sends `request` and reads the whole answer, at most `max` bytes of it.
pub async fn exchange<S: Read + Write>(stream: &mut S, server: &Server, request: &Request<'_>, max: usize) -> Result<Response, HttpError> {
    let mut body = Vec::new();
    let status = fetch(stream, server, request, max as u64, async |_, _, piece| {
        body.extend_from_slice(piece);
        true
    })
    .await?;
    Ok(Response { status, body })
}

/// Sends `request` and hands the answer's body to `take` piece by piece, with
/// the status and the body's size if the server told it, so a large file
/// needn't fit in memory. `take` returns false to stop. Returns the status.
///
/// It waits for the server as long as `stream` does: the caller sets a limit.
pub async fn fetch<S: Read + Write>(
    stream: &mut S,
    server: &Server,
    request: &Request<'_>,
    max: u64,
    mut take: impl AsyncFnMut(u16, Option<u64>, &[u8]) -> bool,
) -> Result<u16, HttpError> {
    let head = head_of(server, request)?;
    stream.write_all(head.as_bytes()).await.map_err(|_| HttpError::Lost)?;
    if let Some(body) = request.body {
        stream.write_all(body).await.map_err(|_| HttpError::Lost)?;
    }
    stream.flush().await.map_err(|_| HttpError::Lost)?;

    let mut read: Vec<u8> = Vec::with_capacity(PIECE);
    let mut piece = [0u8; PIECE];
    // The head, past any "100 Continue" before the real one.
    let mut interim = 0;
    let (head, mut rest) = loop {
        if let Some(end) = head_end(&read) {
            let (head, rest) = read.split_at(end);
            let head = Head::parse(head, request.method)?;
            let rest = rest.to_vec();
            if (100..200).contains(&head.status) {
                interim += 1;
                if interim > MAX_INTERIM {
                    return Err(HttpError::Garbled);
                }
                read = rest;
                continue;
            }
            break (head, rest);
        }
        if read.len() > MAX_HEAD {
            return Err(HttpError::TooBig);
        }
        read.extend_from_slice(more(stream, &mut piece).await?.ok_or(HttpError::Lost)?);
    };
    let Head { status, size, mut body } = head;
    if size.is_some_and(|size| size > max) {
        return Err(HttpError::TooBig);
    }
    let mut got = 0u64;
    let mut plain = Vec::with_capacity(PIECE);
    loop {
        plain.clear();
        let done = body.decode(&rest, &mut |data: &[u8]| {
            got = got.saturating_add(data.len() as u64);
            if got > max {
                return Err(HttpError::TooBig);
            }
            plain.extend_from_slice(data);
            Ok(())
        })?;
        if !plain.is_empty() && !take(status, size, &plain).await {
            return Err(HttpError::Refused);
        }
        if done {
            return Ok(status);
        }
        rest.clear();
        match more(stream, &mut piece).await? {
            Some(data) => rest.extend_from_slice(data),
            None if matches!(body, Body::ToClose) => return Ok(status),
            None => return Err(HttpError::Lost),
        }
    }
}

/// What comes next, or `None` at the connection's end.
async fn more<'p, S: Read>(stream: &mut S, piece: &'p mut [u8]) -> Result<Option<&'p [u8]>, HttpError> {
    let n = stream.read(piece).await.map_err(|_| HttpError::Lost)?;
    Ok(piece.get(..n).filter(|data| !data.is_empty()))
}

/// The request's head. Wiped when dropped: it holds the credentials.
fn head_of(server: &Server, request: &Request<'_>) -> Result<Zeroizing<String>, HttpError> {
    let visible = |s: &str| s.bytes().all(|b| b.is_ascii_graphic());
    let value = |s: &str| s.bytes().all(|b| b.is_ascii_graphic() || b == b' ');
    if !visible(request.path) || !request.headers.iter().all(|(name, v)| visible(name) && value(v)) {
        return Err(HttpError::BadRequest);
    }
    let size = request.headers.iter().map(|(name, v)| name.len() + v.len() + 4).sum::<usize>() + server.path.len() + request.path.len();
    // Room for all of it at once: growing would leave a copy behind.
    let mut head = Zeroizing::new(String::with_capacity(size + server.host.len() + 256));
    // Writing to a `String` can't fail.
    let fail = |_| HttpError::BadRequest;
    write!(head, "{} {}{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: Kinda\r\n", request.method, server.path, request.path, server.host_header()).map_err(fail)?;
    for (name, v) in request.headers {
        write!(head, "{name}: {v}\r\n").map_err(fail)?;
    }
    if let Some(body) = request.body {
        write!(head, "Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()).map_err(fail)?;
    }
    head.push_str("\r\n");
    Ok(head)
}

/// Where the head ends, after its empty line.
fn head_end(read: &[u8]) -> Option<usize> {
    read.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
}

/// An answer's status line and the headers that matter.
struct Head {
    status: u16,
    /// The body's size, if the server told it.
    size: Option<u64>,
    body: Body,
}

impl Head {
    fn parse(head: &[u8], method: &str) -> Result<Self, HttpError> {
        let garbled = HttpError::Garbled;
        let mut lines = head.split(|&b| b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l));
        let status = lines.next().and_then(|l| l.strip_prefix(b"HTTP/1.")).ok_or(garbled)?;
        let (_, status) = status.split_first_chunk::<2>().filter(|(v, _)| v[0].is_ascii_digit() && v[1] == b' ').ok_or(garbled)?;
        let (digits, after) = status.split_first_chunk::<3>().ok_or(garbled)?;
        if !digits.iter().all(u8::is_ascii_digit) || after.first().is_some_and(|&b| b != b' ') {
            return Err(garbled);
        }
        let status = digits.iter().fold(0u16, |n, d| n * 10 + u16::from(d - b'0'));
        let (mut size, mut chunked) = (None, false);
        for line in lines.filter(|l| !l.is_empty()) {
            let colon = line.iter().position(|&b| b == b':').ok_or(garbled)?;
            let (name, value) = line.split_at(colon);
            let value = value.get(1..).unwrap_or_default().trim_ascii();
            if name.eq_ignore_ascii_case(b"content-length") {
                let n = number(value, 10).ok_or(garbled)?;
                // Two that differ: nobody knows where the body ends.
                if size.is_some_and(|size| size != n) {
                    return Err(garbled);
                }
                size = Some(n);
            } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
                if !value.eq_ignore_ascii_case(b"chunked") {
                    return Err(garbled);
                }
                chunked = true;
            }
        }
        let empty = method == "HEAD" || status == 204 || status == 304 || status < 200;
        let (size, body) = match (empty, chunked, size) {
            (true, _, _) => (Some(0), Body::Left(0)),
            // Chunks win over a length (RFC 9112, 6.3).
            (false, true, _) => (None, Body::Chunked(Chunk::Size { value: 0, digits: 0, length: 0, extension: false })),
            (false, false, Some(n)) => (Some(n), Body::Left(n)),
            (false, false, None) => (None, Body::ToClose),
        };
        Ok(Self { status, size, body })
    }
}

/// `digits` as a number, `None` if they aren't all digits or don't fit.
fn number(digits: &[u8], radix: u32) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u64, |n, &d| n.checked_mul(u64::from(radix))?.checked_add(u64::from(char::from(d).to_digit(radix)?)))
}

/// How much of the body is to come.
enum Body {
    /// This many bytes.
    Left(u64),
    Chunked(Chunk),
    /// All until the connection ends.
    ToClose,
}

/// Where a chunked body stands.
enum Chunk {
    /// In a line with a size in hex, and perhaps extensions after a `;`.
    Size { value: u64, digits: u32, length: u32, extension: bool },
    /// In the data, with this much left.
    Data(u64),
    /// In the line end after the data.
    DataEnd,
    /// In the trailers after the last chunk.
    Trailer { length: u32, lines: u32 },
    Done,
}

impl Body {
    /// Takes the next bytes read, and hands the data in them to `out`.
    /// Returns whether the body is over. What comes after it is dropped.
    fn decode(&mut self, mut input: &[u8], out: &mut impl FnMut(&[u8]) -> Result<(), HttpError>) -> Result<bool, HttpError> {
        /// Hands over up to `left` bytes of `input`, and takes them off both.
        fn data(input: &mut &[u8], left: &mut u64, out: &mut impl FnMut(&[u8]) -> Result<(), HttpError>) -> Result<(), HttpError> {
            let n = usize::try_from(*left).unwrap_or(usize::MAX).min(input.len());
            let (now, rest) = input.split_at(n);
            if !now.is_empty() {
                out(now)?;
            }
            *left -= n as u64;
            *input = rest;
            Ok(())
        }
        match self {
            Body::ToClose => {
                if !input.is_empty() {
                    out(input)?;
                }
                Ok(false)
            }
            Body::Left(left) => {
                data(&mut input, left, out)?;
                Ok(*left == 0)
            }
            Body::Chunked(chunk) => loop {
                if let Chunk::Data(left) = chunk {
                    data(&mut input, left, out)?;
                    if *left == 0 {
                        *chunk = Chunk::DataEnd;
                    }
                }
                if let Chunk::Done = chunk {
                    return Ok(true);
                }
                let Some((&byte, rest)) = input.split_first() else { return Ok(false) };
                if matches!(chunk, Chunk::Data(_)) {
                    continue;
                }
                input = rest;
                chunk.step(byte)?;
            },
        }
    }
}

impl Chunk {
    /// Takes one byte that isn't data.
    fn step(&mut self, byte: u8) -> Result<(), HttpError> {
        let garbled = HttpError::Garbled;
        match self {
            Chunk::Size { value, digits, .. } if byte == b'\n' => {
                if *digits == 0 {
                    return Err(garbled);
                }
                *self = if *value == 0 { Chunk::Trailer { length: 0, lines: 0 } } else { Chunk::Data(*value) };
            }
            Chunk::Size { value, digits, length, extension } => {
                *length += 1;
                if *length > MAX_LINE {
                    return Err(garbled);
                }
                match (char::from(byte).to_digit(16), *extension) {
                    (Some(digit), false) => {
                        *value = value.checked_mul(16).and_then(|v| v.checked_add(u64::from(digit))).ok_or(garbled)?;
                        *digits += 1;
                    }
                    // The size is over: an extension, a space or the line's end.
                    (None, false) if matches!(byte, b';' | b' ' | b'\t' | b'\r') => *extension = true,
                    (_, true) => {}
                    (None, false) => return Err(garbled),
                }
            }
            Chunk::DataEnd => match byte {
                b'\r' => {}
                b'\n' => *self = Chunk::Size { value: 0, digits: 0, length: 0, extension: false },
                _ => return Err(garbled),
            },
            Chunk::Trailer { length, lines } => match byte {
                b'\n' if *length == 0 => *self = Chunk::Done,
                b'\n' => {
                    (*length, *lines) = (0, *lines + 1);
                    if *lines > MAX_TRAILERS {
                        return Err(garbled);
                    }
                }
                b'\r' => {}
                _ => {
                    *length += 1;
                    if *length > MAX_LINE {
                        return Err(garbled);
                    }
                }
            },
            Chunk::Data(_) | Chunk::Done => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Script, block_on};

    const GET: Request<'static> = Request { method: "GET", path: "/users/auth", headers: &[("x-auth-user", "minh")], body: None };

    fn server() -> Server {
        Server::parse("books.home:7200/sync").unwrap()
    }

    /// What `answer` gives, read `piece` bytes at a time.
    fn answer(answer: &[u8], piece: usize) -> Result<Response, HttpError> {
        let mut stream = Script::new(answer, piece);
        block_on(exchange(&mut stream, &server(), &GET, 64))
    }

    fn ok(body: &[u8]) -> Result<Response, HttpError> {
        Ok(Response { status: 200, body: body.to_vec() })
    }

    #[test]
    fn sends_what_a_server_expects() {
        let mut stream = Script::new(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 99);
        let put = Request { method: "PUT", path: "/syncs/progress", headers: &[("accept", "a/b+json")], body: Some(b"{}") };
        block_on(exchange(&mut stream, &server(), &put, 64)).unwrap();
        assert_eq!(
            String::from_utf8(stream.sent).unwrap(),
            "PUT /sync/syncs/progress HTTP/1.1\r\nHost: books.home:7200\r\nConnection: close\r\nUser-Agent: Kinda\r\naccept: a/b+json\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"
        );
    }

    #[test]
    fn nothing_typed_can_add_a_header() {
        for bad in ["a\r\nX: y", "a\nb", "a\0", "Hà"] {
            let request = Request { headers: &[("x-auth-user", bad)], ..GET };
            let mut stream = Script::new(b"", 9);
            assert_eq!(block_on(exchange(&mut stream, &server(), &request, 64)), Err(HttpError::BadRequest));
            assert!(stream.sent.is_empty());
        }
        let request = Request { path: "/a b", ..GET };
        assert_eq!(block_on(exchange(&mut Script::new(b"", 9), &server(), &request, 64)), Err(HttpError::BadRequest));
    }

    #[test]
    fn reads_every_kind_of_body_in_pieces_of_any_size() {
        for piece in [1, 2, 3, 7, 4096] {
            assert_eq!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello, more", piece), ok(b"hello"));
            assert_eq!(answer(b"HTTP/1.0 200 OK\r\nServer: x\r\n\r\nhello", piece), ok(b"hello"));
            assert_eq!(answer(b"HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n3\r\nhel\r\nA;x=\"1\"\r\nlo, world.\r\n0\r\nT: 1\r\n\r\n", piece), ok(b"hello, world."));
            assert_eq!(answer(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 204\r\n\r\n", piece), Ok(Response { status: 204, body: vec![] }));
            assert_eq!(answer(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\n{}", piece), Ok(Response { status: 401, body: b"{}".to_vec() }));
        }
    }

    #[test]
    fn answers_cut_short_are_errors() {
        for whole in [&b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"[..], b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"] {
            assert_eq!(answer(whole, 4), ok(b"hello"));
            for cut in 0..whole.len() {
                assert_eq!(answer(&whole[..cut], 4), Err(HttpError::Lost), "{cut}");
            }
        }
    }

    #[test]
    fn answers_too_big_are_errors() {
        assert_eq!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 65\r\n\r\n", 99), Err(HttpError::TooBig));
        assert_eq!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 18446744073709551615\r\n\r\n", 99), Err(HttpError::TooBig));
        let long = [b"HTTP/1.1 200 OK\r\n\r\n".to_vec(), vec![b'x'; 65]].concat();
        assert_eq!(answer(&long, 99), Err(HttpError::TooBig));
        let chunked = [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFF\r\n".to_vec(), vec![b'x'; 200]].concat();
        assert_eq!(answer(&chunked, 99), Err(HttpError::TooBig));
        let head = [b"HTTP/1.1 200 OK\r\nX: ".to_vec(), vec![b'x'; 100_000]].concat();
        assert_eq!(answer(&head, 999), Err(HttpError::TooBig));
    }

    #[test]
    fn garbage_is_an_error() {
        for bad in [
            &b"SSH-2.0-OpenSSH\r\n\r\n"[..],
            b"HTTP/2 200\r\n\r\n",
            b"HTTP/1.1 20\r\n\r\n",
            b"HTTP/1.1 2000 OK\r\n\r\n",
            b"HTTP/1.1 abc OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nno colon\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10000000000000000\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n",
        ] {
            assert_eq!(answer(bad, 99), Err(HttpError::Garbled), "{}", String::from_utf8_lossy(bad));
        }
        let endless = [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1;".to_vec(), vec![b'x'; 5000]].concat();
        assert_eq!(answer(&endless, 999), Err(HttpError::Garbled));
        let waiting = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(50);
        assert_eq!(answer(&waiting, 999), Err(HttpError::Garbled));
        let trailers = [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n".to_vec(), b"a: b\r\n".repeat(99)].concat();
        assert_eq!(answer(&trailers, 999), Err(HttpError::Garbled));
    }

    #[test]
    fn a_taker_that_stops_ends_the_download() {
        let mut stream = Script::new(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n123456789", 45);
        let mut seen = vec![];
        let stopped = block_on(fetch(&mut stream, &server(), &GET, 99, async |status, size, piece: &[u8]| {
            seen.push((status, size, piece.len()));
            false
        }));
        assert_eq!(stopped, Err(HttpError::Refused));
        assert_eq!(seen, [(200, Some(9), 7)]);
    }
}
