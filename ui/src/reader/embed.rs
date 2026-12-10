//! Font obfuscation in EPUBs. A book may scramble the start of its embedded
//! font files so they can't be copied out of the zip and installed as they
//! are. `META-INF/encryption.xml` lists which files and how:
//!
//! - IDPF (`http://www.idpf.org/2008/embedding`): the first 1040 bytes are
//!   XORed with the SHA-1 of the book's unique identifier.
//! - Adobe (`http://ns.adobe.com/pdf/enc#RC`): the first 1024 bytes are
//!   XORed with the 16 bytes of the identifier's UUID.
//!
//! Both undo in a few lines. Any other algorithm is real encryption (DRM),
//! and those fonts fall back to the reader's font.

use alloc::{string::String, vec::Vec};

use super::xml::{Token, Tokenizer, local};

/// How a file in the book is scrambled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Idpf,
    Adobe,
    /// Encrypted with something Kinda can't undo.
    Other,
}

/// The most files `encryption.xml` may list; more are ignored. Books list a
/// few fonts, and each entry costs a path.
const MAX_ENTRIES: usize = 64;

/// The files `encryption.xml` lists, as raw URIs (relative to the zip's
/// root, maybe percent-encoded or with entities), with how each is
/// scrambled.
pub fn listed(encryption: &str) -> Vec<(String, Scheme)> {
    let mut out = Vec::new();
    let mut scheme = Scheme::Other;
    for t in Tokenizer::new(encryption) {
        let Token::Start { name, attrs, .. } = t else { continue };
        match local(name) {
            "EncryptedData" => scheme = Scheme::Other,
            "EncryptionMethod" => {
                scheme = match attrs.get("Algorithm") {
                    Some("http://www.idpf.org/2008/embedding") => Scheme::Idpf,
                    Some("http://ns.adobe.com/pdf/enc#RC") => Scheme::Adobe,
                    _ => Scheme::Other,
                };
            }
            "CipherReference" if out.len() < MAX_ENTRIES => {
                if let Some(uri) = attrs.get("URI") {
                    out.push((String::from(uri), scheme));
                }
            }
            _ => {}
        }
    }
    out
}

/// Bytes the IDPF scheme scrambles.
const IDPF_BYTES: usize = 1040;
/// Bytes the Adobe scheme scrambles.
const ADOBE_BYTES: usize = 1024;

/// Undoes `scheme` on `data` with the book's unique identifier `uid`.
/// Returns false if it can't (another scheme, or an Adobe identifier that
/// isn't a UUID).
pub fn unscramble(data: &mut [u8], scheme: Scheme, uid: &str) -> bool {
    match scheme {
        Scheme::Idpf => {
            // The identifier without its whitespace (the spec's U+0020,
            // U+0009, U+000D and U+000A).
            let uid: String = uid.chars().filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n')).collect();
            xor(data, &sha1(uid.as_bytes()), IDPF_BYTES);
            true
        }
        Scheme::Adobe => match uuid(uid) {
            Some(key) => {
                xor(data, &key, ADOBE_BYTES);
                true
            }
            None => false,
        },
        Scheme::Other => false,
    }
}

fn xor(data: &mut [u8], key: &[u8], len: usize) {
    for (b, k) in data.iter_mut().take(len).zip(key.iter().cycle()) {
        *b ^= k;
    }
}

/// Whether `uid` is a UUID, as the Adobe scheme needs.
pub fn is_uuid(uid: &str) -> bool {
    uuid(uid).is_some()
}

/// The 16 bytes of a UUID identifier (`urn:uuid:` prefix optional, dashes
/// anywhere), or `None` if it doesn't hold exactly 32 hex digits.
fn uuid(uid: &str) -> Option<[u8; 16]> {
    let uid = uid.trim();
    let hex = uid.strip_prefix("urn:uuid:").unwrap_or(uid);
    let mut key = [0u8; 16];
    let mut n = 0;
    for c in hex.chars().filter(|&c| c != '-') {
        let d = u8::try_from(c.to_digit(16)?).ok()?;
        let byte = key.get_mut(n / 2)?;
        *byte = (*byte << 4) | d;
        n += 1;
    }
    (n == 32).then_some(key)
}

