//! The SCSI commands Linux, macOS and Windows send a removable disk, and
//! the answers. `Disk::plan` turns a command into a `Plan`, which
//! `transport` carries out.

use crate::{
    BLOCK,
    bot::{Command, SCSI_LEN},
};

/// Bytes in the longest answer that isn't card data.
pub const REPLY_MAX: usize = 36;

// Operation codes (SPC-4 and SBC-3).
const TEST_UNIT_READY: u8 = 0x00;
const REQUEST_SENSE: u8 = 0x03;
const INQUIRY: u8 = 0x12;
const MODE_SENSE_6: u8 = 0x1A;
const START_STOP_UNIT: u8 = 0x1B;
const PREVENT_ALLOW_REMOVAL: u8 = 0x1E;
const READ_FORMAT_CAPACITIES: u8 = 0x23;
const READ_CAPACITY_10: u8 = 0x25;
const READ_10: u8 = 0x28;
const WRITE_10: u8 = 0x2A;
const VERIFY_10: u8 = 0x2F;
const SYNCHRONIZE_CACHE_10: u8 = 0x35;
const MODE_SENSE_10: u8 = 0x5A;

/// Vital product data pages (INQUIRY with EVPD): the list of pages, and the
/// serial number.
const VPD_PAGES: u8 = 0x00;
const VPD_SERIAL: u8 = 0x80;

/// Bytes in the serial number: 12 hex digits, as BOT 4.1.1 asks for.
pub const SERIAL_LEN: usize = 12;

/// Why a command failed: the sense key and the additional sense code and
/// qualifier (SPC-4, 4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sense {
    key: u8,
    code: u8,
    qualifier: u8,
}

impl Sense {
    const fn new(key: u8, code: u8, qualifier: u8) -> Self {
        Self { key, code, qualifier }
    }

    pub const NONE: Self = Self::new(0, 0, 0);
    /// Not ready: medium not present.
    pub const NO_MEDIUM: Self = Self::new(2, 0x3A, 0);
    /// Medium error: unrecovered read error.
    pub const READ_ERROR: Self = Self::new(3, 0x11, 0);
    /// Medium error: write error.
    pub const WRITE_ERROR: Self = Self::new(3, 0x0C, 0);
    /// Illegal request: invalid command operation code.
    pub const UNKNOWN_COMMAND: Self = Self::new(5, 0x20, 0);
    /// Illegal request: logical block address out of range.
    pub const OUT_OF_RANGE: Self = Self::new(5, 0x21, 0);
    /// Illegal request: invalid field in the command.
    pub const BAD_FIELD: Self = Self::new(5, 0x24, 0);
    /// Data protect: write protected.
    #[cfg(feature = "write-protect")]
    pub const WRITE_PROTECTED: Self = Self::new(7, 0x27, 0);
    /// Illegal request: logical unit not supported.
    pub const NO_SUCH_UNIT: Self = Self::new(5, 0x25, 0);
}

/// A run of blocks inside the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocks {
    pub first: u32,
    /// At most 65,535: the commands hold 16 bits.
    pub count: u16,
}

impl Blocks {
    /// The run's size.
    pub fn bytes(self) -> u32 {
        // Fits: at most 65,535 * 512.
        u32::from(self.count) * BLOCK as u32
    }
}

/// A short answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    bytes: [u8; REPLY_MAX],
    len: u8,
}

impl Reply {
    /// `bytes`, cut to the `allowed` length the PC gave in the command.
    fn new(bytes: &[u8], allowed: usize) -> Self {
        let mut reply = Self { bytes: [0; REPLY_MAX], len: 0 };
        for (to, &from) in reply.bytes.iter_mut().zip(bytes.iter().take(allowed)) {
            *to = from;
            reply.len += 1;
        }
        reply
    }

    pub fn as_slice(&self) -> &[u8] {
        self.bytes.get(..usize::from(self.len)).unwrap_or(&[])
    }
}

/// What a command needs done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Nothing more: it passed.
    Done,
    /// It failed; the sense says why.
    Fail,
    Reply(Reply),
    /// Send these blocks to the PC.
    Read(Blocks),
    /// Take these blocks from the PC.
    Write(Blocks),
    /// Read these blocks and send nothing.
    Verify(Blocks),
    /// Wait until the card has stored every write.
    Sync,
    /// As `Sync`; then the PC is done with the disk.
    Eject,
    /// As `Sync`; the PC stops the disk but may start it again.
    Stop,
}

