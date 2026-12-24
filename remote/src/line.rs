//! Lines out of the bytes the serial port gives.

/// Bytes in the longest line: a command and a long path.
pub const MAX: usize = 300;

/// A line that can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadLine {
    /// Longer than `MAX`: left out whole.
    TooLong,
    /// Not UTF-8.
    NotText,
}

/// Collects bytes until a line is whole.
#[derive(Debug)]
pub struct Lines {
    bytes: [u8; MAX],
    len: usize,
    /// The line was too long: its rest is skipped.
    skipping: bool,
}

impl Default for Lines {
    fn default() -> Self {
        Self::new()
    }
}

impl Lines {
    pub const fn new() -> Self {
        Self { bytes: [0; MAX], len: 0, skipping: false }
    }

    /// Takes one byte. Gives the line it ends, without the line end and
    /// without spaces around it; `None` for an empty one.
    pub fn push(&mut self, byte: u8) -> Option<Result<&str, BadLine>> {
        if byte == b'\n' || byte == b'\r' {
            let len = core::mem::take(&mut self.len);
            if core::mem::take(&mut self.skipping) {
                return Some(Err(BadLine::TooLong));
            }
            let line = self.bytes.get(..len).unwrap_or_default().trim_ascii();
            return match core::str::from_utf8(line) {
                Ok("") => None,
                Ok(line) => Some(Ok(line)),
                Err(_) => Some(Err(BadLine::NotText)),
            };
        }
        match self.bytes.get_mut(self.len) {
            Some(slot) if !self.skipping => {
                *slot = byte;
                self.len += 1;
            }
            _ => self.skipping = true,
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec, vec::Vec};

    use super::*;

    fn lines(bytes: &[u8]) -> Vec<Result<String, BadLine>> {
        let mut lines = Lines::new();
        bytes.iter().filter_map(|&b| lines.push(b).map(|r| r.map(String::from))).collect()
    }

    #[test]
    fn lines_end_any_way() {
        assert_eq!(lines(b"tap 1 2\nkey next\r\n\r\n  \n status \rhalf"), [Ok("tap 1 2".into()), Ok("key next".into()), Ok("status".into())]);
    }

    #[test]
    fn a_line_too_long_is_left_out_whole() {
        let mut bytes = vec![b'a'; MAX];
        bytes.extend(b"\n");
        bytes.extend(vec![b'b'; 5 * MAX]);
        bytes.extend(b"\nstatus\n");
        assert_eq!(lines(&bytes), [Ok("a".repeat(MAX)), Err(BadLine::TooLong), Ok("status".into())]);
    }

    #[test]
    fn garbage_is_an_error() {
        assert_eq!(lines(&[0xFF, 0xC0, b'\n', b'o', b'k', b'\n']), [Err(BadLine::NotText), Ok("ok".into())]);
    }
}