/// SHA-1 of `data`: only the IDPF key needs it, so it lives here rather
/// than as a dependency.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let (blocks, rest) = data.as_chunks::<64>();
    for block in blocks {
        sha1_block(&mut h, block);
    }
    // The rest, a 1 bit, zeros, and the length in bits: one or two blocks.
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let end = if rest.len() < 56 { 64 } else { 128 };
    let bits = (data.len() as u64).wrapping_mul(8);
    tail[end - 8..end].copy_from_slice(&bits.to_be_bytes());
    for block in tail[..end].as_chunks::<64>().0 {
        sha1_block(&mut h, block);
    }
    let mut out = [0u8; 20];
    for (o, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *o = w.to_be_bytes();
    }
    out
}

fn sha1_block(h: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (w, b) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *w = u32::from_be_bytes(*b);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *h;
    for (i, &wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..20 => ((b & c) | (!b & d), 0x5A82_7999),
            20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..60 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
        (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
    }
    for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
        *h = h.wrapping_add(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
    }

    #[test]
    fn sha1_matches_the_standard_vectors() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        // 56 bytes: the padding needs a second block.
        assert_eq!(hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(hex(&sha1(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    }

    #[test]
    fn idpf_and_adobe_unscramble_what_they_scrambled() {
        let font: alloc::vec::Vec<u8> = (0..2000u32).map(|i| (i * 7) as u8).collect();
        for (scheme, uid, len) in [(Scheme::Idpf, " urn:uuid:1234\n", IDPF_BYTES), (Scheme::Adobe, "urn:uuid:0123abcd-89ef-4567-89ab-cdef01234567", ADOBE_BYTES)] {
            let mut data = font.clone();
            assert!(unscramble(&mut data, scheme, uid));
            assert_ne!(data[..len], font[..len]);
            assert_eq!(data[len..], font[len..], "only the start is scrambled");
            assert!(unscramble(&mut data, scheme, uid));
            assert_eq!(data, font);
        }
        // IDPF drops the identifier's whitespace.
        let (mut a, mut b) = (font.clone(), font);
        unscramble(&mut a, Scheme::Idpf, "urn:uuid:1234");
        unscramble(&mut b, Scheme::Idpf, " urn:uuid:12\t34 ");
        assert_eq!(a, b);
        // Short files and identifiers that aren't UUIDs don't panic.
        let mut short = [1u8, 2, 3];
        assert!(unscramble(&mut short, Scheme::Idpf, ""));
        assert!(!unscramble(&mut short, Scheme::Adobe, "isbn:978"));
        assert!(!unscramble(&mut short, Scheme::Adobe, "urn:uuid:0123abcd-89ef-4567-89ab-cdef0123456789"));
        assert!(!unscramble(&mut short, Scheme::Other, "x"));
    }

    #[test]
    fn lists_scrambled_files() {
        let xml = r#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
            <enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/a%20b.otf"/></enc:CipherData></enc:EncryptedData>
            <enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/c1.xhtml"/></enc:CipherData></enc:EncryptedData>
            <enc:EncryptedData><enc:CipherData><enc:CipherReference URI="x.ttf"/></enc:CipherData></enc:EncryptedData></encryption>"#;
        assert_eq!(
            listed(xml),
            [(String::from("OEBPS/fonts/a%20b.otf"), Scheme::Idpf), (String::from("OEBPS/c1.xhtml"), Scheme::Other), (String::from("x.ttf"), Scheme::Other)]
        );
        assert!(listed("<<garbage &&").is_empty());
        let many: String = (0..100).map(|i| alloc::format!(r#"<CipherReference URI="f{i}"/>"#)).collect();
        assert_eq!(listed(&many).len(), MAX_ENTRIES);
    }
}
