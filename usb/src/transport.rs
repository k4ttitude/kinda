//! Carries out one command: moves the data, then sends the status.
//!
//! It never stalls an endpoint, which Bulk-Only Transport also allows for:
//! embassy-usb gives a class no way to, and the USB driver doesn't restart
//! the packet numbering after a stall, so the next packet could get lost.
//! Instead it always moves exactly the bytes the PC said: a short answer is
//! padded with zeros, and data nobody wants is read and thrown away. The
//! status says how much of it counted (BOT 6.7, cases 4, 5, 9 and 11).

use embassy_futures::yield_now;

use crate::{
    BLOCK, PACKET,
    bot::{Command, Direction, Status},
    scsi::{Blocks, Disk, Plan, Sense},
};

/// The connection went: a reset, or the PC is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disconnected;

/// The two bulk endpoints.
#[expect(async_fn_in_trait, reason = "used with one executor and never sent to another thread")]
pub trait Pipe {
    /// The next packet from the PC. `buf` has room for `PACKET` bytes.
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Disconnected>;
    /// Sends one packet of at most `PACKET` bytes.
    async fn write(&mut self, packet: &[u8]) -> Result<(), Disconnected>;
}

/// Why the card didn't do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardError {
    /// It was taken out, or swapped.
    Gone,
    /// The transfer failed.
    Failed,
}

/// The SD card, with a buffer that holds a run of blocks on their way.
pub trait Card {
    /// The buffer: whole blocks, at least one.
    fn buffer(&mut self) -> &mut [u8];
    /// Reads `run` into the start of the buffer, which has room for it.
    fn read(&mut self, run: Blocks) -> Result<(), CardError>;
    /// Writes `run` from the start of the buffer, and returns once the card
    /// has stored it. A later call never reports an error of this one.
    fn write(&mut self, run: Blocks) -> Result<(), CardError>;
    /// Waits until the card has stored every write.
    fn sync(&mut self) -> Result<(), CardError>;
}

/// What a command meant for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing.
    Served,
    /// The PC read or wrote files.
    Used,
    Ejected,
    Stopped,
    CardGone,
}

/// The data stage of a command: what the PC still sends or expects.
struct Data<'a, P> {
    pipe: &'a mut P,
    packet: &'a mut [u8; PACKET],
    direction: Direction,
    left: u32,
}

impl<P: Pipe> Data<'_, P> {
    /// Sends `reply`, padded with zeros to the packet's end.
    async fn reply(&mut self, reply: &[u8]) -> Result<(), Disconnected> {
        self.packet.fill(0);
        for (to, &from) in self.packet.iter_mut().zip(reply) {
            *to = from;
        }
        self.send_packet().await
    }

    /// Sends the start of `packet`, as much as the PC still expects.
    async fn send_packet(&mut self) -> Result<(), Disconnected> {
        // Fits: at most `PACKET`.
        let n = self.left.min(PACKET as u32);
        if let Some(packet) = self.packet.get(..n as usize).filter(|p| !p.is_empty()) {
            self.pipe.write(packet).await?;
        }
        self.left -= n;
        Ok(())
    }

    /// Sends `blocks`, a packet each.
    async fn send(&mut self, blocks: &[u8]) -> Result<(), Disconnected> {
        for packet in blocks.chunks(PACKET) {
            self.pipe.write(packet).await?;
        }
        self.left = self.left.saturating_sub(len_u32(blocks));
        Ok(())
    }

    /// Fills `blocks` from the PC. False if the PC ended its data early.
    async fn receive(&mut self, blocks: &mut [u8]) -> Result<bool, Disconnected> {
        for packet in blocks.chunks_mut(PACKET) {
            let n = self.pipe.read(packet).await?;
            if n < packet.len() {
                self.left = 0;
                return Ok(false);
            }
            self.left = self.left.saturating_sub(len_u32(packet));
        }
        Ok(true)
    }

    /// Moves what's left with nothing in it: zeros to the PC, or its data
    /// thrown away.
    async fn finish(&mut self) -> Result<(), Disconnected> {
        if self.direction == Direction::In {
            self.packet.fill(0);
        }
        while self.left > 0 {
            match self.direction {
                Direction::In => self.send_packet().await?,
                Direction::Out => {
                    let n = self.pipe.read(self.packet).await?;
                    // A short packet ends the PC's data.
                    self.left = if n < PACKET { 0 } else { self.left.saturating_sub(PACKET as u32) };
                }
            }
        }
        Ok(())
    }
}

