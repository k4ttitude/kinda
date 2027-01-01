//! The credentials file, sealed for one device. Anyone can read Kinda's SD
//! card on a PC, also through the USB drive, so passwords on it are encrypted
//! with a key made from the chip's own id, which isn't on the card and isn't
//! sent anywhere. A card alone gives nothing away. Someone who holds both the
//! card and the device can read the id over USB, and so the passwords: the
//! chip has no key store that Kinda could use without burning fuses for good.

use alloc::{string::String, vec::Vec};

use chacha20poly1305::{
    ChaCha20Poly1305, Key, KeyInit as _, Nonce,
    aead::{Aead as _, Payload},
};
use hmac::{Hmac, Mac as _};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroize;

use crate::docid;

/// The file's first bytes: what it is, and the version of this format.
const MAGIC: &[u8; 4] = b"KLB1";
const NONCE: usize = 12;

/// What one device seals and opens with.
#[derive(Clone)]
pub struct DeviceKey {
    encrypt: [u8; 32],
    /// Makes the nonces.
    nonce: [u8; 32],
    /// Names the device to others.
    name: [u8; 16],
}

impl DeviceKey {
    /// From the chip's 128-bit factory id and its MAC address. `None` if the
    /// chip has no id (all its bits equal): the MAC address alone is no
    /// secret, since every Wi-Fi frame carries it.
    pub fn from_chip(id: [u8; 16], mac: [u8; 6]) -> Option<Self> {
        let blank = id.iter().all(|&b| b == 0) || id.iter().all(|&b| b == 0xFF);
        if blank {
            return None;
        }
        let part = |purpose: &[u8]| -> [u8; 32] { Sha256::new().chain_update(b"kinda lockbox 1 ").chain_update(purpose).chain_update(id).chain_update(mac).finalize().into() };
        Some(Self { encrypt: part(b"encrypt "), nonce: part(b"nonce "), name: *part(b"name ").first_chunk()? })
    }

    /// What tells this device from the user's others on a sync server. It
    /// gives away neither the chip's id nor the MAC address.
    pub fn device_id(&self) -> String {
        docid::hex(&self.name).to_ascii_uppercase()
    }

    /// Encrypts `plain`. The nonce comes from the text itself (as in SIV
    /// modes), so it needs no random numbers, which the chip doesn't have
    /// while the radio is off, and the same nonce never covers two texts.
    /// What that shows: whether two files hold the same text.
    pub fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let mut mac = <Hmac<Sha256> as hmac::Mac>::new_from_slice(&self.nonce).ok()?;
        mac.update(plain);
        let tag = mac.finalize().into_bytes();
        let nonce = tag.get(..NONCE)?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.encrypt));
        let sealed = cipher.encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad: MAGIC }).ok()?;
        Some([MAGIC.as_slice(), nonce, &sealed].concat())
    }

    /// Decrypts what `seal` made. `None` if it's damaged, changed, or from
    /// another device.
    pub fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, sealed) = sealed.strip_prefix(MAGIC)?.split_at_checked(NONCE)?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.encrypt));
        cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: MAGIC }).ok()
    }
}

impl Drop for DeviceKey {
    fn drop(&mut self) {
        self.encrypt.zeroize();
        self.nonce.zeroize();
    }
}

impl core::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("DeviceKey")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_name_tells_nothing_else() {
        let (id, mac) = ([7, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], [1, 2, 3, 4, 5, 6]);
        let key = DeviceKey::from_chip(id, mac).unwrap();
        let name = key.device_id();
        assert!(name.len() == 32 && name == DeviceKey::from_chip(id, mac).unwrap().device_id());
        // The MAC address alone doesn't lead to it.
        let mut other = id;
        other[0] ^= 1;
        assert_ne!(name, DeviceKey::from_chip(other, mac).unwrap().device_id());
        for secret in [&key.encrypt, &key.nonce] {
            assert!(!docid::hex(secret).to_ascii_uppercase().contains(&name));
        }
    }

    const ID: [u8; 16] = *b"factory unique 1";
    const MAC: [u8; 6] = [1, 2, 3, 4, 5, 6];

    fn key() -> DeviceKey {
        DeviceKey::from_chip(ID, MAC).expect("an id")
    }

    #[test]
    fn what_one_device_seals_only_it_opens() {
        let sealed = key().seal(b"hoa-sen-2024").unwrap();
        assert_eq!(key().open(&sealed).unwrap(), b"hoa-sen-2024");
        assert!(!sealed.windows(7).any(|w| w == b"hoa-sen"), "not readable on the card");
        let other = DeviceKey::from_chip(*b"factory unique 2", MAC).unwrap();
        assert_eq!(other.open(&sealed), None);
        let other = DeviceKey::from_chip(ID, [1, 2, 3, 4, 5, 7]).unwrap();
        assert_eq!(other.open(&sealed), None);
    }

    #[test]
    fn a_chip_without_an_id_has_no_key() {
        assert!(DeviceKey::from_chip([0; 16], MAC).is_none());
        assert!(DeviceKey::from_chip([0xFF; 16], MAC).is_none());
    }

    #[test]
    fn damaged_files_open_as_nothing() {
        let sealed = key().seal(b"some text").unwrap();
        for cut in 0..sealed.len() {
            assert_eq!(key().open(&sealed[..cut]), None, "cut at {cut}");
        }
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert_eq!(key().open(&bad), None, "byte {i}");
        }
        assert_eq!(key().open(&[sealed, b"x".to_vec()].concat()), None);
        assert_eq!(key().open(&[0; 4096]), None);
    }

    #[test]
    fn two_texts_never_share_a_nonce() {
        let nonce = |text: &[u8]| key().seal(text).unwrap()[4..16].to_vec();
        assert_ne!(nonce(b"a"), nonce(b"b"));
        assert_eq!(nonce(b"a"), nonce(b"a"));
    }
}