/// The disk as the PC sees it.
#[derive(Debug)]
pub struct Disk {
    /// The card's size in blocks.
    blocks: u32,
    serial: [u8; SERIAL_LEN],
    /// Why the last command failed, for REQUEST SENSE.
    sense: Sense,
    /// The card is still there for the PC: not ejected, not lost.
    present: bool,
    #[cfg(feature = "write-protect")]
    write_protected: bool,
}

/// The big-endian `u16` at `at` in the command.
fn u16_at(c: &[u8; SCSI_LEN], at: usize) -> u16 {
    let mut bytes = c.iter().skip(at).copied();
    u16::from_be_bytes(core::array::from_fn(|_| bytes.next().unwrap_or(0)))
}

/// The big-endian `u32` at `at` in the command.
fn u32_at(c: &[u8; SCSI_LEN], at: usize) -> u32 {
    let mut bytes = c.iter().skip(at).copied();
    u32::from_be_bytes(core::array::from_fn(|_| bytes.next().unwrap_or(0)))
}

/// The length of a command by its operation code's group (SPC-4, 4.2.5.1).
/// 0 for the groups without a fixed length, none of which Kinda knows.
fn length_of(operation: u8) -> u8 {
    match operation >> 5 {
        0 => 6,
        1 | 2 => 10,
        4 => 16,
        5 => 12,
        _ => 0,
    }
}

impl Disk {
    pub fn new(blocks: u32, serial: [u8; SERIAL_LEN]) -> Self {
        Self {
            blocks,
            serial,
            sense: Sense::NONE,
            present: true,
            #[cfg(feature = "write-protect")]
            write_protected: false,
        }
    }

    /// Refuses every write from now on, and tells the PC so.
    #[cfg(feature = "write-protect")]
    pub fn write_protect(&mut self) {
        self.write_protected = true;
    }

    /// The device-specific byte of a mode header: bit 7 is write protection.
    fn mode_flags(&self) -> u8 {
        #[cfg(feature = "write-protect")]
        if self.write_protected {
            return 0x80;
        }
        0
    }

    /// Records why the command that is running failed.
    pub fn fail(&mut self, why: Sense) {
        self.sense = why;
    }

    /// The card is gone for the PC: every later use says "no medium".
    pub fn remove(&mut self) {
        self.present = false;
    }

    /// `why` as the sense, and the plan of a failed command.
    fn refuse(&mut self, why: Sense) -> Plan {
        self.fail(why);
        Plan::Fail
    }

    /// What `command` needs. Never trusts a field: unknown commands and
    /// blocks past the end fail, with the sense set.
    pub fn plan(&mut self, command: &Command) -> Plan {
        let c = &command.scsi;
        let operation = c[0];
        if operation == REQUEST_SENSE {
            // Reading the sense clears it.
            let sense = core::mem::replace(&mut self.sense, Sense::NONE);
            return Plan::Reply(sense_reply(sense, usize::from(c[4])));
        }
        self.sense = Sense::NONE;
        if command.lun != 0 {
            return self.refuse(Sense::NO_SUCH_UNIT);
        }
        if command.scsi_len < length_of(operation) {
            return self.refuse(Sense::BAD_FIELD);
        }
        match operation {
            INQUIRY => self.inquiry(c),
            // Nothing locks the card in, and the PC may ask before it ejects or after.
            PREVENT_ALLOW_REMOVAL => Plan::Done,
            START_STOP_UNIT => match (c[4] & 0x02 != 0, c[4] & 0x01 != 0) {
                // Already ejected.
                (_, false) if !self.present => Plan::Done,
                (true, false) => Plan::Eject,
                (false, false) => Plan::Stop,
                (_, true) if self.present => Plan::Done,
                (_, true) => self.refuse(Sense::NO_MEDIUM),
            },
            // A header without pages: no write cache.
            MODE_SENSE_6 => Plan::Reply(Reply::new(&[3, 0, self.mode_flags(), 0], usize::from(c[4]))),
            MODE_SENSE_10 => Plan::Reply(Reply::new(&[0, 6, 0, self.mode_flags(), 0, 0, 0, 0], usize::from(u16_at(c, 7)))),
            TEST_UNIT_READY | READ_FORMAT_CAPACITIES | READ_CAPACITY_10 | READ_10 | WRITE_10 | VERIFY_10 | SYNCHRONIZE_CACHE_10 if !self.present => {
                self.refuse(Sense::NO_MEDIUM)
            }
            TEST_UNIT_READY => Plan::Done,
            READ_FORMAT_CAPACITIES => {
                let [b0, b1, b2, b3] = self.blocks.to_be_bytes();
                // One entry of 8 bytes: the size, "formatted", 512-byte blocks.
                Plan::Reply(Reply::new(&[0, 0, 0, 8, b0, b1, b2, b3, 2, 0, 2, 0], usize::from(u16_at(c, 7))))
            }
            READ_CAPACITY_10 => {
                let [b0, b1, b2, b3] = self.blocks.saturating_sub(1).to_be_bytes();
                Plan::Reply(Reply::new(&[b0, b1, b2, b3, 0, 0, 2, 0], REPLY_MAX))
            }
            READ_10 => self.blocks_of(c, Plan::Read),
            #[cfg(feature = "write-protect")]
            WRITE_10 if self.write_protected => self.refuse(Sense::WRITE_PROTECTED),
            WRITE_10 => self.blocks_of(c, Plan::Write),
            // Comparing with data from the PC (BYTCHK) isn't supported.
            VERIFY_10 if c[1] & 0x06 != 0 => self.refuse(Sense::BAD_FIELD),
            VERIFY_10 => self.blocks_of(c, Plan::Verify),
            SYNCHRONIZE_CACHE_10 => Plan::Sync,
            _ => self.refuse(Sense::UNKNOWN_COMMAND),
        }
    }