/// `bytes`' length. Fits: slices here are at most the card's buffer.
fn len_u32(bytes: &[u8]) -> u32 {
    bytes.len() as u32
}

/// How the blocks of a command went.
struct Moved {
    /// Bytes that counted.
    bytes: u32,
    error: Option<CardError>,
    /// The PC sent less than it said.
    short: bool,
}

/// `run` in pieces that fit a buffer of `room` bytes.
fn pieces(run: Blocks, room: usize) -> impl Iterator<Item = Blocks> {
    // At least a block at a time, so this always ends.
    let most = u16::try_from(room / BLOCK).unwrap_or(u16::MAX).max(1);
    let mut left = run;
    core::iter::from_fn(move || {
        let count = left.count.min(most);
        let piece = Blocks { first: left.first, count };
        // `Disk::plan` checked that the run ends inside the card: no overflow.
        left = Blocks { first: left.first.saturating_add(u32::from(count)), count: left.count - count };
        (count > 0).then_some(piece)
    })
}

/// The part of `card`'s buffer that holds `piece`.
fn part<C: Card>(card: &mut C, piece: Blocks) -> &mut [u8] {
    let buffer = card.buffer();
    let len = (piece.bytes() as usize).min(buffer.len());
    buffer.split_at_mut(len).0
}

/// Reads `run` from the card, and sends it unless `data` is `None`.
async fn read<P: Pipe, C: Card>(run: Blocks, card: &mut C, mut data: Option<&mut Data<'_, P>>) -> Result<Moved, Disconnected> {
    let mut moved = Moved { bytes: 0, error: None, short: false };
    for piece in pieces(run, card.buffer().len()) {
        if let Err(e) = card.read(piece) {
            moved.error = Some(e);
            break;
        }
        match &mut data {
            Some(data) => {
                data.send(part(card, piece)).await?;
                moved.bytes += piece.bytes();
            }
            // Reading a long run takes seconds: let the rest of Kinda run.
            None => yield_now().await,
        }
    }
    Ok(moved)
}

/// Takes `run` from the PC and writes it to the card. Returns once the card
/// has stored it.
async fn write<P: Pipe, C: Card>(run: Blocks, card: &mut C, data: &mut Data<'_, P>) -> Result<Moved, Disconnected> {
    let mut moved = Moved { bytes: 0, error: None, short: false };
    for piece in pieces(run, card.buffer().len()) {
        if !data.receive(part(card, piece)).await? {
            moved.short = true;
            break;
        }
        if let Err(e) = card.write(piece) {
            moved.error = Some(e);
            break;
        }
        moved.bytes += piece.bytes();
    }
    if moved.error.is_none() {
        moved.error = card.sync().err();
    }
    Ok(moved)
}

