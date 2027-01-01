//! The network as the UI sees it. The UI asks for one `Job` at a time; the
//! firmware turns the radio on for it, does it, turns the radio off and says
//! what came of it (`Done`). Passwords are in the jobs, so neither may be
//! logged beyond its name: `Debug` hides them.

use alloc::{string::String, vec::Vec};

pub use kinda_net::{
    fonts::{self as net_fonts, FontError},
    http::HttpError,
    docid,
    kosync::{self, Account, ConnectError, Place, Remote, SyncError, Synced, Task as SyncTask},
    lockbox::DeviceKey,
    secret::Secret,
    server::{BadAddress, Server},
    sntp,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::storage::{Storage, StorageError};

/// The longest network name, in bytes (802.11).
const MAX_SSID: usize = 32;
/// WPA passwords: 8 to 63 characters.
pub const PASSWORD_CHARS: core::ops::RangeInclusive<usize> = 8..=63;
/// The most networks a look around lists, the strongest first.
pub const MAX_FOUND: usize = 30;
/// The most networks kept: joining another forgets the one used longest ago.
pub const MAX_SAVED: usize = 8;

/// A network's name: bytes, usually UTF-8.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ssid(Vec<u8>);

impl Ssid {
    /// `None` for a hidden network's empty name, or one too long to be real.
    pub fn new(bytes: &[u8]) -> Option<Self> {
        (1..=MAX_SSID).contains(&bytes.len()).then(|| Self(bytes.to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The name to show: what isn't text shows as `?`.
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.0).chars().map(|c| if c.is_control() || c == char::REPLACEMENT_CHARACTER { '?' } else { c }).collect()
    }
}

/// How a network lets devices in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    Open,
    /// WPA2 or WPA3 with a password.
    Password,
    /// WEP or the first WPA, which anyone nearby can break, or a company
    /// network with user names. Kinda doesn't join these.
    Unsupported,
}

/// A network found nearby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub ssid: Ssid,
    pub lock: Lock,
    /// The signal in dBm, as received.
    pub dbm: i8,
}

impl Network {
    /// 1 to 3 bars.
    pub fn bars(&self) -> u8 {
        match self.dbm {
            -60.. => 3,
            -72.. => 2,
            _ => 1,
        }
    }
}

/// What it takes to join a network.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub ssid: Ssid,
    /// `None` for an open network.
    pub password: Option<Secret>,
}

/// What the firmware is asked to do with the radio.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// List the networks nearby.
    Look,
    /// Join a network, to see that it works.
    Join(Access),
    /// Join one of `networks` and ask a time server for the time.
    Time { networks: Vec<Access> },
    /// Join one of `networks`, the first that's in reach, and talk to a sync
    /// server.
    Sync { networks: Vec<Access>, account: Account, task: SyncTask, utc: Option<u64> },
    /// Join one of `networks` and take files from browsers there, until the
    /// user stops it. `Ui::serving` and the `upload_` calls go with it.
    Serve { networks: Vec<Access> },
    /// Join one of `networks` and get the `missing` files of family `offer`
    /// (`net_fonts::OFFERS`). The `upload_` calls take them.
    Fonts { networks: Vec<Access>, offer: u8, missing: [bool; 4], utc: Option<u64> },
}

/// What came of a job.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Found(Vec<Network>),
    Joined(Online),
    /// The time in seconds since 1970, UTC, if a time server answered.
    Time(Option<u64>),
    /// The server did what was asked. `utc` is the time as in `Time`. It
    /// tells the local time of another device's place, and leaves the clock
    /// alone.
    Synced { synced: Synced, utc: Option<u64> },
    /// All files of the font came.
    Fonts,
    Failed(Failure),
    /// The user stopped it, or Kinda goes to sleep.
    Stopped,
}

/// What a network gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Online {
    /// Kinda's address there (IPv4).
    pub address: [u8; 4],
}

/// Why a job didn't work out, as far as the user can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The radio didn't start.
    Radio,
    /// The network isn't in reach.
    OutOfReach,
    /// The network says no: most likely a wrong password.
    Password,
    /// The network didn't let Kinda in for another reason, or dropped it.
    Refused,
    /// The network gave no address.
    NoAddress,
    /// No end in sight.
    TimedOut,
    /// The sync server, or the way there.
    Sync(SyncError),
    /// A font, or the way to it.
    Font(FontError),
    /// File transfer: nobody sent anything for a while.
    Idle,
    /// File transfer: someone tried many addresses with a wrong number.
    Guessed,
}