    /// `plan` for the blocks a 10-byte command names, if the card has them.
    fn blocks_of(&mut self, c: &[u8; SCSI_LEN], plan: fn(Blocks) -> Plan) -> Plan {
        let run = Blocks { first: u32_at(c, 2), count: u16_at(c, 7) };
        match run.first.checked_add(u32::from(run.count)) {
            Some(end) if end <= self.blocks => plan(run),
            _ => self.refuse(Sense::OUT_OF_RANGE),
        }
    }

    fn inquiry(&mut self, c: &[u8; SCSI_LEN]) -> Plan {
        let allowed = usize::from(u16_at(c, 3));
        let (vital, page) = (c[1] & 1 != 0, c[2]);
        match (vital, page) {
            (false, 0) => {
                // A disk, removable, SPC-2, 31 more bytes; then the vendor
                // (8 bytes), the product (16) and the revision (4).
                const HEAD: [u8; 8] = [0x00, 0x80, 0x04, 0x02, 31, 0, 0, 0];
                let mut data = [0; 36];
                for (to, &from) in data.iter_mut().zip(HEAD.iter().chain(b"Kinda   SD card         1.0 ")) {
                    *to = from;
                }
                Plan::Reply(Reply::new(&data, allowed))
            }
            (true, VPD_PAGES) => Plan::Reply(Reply::new(&[0, VPD_PAGES, 0, 2, VPD_PAGES, VPD_SERIAL], allowed)),
            (true, VPD_SERIAL) => {
                let mut data = [0; 4 + SERIAL_LEN];
                // Fits: 12.
                for (to, &from) in data.iter_mut().zip([0, VPD_SERIAL, 0, SERIAL_LEN as u8].iter().chain(&self.serial)) {
                    *to = from;
                }
                Plan::Reply(Reply::new(&data, allowed))
            }
            _ => self.refuse(Sense::BAD_FIELD),
        }
    }
}

