//! The wrappers of Bulk-Only Transport 1.0: the PC's command (CBW) and the
//! device's status (CSW).

/// Bytes in a command wrapper; one of any other length isn't valid.
pub const COMMAND_LEN: usize = 31;
/// Bytes in a status wrapper.
pub const STATUS_LEN: usize = 13;
/// The class request that asks to drop everything and wait for a new command.
pub const REQUEST_RESET: u8 = 0xFF;
/// The class request for the highest logical unit number.
pub const REQUEST_MAX_LUN: u8 = 0xFE;

const COMMAND_SIGNATURE: u32 = 0x4342_5355;
const STATUS_SIGNATURE: u32 = 0x5342_5355;
/// The longest SCSI command a wrapper holds.
pub const SCSI_LEN: usize = 16;

/// Which way the data goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// From the device to the PC.
    In,
    /// From the PC to the device.
    Out,
}

/// One command from the PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// The PC's number for the command; the status repeats it.
    tag: u32,
    /// The bytes the PC moves after the command, whatever the command needs.
    pub length: u32,
    pub direction: Direction,
    /// The logical unit the command is for; Kinda has only unit 0.
    pub lun: u8,
    /// The SCSI command, zeros past its end.
    pub scsi: [u8; SCSI_LEN],
    /// The bytes of `scsi` the PC sent.
    pub scsi_len: u8,
}

impl Command {
    /// The command in `packet`, or `None` if it isn't a valid and
    /// meaningful wrapper (BOT 6.2).
    pub fn parse(packet: &[u8]) -> Option<Self> {
        let packet: &[u8; COMMAND_LEN] = packet.try_into().ok()?;
        let (words, rest) = packet.as_chunks::<4>();
        let &[signature, tag, length, [flags, lun, scsi_len, first], ..] = words else { return None };
        // Reserved bits must be zero: 6:0 of the flags, 7:4 of the unit and 7:5 of the length.
        if u32::from_le_bytes(signature) != COMMAND_SIGNATURE || flags & 0x7F != 0 || lun > 15 || !(1..=SCSI_LEN).contains(&usize::from(scsi_len)) {
            return None;
        }
        let mut scsi = [0; SCSI_LEN];
        let sent = core::iter::once(first).chain(words.iter().skip(4).flatten().copied()).chain(rest.iter().copied());
        for (to, from) in scsi.iter_mut().zip(sent.take(usize::from(scsi_len))) {
            *to = from;
        }
        let direction = if flags & 0x80 != 0 { Direction::In } else { Direction::Out };
        Some(Self { tag: u32::from_le_bytes(tag), length: u32::from_le_bytes(length), direction, lun, scsi, scsi_len })
    }

    /// The status wrapper that ends this command. `used` is how many of the
    /// PC's `length` bytes meant something: the rest were padding, or thrown
    /// away.
    pub fn status(&self, status: Status, used: u32) -> [u8; STATUS_LEN] {
        let mut out = [0; STATUS_LEN];
        let residue = self.length.saturating_sub(used);
        let fields = [STATUS_SIGNATURE, self.tag, residue].into_iter().flat_map(u32::to_le_bytes);
        for (to, from) in out.iter_mut().zip(fields.chain([status as u8])) {
            *to = from;
        }
        out
    }
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Passed = 0,
    /// The PC asks why with REQUEST SENSE.
    Failed = 1,
    /// The PC and the command disagree about the data: the PC starts over
    /// with a reset.
    PhaseError = 2,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A command wrapper as a PC sends it.
    pub fn wrapper(length: u32, direction: Direction, scsi: &[u8]) -> [u8; COMMAND_LEN] {
        let mut w = [0; COMMAND_LEN];
        w[..4].copy_from_slice(b"USBC");
        w[4..8].copy_from_slice(&0xCAFE_F00Du32.to_le_bytes());
        w[8..12].copy_from_slice(&length.to_le_bytes());
        w[12] = if direction == Direction::In { 0x80 } else { 0 };
        w[14] = scsi.len() as u8;
        w[15..15 + scsi.len()].copy_from_slice(scsi);
        w
    }

    #[test]
    fn a_command_parses() {
        let scsi: [u8; 16] = core::array::from_fn(|i| i as u8 + 1);
        let c = Command::parse(&wrapper(0x1234_5678, Direction::In, &scsi)).unwrap();
        assert_eq!((c.tag, c.length, c.direction, c.lun, c.scsi, c.scsi_len), (0xCAFE_F00D, 0x1234_5678, Direction::In, 0, scsi, 16));
        let c = Command::parse(&wrapper(0, Direction::Out, &[7; 6])).unwrap();
        assert_eq!((c.direction, c.scsi_len), (Direction::Out, 6));
        assert_eq!(c.scsi, [7, 7, 7, 7, 7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn bytes_past_the_commands_length_are_left_out() {
        let mut w = wrapper(0, Direction::In, &[9; 16]);
        w[14] = 6;
        assert_eq!(Command::parse(&w).unwrap().scsi, [9, 9, 9, 9, 9, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn any_other_wrapper_is_refused() {
        let good = wrapper(512, Direction::In, &[0x28; 10]);
        for len in 0..COMMAND_LEN {
            assert_eq!(Command::parse(&good[..len]), None, "{len} bytes");
        }
        assert_eq!(Command::parse(&[0x55; 512]), None, "a data packet");
        // Every byte with a meaning, set to something it can't be.
        for (at, value) in [(0, b'X'), (12, 0x81), (13, 16), (14, 0), (14, 17), (14, 255)] {
            let mut w = good;
            w[at] = value;
            assert_eq!(Command::parse(&w), None, "byte {at} = {value}");
        }
    }

    #[test]
    fn a_status_repeats_the_tag_and_says_what_was_unused() {
        let c = Command::parse(&wrapper(1000, Direction::In, &[0; 6])).unwrap();
        let s = c.status(Status::Failed, 400);
        assert_eq!(&s[..4], b"USBS");
        assert_eq!(s[4..8], 0xCAFE_F00Du32.to_le_bytes());
        assert_eq!(s[8..12], 600u32.to_le_bytes());
        assert_eq!(s[12], 1);
        assert_eq!(c.status(Status::Passed, 2000)[8..12], [0; 4], "never below zero");
    }
}
