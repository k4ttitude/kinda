//! Which book a sync is about: KOReader's partial MD5 of the file
//! (`util.partialMD5` in its `frontend/util.lua`), so a server has one
//! position for the same file on every device.

use alloc::string::String;

use md5::{Digest as _, Md5};

/// Bytes read at each place.
pub const SAMPLE: usize = 1024;

/// Where the samples start. KOReader computes `lshift(1024, 2 * i)` for `i`
/// from -1 to 10. Its first is 0, not 256: LuaJIT takes a shift count modulo
/// 32, and 1024 << 30 is 0 in 32 bits.
pub const OFFSETS: [u64; 12] = [0, 1 << 10, 1 << 12, 1 << 14, 1 << 16, 1 << 18, 1 << 20, 1 << 22, 1 << 24, 1 << 26, 1 << 28, 1 << 30];

/// The document id of a file. `read_at` fills the buffer from an offset and
/// returns how much it got, less only at the file's end. At most 12 KB are
/// read. An empty file has an id too, the MD5 of nothing.
pub fn of_file<E>(mut read_at: impl FnMut(u64, &mut [u8]) -> Result<usize, E>) -> Result<String, E> {
    let mut md5 = Md5::new();
    let mut sample = [0u8; SAMPLE];
    for offset in OFFSETS {
        let mut n = 0;
        while let Some(rest) = sample.get_mut(n..).filter(|rest| !rest.is_empty()) {
            match read_at(offset + n as u64, rest)? {
                0 => break,
                got => n += got.min(rest.len()),
            }
        }
        if n == 0 {
            break;
        }
        md5.update(sample.get(..n).unwrap_or_default());
    }
    Ok(hex(&md5.finalize()))
}

/// The MD5 of `text` in lowercase hex: how KOSync sends a password.
pub fn md5_hex(text: &str) -> String {
    hex(&Md5::digest(text.as_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
    bytes.iter().flat_map(|&b| [digit(b >> 4), digit(b & 0xF)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(size: u64, byte: impl Fn(u64) -> u8) -> String {
        // In pieces of at most 700 bytes, as a card may give them.
        let read = |offset: u64, buf: &mut [u8]| {
            let n = buf.len().min(700).min(usize::try_from(size.saturating_sub(offset)).unwrap_or(usize::MAX));
            for (i, b) in buf[..n].iter_mut().enumerate() {
                *b = byte(offset + i as u64);
            }
            Ok::<_, ()>(n)
        };
        of_file(read).unwrap()
    }

    /// The vectors of https://github.com/pid1/kosync-conformance (SPEC.md,
    /// 8.6), computed there with KOReader's own code.
    #[test]
    fn matches_koreader() {
        let p = |i: u64| ((i * 31 + (i >> 8)) % 256) as u8;
        for (size, expected) in [
            (500, "21f0df72cce9bc7da8dae2512ee5feed"),
            (1024, "f4cd1641040a17288bb6104d9e66bdb5"),
            (1025, "170a888db01c00d8fc3e5d8d84de5838"),
            (2048, "d0e59a0c7b893c3b8d6a9bddbd64e631"),
            (3000, "d0e59a0c7b893c3b8d6a9bddbd64e631"),
            (200_000, "1784b150454ef4cf6780ceb94af0386f"),
            (1_050_000, "0fca5c751677ecbc2dcfe80ea75ace32"),
        ] {
            assert_eq!(id(size, p), expected, "{size} bytes");
        }
    }

    /// All twelve samples: zeros, but each offset in digits at that offset.
    #[test]
    fn matches_koreader_past_a_gigabyte() {
        let sparse = |i: u64| {
            let at = OFFSETS.into_iter().rev().find(|&o| o <= i).unwrap();
            format!("{at:016}").as_bytes().get((i - at) as usize).copied().unwrap_or(0)
        };
        assert_eq!(id((1 << 30) + 1024, sparse), "266ff27c24919f4cec96f90f9b3231ca");
    }

    #[test]
    fn a_read_error_is_an_error_and_an_empty_file_is_not() {
        assert_eq!(of_file(|_, _| Err::<usize, _>("card")), Err("card"));
        assert_eq!(id(0, |_| 0), md5_hex(""));
        assert_eq!(md5_hex("password"), "5f4dcc3b5aa765d61d8327deb882cf99");
    }
}