/// `sense` in the fixed format (SPC-4, 4.5.3): current error, 10 more bytes.
fn sense_reply(sense: Sense, allowed: usize) -> Reply {
    Reply::new(&[0x70, 0, sense.key, 0, 0, 0, 0, 10, 0, 0, 0, 0, sense.code, sense.qualifier, 0, 0, 0, 0], allowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::{Direction, tests::wrapper};

    const SERIAL: [u8; SERIAL_LEN] = *b"0123456789AB";

    fn disk() -> Disk {
        Disk::new(1000, SERIAL)
    }

    fn plan(disk: &mut Disk, scsi: &[u8]) -> Plan {
        disk.plan(&Command::parse(&wrapper(0, Direction::In, scsi)).unwrap())
    }

    /// Asserts that `scsi` fails with `why`, read back with REQUEST SENSE.
    #[track_caller]
    fn refused(disk: &mut Disk, scsi: &[u8], why: Sense) {
        assert_eq!(plan(disk, scsi), Plan::Fail, "{scsi:02x?}");
        assert_eq!(sense(disk), (why.key, why.code, why.qualifier), "{scsi:02x?}");
    }

    fn sense(disk: &mut Disk) -> (u8, u8, u8) {
        let r = reply(plan(disk, &[REQUEST_SENSE, 0, 0, 0, 18, 0]));
        assert_eq!((r.len(), r[0], r[7]), (18, 0x70, 10));
        (r[2], r[12], r[13])
    }

    #[track_caller]
    fn reply(plan: Plan) -> alloc::vec::Vec<u8> {
        let Plan::Reply(r) = plan else { panic!("{plan:?}") };
        r.as_slice().to_vec()
    }

    fn rw(operation: u8, first: u32, count: u16) -> [u8; 10] {
        let (f, n) = (first.to_be_bytes(), count.to_be_bytes());
        [operation, 0, f[0], f[1], f[2], f[3], 0, n[0], n[1], 0]
    }

    #[test]
    fn a_pc_learns_what_the_disk_is() {
        let mut d = disk();
        let r = reply(plan(&mut d, &[INQUIRY, 0, 0, 0, 36, 0]));
        assert_eq!(r.len(), 36);
        assert_eq!((r[0], r[1], usize::from(r[4]) + 5), (0, 0x80, 36), "a removable disk");
        assert_eq!(&r[8..], b"Kinda   SD card         1.0 ");
        assert_eq!(reply(plan(&mut d, &[INQUIRY, 0, 0, 0, 5, 0])).len(), 5, "cut to what the PC allows");
        assert_eq!(reply(plan(&mut d, &[INQUIRY, 1, 0, 0, 255, 0])), [0, 0, 0, 2, 0, 0x80]);
        assert_eq!(reply(plan(&mut d, &[INQUIRY, 1, 0x80, 0, 255, 0])), [&[0, 0x80, 0, 12], &SERIAL[..]].concat());
        refused(&mut d, &[INQUIRY, 1, 0xB0, 0, 255, 0], Sense::BAD_FIELD);
        refused(&mut d, &[INQUIRY, 0, 1, 0, 255, 0], Sense::BAD_FIELD);
        assert_eq!(reply(plan(&mut d, &rw(READ_CAPACITY_10, 0, 0))), [0, 0, 0x03, 0xE7, 0, 0, 2, 0], "the last block, then the block size");
        assert_eq!(reply(plan(&mut d, &rw(READ_FORMAT_CAPACITIES, 0, 252))), [0, 0, 0, 8, 0, 0, 0x03, 0xE8, 2, 0, 2, 0]);
        assert_eq!(reply(plan(&mut d, &[MODE_SENSE_6, 0, 0x3F, 0, 192, 0])), [3, 0, 0, 0], "not write protected");
        assert_eq!(reply(plan(&mut d, &rw(MODE_SENSE_10, 0x3F00_0000, 8))), [0, 6, 0, 0, 0, 0, 0, 0]);
        assert_eq!(plan(&mut d, &[TEST_UNIT_READY; 6]), Plan::Done);
        assert_eq!(plan(&mut d, &[PREVENT_ALLOW_REMOVAL, 0, 0, 0, 1, 0]), Plan::Done);
    }

    #[test]
    fn blocks_stay_inside_the_card() {
        let mut d = disk();
        for (operation, plan_of) in [(READ_10, Plan::Read as fn(Blocks) -> Plan), (WRITE_10, Plan::Write), (VERIFY_10, Plan::Verify)] {
            for (first, count) in [(0, 1), (0, 1000), (999, 1), (0, 0), (1000, 0)] {
                assert_eq!(plan(&mut d, &rw(operation, first, count)), plan_of(Blocks { first, count }));
            }
            for (first, count) in [(1000, 1), (999, 2), (0, 1001), (1001, 0), (u32::MAX, 1), (u32::MAX, u16::MAX)] {
                refused(&mut d, &rw(operation, first, count), Sense::OUT_OF_RANGE);
            }
        }
        assert_eq!(Blocks { first: 0, count: u16::MAX }.bytes(), 65_535 * 512);
        refused(&mut d, &[VERIFY_10, 0x02, 0, 0, 0, 0, 0, 0, 1, 0], Sense::BAD_FIELD);
    }

    #[test]
    fn unknown_and_short_commands_fail() {
        let known = [
            TEST_UNIT_READY, REQUEST_SENSE, INQUIRY, MODE_SENSE_6, START_STOP_UNIT, PREVENT_ALLOW_REMOVAL, READ_FORMAT_CAPACITIES,
            READ_CAPACITY_10, READ_10, WRITE_10, VERIFY_10, SYNCHRONIZE_CACHE_10, MODE_SENSE_10,
        ];
        let mut d = disk();
        for operation in (0..=u8::MAX).filter(|o| !known.contains(o)) {
            let mut scsi = [0xFF; 16];
            scsi[0] = operation;
            refused(&mut d, &scsi, Sense::UNKNOWN_COMMAND);
        }
        // A 10-byte command of which the PC sent 6.
        refused(&mut d, &rw(READ_10, 0, 1)[..6], Sense::BAD_FIELD);
        refused(&mut d, &[INQUIRY], Sense::BAD_FIELD);
    }

    #[test]
    fn the_sense_is_read_once_and_goes_with_the_next_command() {
        let mut d = disk();
        assert_eq!(plan(&mut d, &rw(READ_10, 1000, 1)), Plan::Fail);
        assert_ne!(sense(&mut d), (0, 0, 0));
        assert_eq!(sense(&mut d), (0, 0, 0));
        assert_eq!(plan(&mut d, &rw(READ_10, 1000, 1)), Plan::Fail);
        assert_eq!(plan(&mut d, &[TEST_UNIT_READY; 6]), Plan::Done);
        assert_eq!(sense(&mut d), (0, 0, 0));
    }

    #[cfg(feature = "write-protect")]
    #[test]
    fn a_protected_disk_says_so_and_refuses_writes() {
        let mut d = disk();
        d.write_protect();
        assert_eq!(reply(plan(&mut d, &[MODE_SENSE_6, 0, 0x3F, 0, 192, 0])), [3, 0, 0x80, 0]);
        assert_eq!(reply(plan(&mut d, &rw(MODE_SENSE_10, 0x3F00_0000, 8))), [0, 6, 0, 0x80, 0, 0, 0, 0]);
        refused(&mut d, &rw(WRITE_10, 0, 1), Sense::WRITE_PROTECTED);
        assert_eq!(plan(&mut d, &rw(READ_10, 0, 1)), Plan::Read(Blocks { first: 0, count: 1 }));
    }

    #[test]
    fn other_units_dont_exist() {
        let mut w = wrapper(0, Direction::In, &[TEST_UNIT_READY; 6]);
        w[13] = 1;
        let mut d = disk();
        assert_eq!(d.plan(&Command::parse(&w).unwrap()), Plan::Fail);
        assert_eq!(sense(&mut d), (5, 0x25, 0));
    }

    #[test]
    fn an_ejected_disk_has_no_medium() {
        let mut d = disk();
        assert_eq!(plan(&mut d, &[START_STOP_UNIT, 0, 0, 0, 1, 0]), Plan::Done, "start");
        assert_eq!(plan(&mut d, &[START_STOP_UNIT, 0, 0, 0, 0, 0]), Plan::Stop);
        assert_eq!(plan(&mut d, &[START_STOP_UNIT, 0, 0, 0, 2, 0]), Plan::Eject);
        d.remove();
        for operation in [TEST_UNIT_READY, READ_FORMAT_CAPACITIES, READ_CAPACITY_10, READ_10, WRITE_10, VERIFY_10, SYNCHRONIZE_CACHE_10] {
            refused(&mut d, &rw(operation, 0, 1), Sense::NO_MEDIUM);
        }
        refused(&mut d, &[START_STOP_UNIT, 0, 0, 0, 1, 0], Sense::NO_MEDIUM);
        assert_eq!(plan(&mut d, &[START_STOP_UNIT, 0, 0, 0, 2, 0]), Plan::Done, "ejecting again");
        assert!(matches!(plan(&mut d, &[INQUIRY, 0, 0, 0, 36, 0]), Plan::Reply(_)), "it's still a disk");
    }
}