/// The network settings on the card: a small JSON file whose private part is
/// sealed for this device (see `kinda_net::lockbox`).
const PATH: &str = "/.kinda/network.json";
/// A file over this isn't Kinda's. Full, it has about 6 KB.
const MAX_FILE: u64 = 32 << 10;

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// See `Settings::zone_min`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    zone_min: Option<i16>,
    /// `Private` as JSON, sealed, in hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
}

/// What nobody else may read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Private {
    /// The networks joined, the last one first.
    #[serde(default)]
    pub networks: Vec<Access>,
    /// The sync account signed in to.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "saved_account")]
    pub account: Option<Account>,
}

/// `Account` in the file, its server as the address the user typed.
mod saved_account {
    use serde::{Deserializer, Serializer};

    use super::{Account, Deserialize, Secret, Serialize, Server, String};

    #[derive(Serialize, Deserialize)]
    struct Saved {
        server: String,
        user: String,
        key: Secret,
    }

    pub fn serialize<S: Serializer>(account: &Option<Account>, s: S) -> Result<S::Ok, S::Error> {
        account.as_ref().map(|a| Saved { server: alloc::format!("{}", a.server), user: a.user.clone(), key: a.key.clone() }).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Account>, D::Error> {
        // An address that doesn't read is no account, not a broken file.
        Ok(Option::<Saved>::deserialize(d)?.and_then(|saved| Some(Account { server: Server::parse(&saved.server).ok()?, user: saved.user, key: saved.key })))
    }
}

/// The network settings in memory.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// What local time is ahead of UTC, in minutes, learned from the clock
    /// the user set (`zone_of`).
    pub zone_min: Option<i16>,
    pub private: Private,
    /// The card holds a private part this device can't open: another Kinda's,
    /// or damaged. Kept until something is saved over it.
    pub locked: Option<String>,
}

impl Settings {
    /// Reads the card. No file, or a damaged one, is empty settings; a card
    /// error is an error, so nothing gets written over what it hides.
    pub fn load(storage: &mut impl Storage, key: Option<&DeviceKey>) -> Result<Self, StorageError> {
        let data = match storage.size(PATH) {
            Ok(size) if size > MAX_FILE => return Ok(Self::default()),
            Ok(_) => storage.read(PATH)?,
            Err(StorageError::NotFound) => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let file: File = serde_json::from_slice(&data).unwrap_or_default();
        let opened = file.sealed.as_deref().and_then(from_hex).zip(key).and_then(|(sealed, key)| key.open(&sealed)).map(Zeroizing::new);
        let private = opened.and_then(|json| serde_json::from_slice::<Private>(&json).ok());
        let locked = if private.is_some() { None } else { file.sealed };
        // A hand-edited zone may be anything.
        let zone_min = file.zone_min.filter(|&zone| zones().any(|z| z == zone));
        Ok(Self { zone_min, private: private.unwrap_or_default(), locked })
    }

    /// Writes the card. Without a `key` the private part isn't written: it
    /// stays in memory until Kinda goes off.
    pub fn save(&self, storage: &mut impl Storage, key: Option<&DeviceKey>) -> Result<(), StorageError> {
        let sealed = match key {
            Some(_) if self.private == Private::default() => self.locked.clone(),
            Some(key) => {
                let json = Zeroizing::new(serde_json::to_vec(&self.private).map_err(|_| StorageError::Io)?);
                Some(to_hex(&key.seal(&json).ok_or(StorageError::Io)?))
            }
            None => self.locked.clone(),
        };
        let json = serde_json::to_vec(&File { zone_min: self.zone_min, sealed }).map_err(|_| StorageError::Io)?;
        storage.write(PATH, &json)
    }

    /// Makes `change`.
    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::Joined(access) => {
                self.forget(&access.ssid);
                self.private.networks.insert(0, access.clone());
                self.private.networks.truncate(MAX_SAVED);
            }
            Change::Forgot(ssid) => self.forget(ssid),
            Change::Zone(zone_min) => self.zone_min = *zone_min,
            Change::Account(account) => self.private.account.clone_from(account),
        }
    }

    fn forget(&mut self, ssid: &Ssid) {
        self.private.networks.retain(|n| n.ssid != *ssid);
    }
}

/// One change of the settings. Those the card doesn't have yet are kept, and
/// made again on what a later read of it gives: a card that comes back
/// neither undoes them nor loses the rest.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// This network was joined: it goes first, in place of what was known.
    Joined(Access),
    Forgot(Ssid),
    /// The zone was learned, or `None`: the clock was set by hand since.
    Zone(Option<i16>),
    /// Signed in to this account, or out.
    Account(Option<Account>),
}

