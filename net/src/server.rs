//! A server's address, as the user types it.

use alloc::string::String;
use core::fmt;

/// The longest address taken.
pub const MAX_ADDRESS: usize = 200;
/// The longest name a host can have (RFC 1035).
const MAX_HOST: usize = 253;

/// Where a server is: `https://host:port/path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// HTTPS. False only if the user typed `http://`: whoever is on the way
    /// can then read and change everything sent.
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// Goes before every request's path. Empty, or `/` and more without a
    /// `/` at the end.
    pub path: String,
}

/// Why an address isn't one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadAddress {
    Empty,
    TooLong,
    /// Something other than `http://` or `https://` before the host.
    Scheme,
    /// Not a host name, or a character that has no place in an address.
    Host,
    Port,
    /// A space, `?`, `#`, or a character outside ASCII after the host.
    Path,
}

impl Server {
    /// Reads `text`. Without a scheme it's `https://`: HTTP has to be asked
    /// for. IPv6 addresses aren't taken, since Kinda speaks IPv4 only.
    pub fn parse(text: &str) -> Result<Self, BadAddress> {
        let text = text.trim();
        if text.is_empty() {
            return Err(BadAddress::Empty);
        }
        if text.len() > MAX_ADDRESS {
            return Err(BadAddress::TooLong);
        }
        let (secure, rest) = match text.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
            Some(_) => return Err(BadAddress::Scheme),
            None => (true, text),
        };
        let (authority, path) = match rest.find(['/', '?', '#']) {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        let (host, port) = match authority.rsplit_once(':') {
            // `u16::from_str` also takes a plus sign.
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (host, port.parse().ok().filter(|&p| p != 0).ok_or(BadAddress::Port)?),
            Some(_) => return Err(BadAddress::Port),
            None => (authority, if secure { 443 } else { 80 }),
        };
        let label = |l: &str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        // A dot at the end is allowed in DNS, but certificates don't have it.
        if host.len() > MAX_HOST || !host.split('.').all(label) {
            return Err(BadAddress::Host);
        }
        let plain = |b: u8| b.is_ascii_graphic() && !matches!(b, b'?' | b'#' | b'"' | b'<' | b'>' | b'\\');
        if !path.bytes().all(plain) {
            return Err(BadAddress::Path);
        }
        Ok(Self { secure, host: host.to_ascii_lowercase(), port, path: String::from(path.trim_end_matches('/')) })
    }

    /// The `Host` header: the port only where it isn't the usual one.
    pub fn host_header(&self) -> String {
        let usual = if self.secure { 443 } else { 80 };
        if self.port == usual { self.host.clone() } else { alloc::format!("{}:{}", self.host, self.port) }
    }
}

/// The address as it's shown and saved. Parsing it gives the same server.
impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.secure { "https" } else { "http" };
        write!(f, "{scheme}://{}{}", self.host_header(), self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_unless_the_user_typed_http() {
        for (text, shown) in [
            ("sync.koreader.rocks", "https://sync.koreader.rocks"),
            (" https://sync.koreader.rocks:443/ ", "https://sync.koreader.rocks"),
            ("HTTPS://Sync.Example.com:7200", "https://sync.example.com:7200"),
            ("http://192.168.1.5:17200", "http://192.168.1.5:17200"),
            ("http://nas:80/kosync/", "http://nas/kosync"),
            ("books.home/a/b//", "https://books.home/a/b"),
            ("https://host:80", "https://host:80"),
        ] {
            let server = Server::parse(text).unwrap();
            assert_eq!(server.to_string(), shown, "{text}");
            assert_eq!(server.secure, shown.starts_with("https"), "{text}");
            assert_eq!(Server::parse(shown).unwrap(), server);
        }
    }

    #[test]
    fn refuses_what_isnt_an_address() {
        use BadAddress::*;
        for (text, error) in [
            ("", Empty),
            ("   ", Empty),
            ("ftp://host", Scheme),
            ("https://", Host),
            ("https:///path", Host),
            ("user:pass@host", Port),
            ("user@host", Host),
            ("host name", Host),
            ("host..name", Host),
            ("host.", Host),
            ("-host", Host),
            ("sách.vn", Host),
            ("[::1]:80", Host),
            ("host:", Port),
            ("host:0", Port),
            ("host:65536", Port),
            ("host:+80", Port),
            ("host/a b", Path),
            ("host/a\r\nX: y", Path),
            ("host?x=1", Path),
            ("host/sách", Path),
        ] {
            assert_eq!(Server::parse(text), Err(error), "{text:?}");
        }
        assert_eq!(Server::parse(&"a".repeat(MAX_ADDRESS + 1)), Err(TooLong));
    }
}