/// Runs `command` to its end. `packet` is scratch space. If the future is
/// dropped, the card has the blocks written so far, and the PC got no status.
pub async fn execute<P: Pipe, C: Card>(disk: &mut Disk, command: &Command, pipe: &mut P, card: &mut C, packet: &mut [u8; PACKET]) -> Result<Outcome, Disconnected> {
    let plan = disk.plan(command);
    let needs = match &plan {
        // Fits: at most `REPLY_MAX`.
        Plan::Reply(reply) => Some((len_u32(reply.as_slice()), Direction::In)),
        Plan::Read(run) => Some((run.bytes(), Direction::In)),
        Plan::Write(run) => Some((run.bytes(), Direction::Out)),
        Plan::Done | Plan::Fail | Plan::Verify(_) | Plan::Sync | Plan::Eject | Plan::Stop => None,
    };
    let mut data = Data { pipe, packet, direction: command.direction, left: command.length };
    // The PC moves less than the command does, or the other way (BOT 6.7,
    // cases 2, 3, 7, 8, 10 and 13): the card isn't touched.
    if needs.is_some_and(|(bytes, direction)| bytes > command.length || bytes > 0 && direction != command.direction) {
        data.finish().await?;
        data.pipe.write(&command.status(Status::PhaseError, 0)).await?;
        return Ok(Outcome::Served);
    }

    let (mut used, mut status, mut outcome) = (0, Status::Passed, Outcome::Served);
    let mut card_error = None;
    match plan {
        Plan::Done => {}
        Plan::Fail => status = Status::Failed,
        // An answer of no bytes may come with data from the PC: `finish`
        // moves that.
        Plan::Reply(reply) if reply.as_slice().is_empty() => {}
        Plan::Reply(reply) => {
            data.reply(reply.as_slice()).await?;
            used = len_u32(reply.as_slice());
        }
        Plan::Read(run) | Plan::Verify(run) => {
            let send = matches!(plan, Plan::Read(_)).then_some(&mut data);
            let moved = read(run, card, send).await?;
            used = moved.bytes;
            card_error = moved.error.map(|e| (e, Sense::READ_ERROR));
            outcome = Outcome::Used;
        }
        Plan::Write(run) => {
            let moved = write(run, card, &mut data).await?;
            used = moved.bytes;
            card_error = moved.error.map(|e| (e, Sense::WRITE_ERROR));
            if moved.short {
                status = Status::PhaseError;
            }
            outcome = Outcome::Used;
        }
        Plan::Sync | Plan::Eject | Plan::Stop => {
            card_error = card.sync().err().map(|e| (e, Sense::WRITE_ERROR));
            if card_error.is_none() {
                match plan {
                    Plan::Eject => {
                        disk.remove();
                        outcome = Outcome::Ejected;
                    }
                    Plan::Stop => outcome = Outcome::Stopped,
                    Plan::Sync | Plan::Done | Plan::Fail | Plan::Reply(_) | Plan::Read(_) | Plan::Verify(_) | Plan::Write(_) => {}
                }
            }
        }
    }
    match card_error {
        Some((CardError::Gone, _)) => {
            disk.fail(Sense::NO_MEDIUM);
            disk.remove();
            (status, outcome) = (Status::Failed, Outcome::CardGone);
        }
        Some((CardError::Failed, why)) => {
            disk.fail(why);
            status = Status::Failed;
        }
        None => {}
    }
    data.finish().await?;
    data.pipe.write(&command.status(status, used)).await?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use alloc::{collections::VecDeque, vec, vec::Vec};

    use embassy_futures::block_on;

    use super::*;
    use crate::{
        bot::{STATUS_LEN, tests::wrapper},
        scsi::SERIAL_LEN,
    };

    const BLOCKS: u32 = 300;

    /// A PC that has sent `from_pc` and keeps what it gets.
    #[derive(Default)]
    struct Pc {
        from_pc: VecDeque<Vec<u8>>,
        to_pc: Vec<Vec<u8>>,
    }

    impl Pipe for Pc {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Disconnected> {
            assert!(buf.len() >= PACKET, "room for any packet");
            let packet = self.from_pc.pop_front().ok_or(Disconnected)?;
            buf[..packet.len()].copy_from_slice(&packet);
            Ok(packet.len())
        }

        async fn write(&mut self, packet: &[u8]) -> Result<(), Disconnected> {
            assert!((1..=PACKET).contains(&packet.len()));
            self.to_pc.push(packet.to_vec());
            Ok(())
        }
    }

    /// A card in memory with a small buffer.
    struct Memory {
        data: Vec<u8>,
        buffer: Vec<u8>,
        /// Reads and writes that reach this block fail with this.
        bad: Option<(u32, CardError)>,
        sync: Result<(), CardError>,
        /// Written since the last sync.
        unsynced: bool,
        transfers: usize,
    }

    impl Memory {
        fn new() -> Self {
            let data = (0..BLOCKS).flat_map(|i| [i as u8; BLOCK]).collect();
            Self { data, buffer: vec![0; 4 * BLOCK], bad: None, sync: Ok(()), unsynced: false, transfers: 0 }
        }

        fn at(&mut self, run: Blocks) -> Result<core::ops::Range<usize>, CardError> {
            self.transfers += 1;
            let end = run.first + u32::from(run.count);
            match self.bad {
                Some((bad, e)) if (run.first..end).contains(&bad) => Err(e),
                _ => Ok(run.first as usize * BLOCK..end as usize * BLOCK),
            }
        }
    }

    impl Card for Memory {
        fn buffer(&mut self) -> &mut [u8] {
            &mut self.buffer
        }

        fn read(&mut self, run: Blocks) -> Result<(), CardError> {
            let at = self.at(run)?;
            self.buffer[..at.len()].copy_from_slice(&self.data[at]);
            Ok(())
        }

        fn write(&mut self, run: Blocks) -> Result<(), CardError> {
            let at = self.at(run)?;
            self.data[at.clone()].copy_from_slice(&self.buffer[..at.len()]);
            self.unsynced = true;
            Ok(())
        }

        fn sync(&mut self) -> Result<(), CardError> {
            self.unsynced = false;
            self.sync
        }
    }

    struct Setup {
        pc: Pc,
        card: Memory,
        disk: Disk,
    }

    /// What the PC got: the data, and the status with the bytes unused.
    type Got = (Vec<u8>, u8, u32);

    impl Setup {
        fn new() -> Self {
            Self { pc: Pc::default(), card: Memory::new(), disk: Disk::new(BLOCKS, [b'0'; SERIAL_LEN]) }
        }

        fn run(&mut self, length: u32, direction: Direction, scsi: &[u8]) -> (Result<Outcome, Disconnected>, Got) {
            let command = Command::parse(&wrapper(length, direction, scsi)).unwrap();
            self.pc.to_pc.clear();
            let outcome = block_on(execute(&mut self.disk, &command, &mut self.pc, &mut self.card, &mut [0xEE; PACKET]));
            if outcome.is_err() {
                return (outcome, (Vec::new(), 0xFF, 0));
            }
            let status = self.pc.to_pc.pop().unwrap();
            assert_eq!((status.len(), &status[..8]), (STATUS_LEN, &[b'U', b'S', b'B', b'S', 0x0D, 0xF0, 0xFE, 0xCA][..]));
            let full = self.pc.to_pc.iter().rev().skip(1).all(|p| p.len() == PACKET);
            assert!(full, "a short packet ends the data for the PC");
            (outcome, (self.pc.to_pc.concat(), status[12], u32::from_le_bytes(status[8..12].try_into().unwrap())))
        }

        /// The PC's data for a write, in full packets and a short last one.
        fn send(&mut self, data: &[u8]) {
            self.pc.from_pc = data.chunks(PACKET).map(<[u8]>::to_vec).collect();
        }

        fn sense(&mut self) -> (u8, u8) {
            let (_, (data, ..)) = self.run(18, Direction::In, &[3, 0, 0, 0, 18, 0]);
            (data[2], data[12])
        }
    }

    fn rw(operation: u8, first: u32, count: u16) -> [u8; 10] {
        let (f, n) = (first.to_be_bytes(), count.to_be_bytes());
        [operation, 0, f[0], f[1], f[2], f[3], 0, n[0], n[1], 0]
    }

    const READ: u8 = 0x28;
    const WRITE: u8 = 0x2A;

    #[test]
    fn blocks_come_and_go_whole() {
        let mut s = Setup::new();
        // More than two buffers.
        let (outcome, (data, status, unused)) = s.run(9 * 512, Direction::In, &rw(READ, 250, 9));
        assert_eq!((outcome, status, unused), (Ok(Outcome::Used), 0, 0));
        assert_eq!(data, s.card.data[250 * BLOCK..259 * BLOCK]);

        let new: Vec<u8> = (0..9 * BLOCK).map(|i| (i / 7) as u8).collect();
        s.send(&new);
        let (outcome, got) = s.run(9 * 512, Direction::Out, &rw(WRITE, 291, 9));
        assert_eq!((outcome, got), (Ok(Outcome::Used), (Vec::new(), 0, 0)));
        assert_eq!(s.card.data[291 * BLOCK..], new);
        assert!(!s.card.unsynced, "the card stored it before the PC heard so");
    }

    #[test]
    fn a_failed_write_is_never_acknowledged() {
        for (bad, sync, want) in [
            (Some((5, CardError::Failed)), Ok(()), (3, 0x0C)),
            (None, Err(CardError::Failed), (3, 0x0C)),
            (Some((5, CardError::Gone)), Ok(()), (2, 0x3A)),
            (None, Err(CardError::Gone), (2, 0x3A)),
        ] {
            let mut s = Setup::new();
            (s.card.bad, s.card.sync) = (bad, sync);
            s.send(&[1; 12 * BLOCK]);
            let (outcome, (_, status, unused)) = s.run(12 * 512, Direction::Out, &rw(WRITE, 0, 12));
            assert_eq!(status, 1);
            assert_eq!(unused, if bad.is_some() { 8 * 512 } else { 0 }, "4 blocks reached the card before the bad one");
            assert!(s.pc.from_pc.is_empty(), "the rest of the PC's data is taken");
            assert_eq!(outcome, Ok(if want.0 == 2 { Outcome::CardGone } else { Outcome::Used }));
            assert_eq!(s.sense(), want);
        }
    }

    #[test]
    fn a_failed_read_still_sends_every_byte() {
        let mut s = Setup::new();
        s.card.bad = Some((6, CardError::Failed));
        let (_, (data, status, unused)) = s.run(12 * 512, Direction::In, &rw(READ, 0, 12));
        assert_eq!((data.len(), status, unused), (12 * 512, 1, 8 * 512));
        assert!(data[4 * 512..].iter().all(|&b| b == 0));
        assert_eq!(s.sense(), (3, 0x11));
    }

    #[test]
    fn a_card_thats_gone_stays_gone() {
        let mut s = Setup::new();
        s.card.bad = Some((0, CardError::Gone));
        assert_eq!(s.run(512, Direction::In, &rw(READ, 0, 1)).0, Ok(Outcome::CardGone));
        s.card.bad = None;
        let before = s.card.transfers;
        s.send(&[1; BLOCK]);
        assert_eq!(s.run(512, Direction::Out, &rw(WRITE, 0, 1)).1.1, 1);
        assert_eq!(s.card.transfers, before, "the card isn't touched");
    }

    #[test]
    fn answers_are_padded_to_what_the_pc_expects() {
        let mut s = Setup::new();
        for length in [36, 255, 512, 513, 1536] {
            let (_, (data, status, unused)) = s.run(length, Direction::In, &[0x12, 0, 0, 0, 255, 0]);
            assert_eq!((data.len() as u32, status, unused), (length, 0, length - 36));
            assert_eq!(&data[8..13], b"Kinda");
            assert!(data[36..].iter().all(|&b| b == 0));
        }
        // Fewer blocks than the PC has room for.
        let (_, (data, status, unused)) = s.run(1536, Direction::In, &rw(READ, 7, 1));
        assert_eq!((data.len(), data[511], data[512], status, unused), (1536, 7, 0, 0, 1024));
    }

    #[test]
    fn an_answer_of_no_bytes_sends_nothing_to_a_pc_that_sends() {
        let mut s = Setup::new();
        s.send(&[9; 700]);
        let inquiry = [0x12, 0, 0, 0, 0, 0];
        assert_eq!(s.run(700, Direction::Out, &inquiry), (Ok(Outcome::Served), (Vec::new(), 0, 700)));
        assert!(s.pc.from_pc.is_empty(), "its data is taken");
        assert_eq!(s.run(700, Direction::In, &inquiry).1, (vec![0; 700], 0, 700));
    }

    #[test]
    fn a_refused_command_moves_the_data_anyway() {
        let mut s = Setup::new();
        let (_, (data, status, unused)) = s.run(700, Direction::In, &[0xFF; 16]);
        assert_eq!((data.len(), status, unused), (700, 1, 700));
        s.send(&[9; 3 * BLOCK]);
        let (_, (_, status, unused)) = s.run(3 * 512, Direction::Out, &rw(WRITE, BLOCKS - 1, 3));
        assert_eq!((status, unused, s.pc.from_pc.len(), s.card.transfers), (1, 3 * 512, 0, 0));
        assert_eq!(s.sense(), (5, 0x21));
    }

    #[test]
    fn a_command_that_disagrees_with_its_wrapper_leaves_the_card_alone() {
        for (length, direction, scsi) in [
            (0, Direction::In, rw(READ, 0, 1)),
            (512, Direction::In, rw(READ, 0, 2)),
            (512, Direction::Out, rw(READ, 0, 1)),
            (0, Direction::Out, rw(WRITE, 0, 1)),
            (512, Direction::Out, rw(WRITE, 0, 2)),
            (512, Direction::In, rw(WRITE, 0, 1)),
        ] {
            let mut s = Setup::new();
            s.send(&[1; BLOCK]);
            let (outcome, (data, status, _)) = s.run(length, direction, &scsi);
            assert_eq!((outcome, status, s.card.transfers), (Ok(Outcome::Served), 2, 0), "{length} {direction:?} {scsi:02x?}");
            assert_eq!(data.len() as u32, if direction == Direction::In { length } else { 0 });
        }
    }

    #[test]
    fn data_that_ends_early_isnt_written() {
        let mut s = Setup::new();
        let before = s.card.data.clone();
        s.send(&[1; 2 * BLOCK + 100]);
        let (_, (_, status, unused)) = s.run(4 * 512, Direction::Out, &rw(WRITE, 0, 4));
        assert_eq!((status, unused), (2, 4 * 512));
        assert_eq!(s.card.data, before);
    }

    #[test]
    fn a_connection_lost_midway_ends_the_command() {
        let mut s = Setup::new();
        s.send(&[1; 5 * BLOCK]);
        assert_eq!(s.run(12 * 512, Direction::Out, &rw(WRITE, 0, 12)).0, Err(Disconnected));
    }

    #[test]
    fn verify_reads_the_blocks_and_sends_nothing() {
        let mut s = Setup::new();
        assert_eq!(s.run(0, Direction::Out, &rw(0x2F, 0, 300)).1, (Vec::new(), 0, 0));
        assert_eq!(s.card.transfers, 75);
        s.card.bad = Some((299, CardError::Failed));
        assert_eq!(s.run(0, Direction::Out, &rw(0x2F, 0, 300)).1.1, 1);
    }

    #[test]
    fn eject_waits_for_the_card() {
        let mut s = Setup::new();
        s.card.sync = Err(CardError::Failed);
        let (outcome, (_, status, _)) = s.run(0, Direction::Out, &[0x1B, 0, 0, 0, 2, 0]);
        assert_eq!((outcome, status), (Ok(Outcome::Served), 1));
        s.card.sync = Ok(());
        assert_eq!(s.run(0, Direction::Out, &[0x1B, 0, 0, 0, 0, 0]).0, Ok(Outcome::Stopped));
        assert_eq!(s.run(0, Direction::Out, &[0x1B, 0, 0, 0, 2, 0]).0, Ok(Outcome::Ejected));
        assert_eq!(s.run(0, Direction::In, &[0; 6]).1.1, 1, "no medium after that");
    }

    /// Every command a broken or hostile PC could send, near enough: random
    /// wrappers never panic, and never reach past the card (the memory
    /// card's slices would).
    #[test]
    fn garbage_never_panics() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut s = Setup::new();
        for _ in 0..20_000 {
            let mut scsi = [0; 16];
            scsi.iter_mut().for_each(|b| *b = next() as u8);
            // Often a command that moves blocks, near the card's end.
            if next() % 2 == 0 {
                scsi[..10].copy_from_slice(&rw([READ, WRITE, 0x2F][next() as usize % 3], next() as u32 % 310, next() as u16 % 12));
            }
            let direction = if next() % 2 == 0 { Direction::In } else { Direction::Out };
            let length = next() as u32 % 8000;
            s.send(&vec![3; next() as usize % 8000]);
            let len = 1 + next() as usize % 16;
            let (outcome, (data, ..)) = s.run(length, direction, &scsi[..len]);
            let expected = if direction == Direction::In { length as usize } else { 0 };
            assert!(outcome.is_err() || data.len() == expected, "the PC gets exactly the bytes it asked for");
            if s.disk.plan(&Command::parse(&wrapper(0, Direction::In, &[0; 6])).unwrap()) == Plan::Fail {
                s.disk = Disk::new(BLOCKS, [b'0'; SERIAL_LEN]);
            }
        }
    }
}