impl Change {
    /// Whether making `self` leaves nothing of `older`.
    pub fn replaces(&self, older: &Change) -> bool {
        match (self, older) {
            (Change::Zone(_), Change::Zone(_)) | (Change::Account(_), Change::Account(_)) => true,
            (Change::Joined(_) | Change::Forgot(_), Change::Joined(_) | Change::Forgot(_)) => self.ssid() == older.ssid(),
            (Change::Joined(_) | Change::Forgot(_) | Change::Zone(_) | Change::Account(_), _) => false,
        }
    }

    fn ssid(&self) -> Option<&Ssid> {
        match self {
            Change::Joined(access) => Some(&access.ssid),
            Change::Forgot(ssid) => Some(ssid),
            Change::Zone(_) | Change::Account(_) => None,
        }
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
    bytes.iter().flat_map(|&b| [digit(b >> 4), digit(b & 0xF)]).collect()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| char::from(b).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs.iter().map(|&[high, low]| Some(digit(high)? << 4 | digit(low)?)).collect()
}

/// From 1970 to 2000, where `Timestamp` starts.
const UNIX_2000_S: u64 = 946_684_800;
/// How far a clock set by hand may be off and still tell its zone.
const SLACK_S: i64 = 5 * 60;
/// The zones that aren't whole hours, summer times included, in minutes.
/// Every other quarter of an hour is a clock that's wrong, not a zone.
const ODD_ZONES_MIN: [i16; 13] = [-570, -210, -150, 210, 270, 330, 345, 390, 525, 570, 630, 765, 825];

/// Every zone there is, in minutes ahead of UTC.
fn zones() -> impl Iterator<Item = i16> {
    (-12..=14).map(|hours| hours * 60).chain(ODD_ZONES_MIN)
}

/// The zone of a clock that shows `local` (`Timestamp` seconds) while it's
/// `utc` (seconds since 1970), in minutes. `None` if no zone explains it
/// within `SLACK_S`: then the clock is wrong, and its zone unknown.
pub fn zone_of(local: u64, utc: u64) -> Option<i16> {
    let ahead = i64::try_from(local.checked_add(UNIX_2000_S)?).ok()? - i64::try_from(utc).ok()?;
    zones().find(|&zone| (ahead - i64::from(zone) * 60).abs() <= SLACK_S)
}

/// About what time it is in UTC by a clock that shows `local`, for checking
/// certificates when no time server answers. Without a zone it may be up to
/// 14 hours off, which matters only on a certificate's first and last day.
pub fn utc_of(local: u64, zone_min: Option<i16>) -> Option<u64> {
    local.checked_add(UNIX_2000_S)?.checked_sub_signed(i64::from(zone_min.unwrap_or(0)) * 60)
}

/// The local time (`Timestamp` seconds) in zone `zone_min` at `utc`.
pub fn local(utc: u64, zone_min: i16) -> Option<u64> {
    utc.checked_add_signed(i64::from(zone_min) * 60)?.checked_sub(UNIX_2000_S)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    fn key(id: u8) -> DeviceKey {
        DeviceKey::from_chip([id, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], [1; 6]).unwrap()
    }

    fn access(name: &str, password: &str) -> Access {
        Access { ssid: Ssid::new(name.as_bytes()).unwrap(), password: Some(Secret::from(password)) }
    }

    #[test]
    fn settings_come_back_sealed() {
        let mut card = MemStorage::default();
        let mut settings = Settings::load(&mut card, Some(&key(1))).unwrap();
        settings.apply(&Change::Joined(access("Nhà Lan", "hoa-sen-2024")));
        settings.zone_min = Some(420);
        let account = Account::new(Server::parse("http://nas:17200/sync").unwrap(), "minh", &Secret::from("sen-hong"));
        settings.apply(&Change::Account(account));
        settings.save(&mut card, Some(&key(1))).unwrap();
        assert_eq!(Settings::load(&mut card, Some(&key(1))).unwrap(), settings);
        // Nothing of it can be read on the card, not even in hex.
        let text = String::from_utf8(card.files[PATH].clone()).unwrap();
        for private in ["nas", "minh", &to_hex(b"minh"), "hoa-sen", "Lan", &to_hex(b"hoa-sen"), "networks", &to_hex(b"networks")] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }

    #[test]
    fn another_devices_settings_stay_until_something_is_saved_over_them() {
        let mut card = MemStorage::default();
        let mut theirs = Settings::default();
        theirs.apply(&Change::Joined(access("a", "password1")));
        theirs.save(&mut card, Some(&key(1))).unwrap();
        // Read and saved by another Kinda, then by one without a key.
        for reader in [Some(key(2)), None] {
            let mut ours = Settings::load(&mut card, reader.as_ref()).unwrap();
            assert!(ours.private.networks.is_empty() && ours.locked.is_some());
            ours.zone_min = Some(60);
            ours.save(&mut card, reader.as_ref()).unwrap();
            assert_eq!(Settings::load(&mut card, Some(&key(1))).unwrap().private, theirs.private);
        }
        // Without a key, a password never reaches the card.
        let mut ours = Settings::default();
        ours.apply(&Change::Joined(access("b", "password2")));
        let mut empty = MemStorage::default();
        ours.save(&mut empty, None).unwrap();
        assert_eq!(empty.files[PATH], b"{}");
    }

    #[test]
    fn bad_files_are_empty_settings_and_a_card_error_is_an_error() {
        let long = alloc::vec![b' '; 40 << 10];
        for bad in [&b"{"[..], b"[]", b"{\"sealed\":5}", b"{\"sealed\":\"zz\"}", b"{\"sealed\":\"abc\"}", b"{\"zone_min\":99999}", &long] {
            let settings = Settings::load(&mut MemStorage::with(&[(PATH, bad)]), Some(&key(1))).unwrap();
            assert_eq!(settings, Settings { locked: settings.locked.clone(), ..Settings::default() });
        }
        for (zone, read) in [("420", Some(420)), ("30000", None), ("435", None), ("-720", Some(-720))] {
            let file = alloc::format!("{{\"zone_min\":{zone}}}");
            assert_eq!(Settings::load(&mut MemStorage::with(&[(PATH, file.as_bytes())]), None).unwrap().zone_min, read);
        }
        assert_eq!(Settings::load(&mut MemStorage::no_card(), Some(&key(1))), Err(StorageError::NoCard));
    }

    #[test]
    fn the_last_network_joined_comes_first_and_old_ones_go() {
        let mut s = Settings::default();
        for i in 0..MAX_SAVED + 2 {
            s.apply(&Change::Joined(access(&alloc::format!("net {i}"), "password")));
        }
        s.apply(&Change::Joined(access("net 5", "another1")));
        let names: Vec<String> = s.private.networks.iter().map(|n| n.ssid.name()).collect();
        assert_eq!(names, ["net 5", "net 9", "net 8", "net 7", "net 6", "net 4", "net 3", "net 2"]);
        assert_eq!(s.private.networks[0], access("net 5", "another1"));
        s.apply(&Change::Forgot(Ssid::new(b"net 9").unwrap()));
        assert_eq!(s.private.networks.len(), MAX_SAVED - 1);
    }

    #[test]
    fn names_show_whatever_bytes_they_hold() {
        assert_eq!(Ssid::new("Nhà Lan".as_bytes()).unwrap().name(), "Nhà Lan");
        assert_eq!(Ssid::new(b"a\xFFb\nc").unwrap().name(), "a?b?c");
        assert!(Ssid::new(b"").is_none() && Ssid::new(&[b'a'; 33]).is_none());
    }

    #[test]
    fn a_clock_set_by_hand_tells_its_zone() {
        const UTC: u64 = 1_798_804_800;
        let at = |ahead: i64| (UTC - UNIX_2000_S).checked_add_signed(ahead).unwrap();
        for (ahead, zone) in [(7 * 3600, 420), (7 * 3600 + 299, 420), (7 * 3600 - 299, 420), (0, 0), (-9 * 3600 - 1800, -570), (5 * 3600 + 2700 + 60, 345), (14 * 3600, 840), (-12 * 3600, -720)] {
            assert_eq!(zone_of(at(ahead), UTC), Some(zone), "{ahead}");
            let back = local(UTC, zone).unwrap();
            assert!(back.abs_diff(at(ahead)) <= 299);
        }
        // No such zone (a clock 12 minutes fast in Hanoi, or 15), a day off,
        // and years off.
        for ahead in [7 * 3600 + 450, 7 * 3600 + 720, 7 * 3600 + 900, 24 * 3600, -13 * 3600, 400 * 86_400] {
            assert_eq!(zone_of(at(ahead), UTC), None, "{ahead}");
        }
        assert_eq!((zone_of(u64::MAX, UTC), zone_of(0, u64::MAX), local(5, -1)), (None, None, None));
    }
}
