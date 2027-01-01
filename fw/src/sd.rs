//! The SD card on the SDMMC host, slot 0 (CLK GPIO24, CMD GPIO25, D0–D3
//! GPIO20–23), 4-bit. esp-hal's driver at the pinned commit sends commands
//! and moves blocks but has no card init, so this file runs the SD init
//! sequence (CMD0, CMD8, ACMD41, CMD2, CMD3, CMD9, CMD7, ACMD6) and reads and
//! writes 512-byte blocks.
//!
//! The DMA can't be trusted with PSRAM on the S31 yet (`psram_dma` is a
//! placeholder in esp-hal's metadata), so transfers go through a bounce
//! buffer in internal SRAM.

use kinda_usb::watch::Probe;

use core::{
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, Ordering},
};

use esp_hal::{
    Blocking,
    delay::Delay,
    dma::aligned::DmaAlignedMut,
    sdmmc::{BlockingError, BusWidth, CommandFlags, Error, ResponseLen, Slot},
    time::{Duration, Instant},
};

pub const BLOCK: usize = 512;
/// Blocks per transfer through the bounce buffer: 16 KiB of internal SRAM, in
/// the 64 KiB the bootloader leaves. It was 32 KiB among the other statics
/// until Wi-Fi, whose own statics take 34 KiB, would have left the main stack
/// half its size. 16 MB then read in 1,926 ms instead of 1,778, 8% slower
/// (device, 2027-01-01). Opening a book spent
/// 9.5 of 1,440 ms reading, so that's under 1 ms.
pub const BOUNCE_BLOCKS: usize = 32;
/// The bounce buffer's size.
pub const BOUNCE_BYTES: usize = BOUNCE_BLOCKS * BLOCK;

/// The bounce buffer: 64-byte aligned, for cache-line maintenance.
#[repr(C, align(64))]
pub struct Bounce(pub [u8; BOUNCE_BYTES]);

/// The bounce buffer, zeroed. Call it once.
pub fn take_bounce() -> &'static mut Bounce {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    #[esp_hal::ram(reclaimed)]
    static mut BOUNCE: MaybeUninit<Bounce> = MaybeUninit::uninit();
    let taken = TAKEN.swap(true, Ordering::Relaxed);
    assert!(!taken, "the bounce buffer is taken once, at boot");
    let bounce = (&raw mut BOUNCE).cast::<Bounce>();
    // SAFETY: the swap above lets one caller through, ever, so this is the
    // only reference. Zeroed in place (not built on the stack), and a byte
    // array is valid as all zeros.
    unsafe {
        bounce.write_bytes(0, 1);
        &mut *bounce
    }
}

/// Clock while the card is identified (the spec's limit is 400 kHz).
const INIT_HZ: u32 = 400_000;
/// Clock for transfers: default speed, the most every card supports.
const DATA_HZ: u32 = 25_000_000;
/// Between tries to identify a card that may still be powering up.
const RETRY_MS: u32 = 10;
/// A failed look for a card that takes longer than this came from a card, not
/// from an empty slot, which takes 1.5 ms (measured with a simulated one).
const SLOW_PROBE: Duration = Duration::from_millis(20);
/// Between two tries to reach a mounted card that didn't answer.
const ASK_AGAIN_MS: u32 = 5;
/// How long a card may stay busy in ACMD41 (the spec allows 1 s).
const INIT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy)]
pub enum SdError {
    /// The card didn't answer: none inserted, or not an SD card.
    NoCard,
    /// The card stayed busy past `INIT_TIMEOUT`.
    InitTimeout,
    /// A command or transfer failed.
    Bus(Error),
    /// The engine was held elsewhere (shouldn't happen: one slot, blocking).
    Busy,
    /// Another card is in the slot than the one `Card::init` found.
    Swapped,
    /// A mounted card stopped answering (`Card::guard`).
    Lost,
}

impl SdError {
    /// Whether it took a long wait to find out.
    pub fn is_slow(&self) -> bool {
        matches!(self, SdError::InitTimeout | SdError::Bus(Error::Timeout))
    }
}

impl From<BlockingError> for SdError {
    fn from(e: BlockingError) -> Self {
        match e {
            BlockingError::Busy => SdError::Busy,
            BlockingError::Op(Error::ResponseTimeout | Error::NoCard) => SdError::NoCard,
            BlockingError::Op(e) => SdError::Bus(e),
            _ => SdError::Busy,
        }
    }
}

/// The card slot, and the card in it once `init` found one.
pub struct Card<'d> {
    slot: Slot<'d, 0, Blocking>,
    /// The card `init` found; before that, nothing real.
    id: Identity,
    /// `recover` found another card. Nothing of the first one's files may
    /// be written to it.
    swapped: bool,
    /// Kinda has a filesystem mounted from this card, see `guard`.
    guarded: bool,
    /// The card stopped answering while guarded. Every transfer fails from
    /// then on, until `init`.
    lost: bool,
    bounce: &'static mut Bounce,
}

/// What identifying a card tells about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Identity {
    /// SDHC and SDXC cards address blocks; old SDSC cards address bytes.
    block_addressed: bool,
    /// The card's relative address. A new one each time it's identified.
    rca: u32,
    /// The card's id register, which no other card has.
    cid: [u32; 4],
    /// The card's size in blocks, if its CSD register gave one.
    blocks: Option<u32>,
}

const NO_FLAGS: CommandFlags = CommandFlags { wait_complete: false, stop_abort: false, busy: false };

/// R1 status bits that mean the command failed (out of range, address,
/// block length, erase, write protect, lock, CRC, illegal command, card
/// ECC, controller, general error).
const R1_ERRORS: u32 = 0xFDF9_8008;
/// R1 READY_FOR_DATA, and the current state field.
const R1_READY: u32 = 1 << 8;
const R1_STATE_SHIFT: u32 = 9;
/// The transfer state, where a card takes data commands.
const STATE_TRAN: u32 = 4;
/// How long a card may take to finish programming a write. The spec allows
/// 250 ms (SDHC) and 500 ms (SDXC); esp-hal's own wait counts loop turns.
const PROGRAM_TIMEOUT: Duration = Duration::from_millis(500);

/// Identifies the card in `slot` and switches it to 4-bit transfers.
fn identify(slot: &mut Slot<'_, 0, Blocking>) -> Result<Identity, SdError> {
    slot.set_bus_low_level(BusWidth::Bit1, INIT_HZ).map_err(SdError::Bus)?;
    slot.send_init_sequence()?;
    // CMD0: go idle.
    slot.command_blocking(0, 0, ResponseLen::None, false, NO_FLAGS)?;
    #[cfg(feature = "remote")]
    if crate::remote::card_is_out() {
        return Err(SdError::NoCard);
    }
    // CMD8: interface condition, 2.7–3.6 V, check pattern 0xAA. Version 1
    // cards don't answer it.
    let v2 = match slot.command_blocking(8, 0x1AA, ResponseLen::Short, true, NO_FLAGS) {
        Ok(r) => r[0] & 0xFFF == 0x1AA,
        Err(BlockingError::Op(Error::ResponseTimeout)) => false,
        Err(e) => return Err(e.into()),
    };
    // ACMD41 until the card is ready; HCS asks for block addressing.
    let hcs = if v2 { 1 << 30 } else { 0 };
    let started = Instant::now();
    let ocr = loop {
        slot.command_blocking(55, 0, ResponseLen::Short, true, NO_FLAGS)?;
        // R3 has no CRC.
        let r = slot.command_blocking(41, hcs | 0x00FF_8000, ResponseLen::Short, false, NO_FLAGS)?;
        if r[0] & (1 << 31) != 0 {
            break r[0];
        }
        if started.elapsed() > INIT_TIMEOUT {
            return Err(SdError::InitTimeout);
        }
    };
    let block_addressed = ocr & (1 << 30) != 0;
    // CMD2: card id, CMD3: the card's relative address.
    let cid = slot.command_blocking(2, 0, ResponseLen::Long, true, NO_FLAGS)?;
    let rca = slot.command_blocking(3, 0, ResponseLen::Short, true, NO_FLAGS)?[0] >> 16;
    // CMD9: the CSD register, for the size. Only the USB drive needs it, so
    // a card that doesn't answer still works for everything else.
    let blocks = match slot.command_blocking(9, rca << 16, ResponseLen::Long, true, NO_FLAGS) {
        // The controller gives the response's lowest word first.
        Ok([w0, w1, w2, w3]) => kinda_usb::csd::blocks([w3, w2, w1, w0]),
        Err(e) => {
            log::warn!("sd: reading the card's size failed ({:?})", SdError::from(e));
            None
        }
    };
    // CMD7: select it (R1b: wait while busy).
    let busy = CommandFlags { busy: true, ..NO_FLAGS };
    slot.command_blocking(7, rca << 16, ResponseLen::Short, true, busy)?;
    // ACMD6: 4-bit bus.
    slot.command_blocking(55, rca << 16, ResponseLen::Short, true, NO_FLAGS)?;
    slot.command_blocking(6, 2, ResponseLen::Short, true, NO_FLAGS)?;
    slot.set_bus_low_level(BusWidth::Bit4, DATA_HZ).map_err(SdError::Bus)?;
    if !block_addressed {
        // CMD16: 512-byte blocks on byte-addressed cards.
        slot.command_blocking(16, BLOCK as u32, ResponseLen::Short, true, NO_FLAGS)?;
    }
    log::info!("sd: card ready, {} addressing, v{}, {blocks:?} blocks", if block_addressed { "block" } else { "byte" }, if v2 { 2 } else { 1 });
    Ok(Identity { block_addressed, rca, cid, blocks })
}

/// The card's status in its answer to the stop command (CMD12) that ended the
/// last transfer. The controller keeps it in its second response register,
/// which esp-hal doesn't return.
fn stop_status() -> u32 {
    // SAFETY: only reads a register that reading doesn't change.
    unsafe { &*esp32s31::SDHOST::ptr() }.resp1().read().bits()
}

impl<'d> Card<'d> {
    /// The slot with no card found in it yet: `init` looks for one.
    pub fn new(slot: Slot<'d, 0, Blocking>, bounce: &'static mut Bounce) -> Self {
        Self { slot, id: Identity::default(), swapped: false, guarded: false, lost: false, bounce }
    }

    /// Identifies the card in the slot, whichever it is now, and switches it
    /// to 4-bit transfers at 25 MHz.
    /// A try that began before `settled` (the card may still have been
    /// powering up) is repeated if it fails, so with no card this blocks
    /// until then, 300 ms after the rails came up.
    pub fn init(&mut self, settled: impl Fn() -> bool) -> Result<(), SdError> {
        self.id = loop {
            let last_try = settled();
            match identify(&mut self.slot) {
                Ok(id) => break id,
                Err(e) if last_try => return Err(e),
                Err(e) => {
                    log::info!("sd: not ready ({e:?}), trying again");
                    Delay::new().delay_millis(RETRY_MS);
                }
            }
        };
        (self.swapped, self.guarded, self.lost) = (false, false, false);
        Ok(())
    }

    /// From here to the next `init`, a card that lost its state (it had no
    /// power for a moment) is refused, also when it's the same one: it may
    /// have been changed elsewhere, and what Kinda remembers of its folders
    /// would then be wrong. Without this such a card is identified again and
    /// goes on, which is right for the USB drive: Kinda remembers nothing
    /// of its files, and the card was gone for less than 2 s.
    pub fn guard(&mut self) {
        self.guarded = true;
    }

    /// Refuses every transfer until the next `init`.
    pub fn refuse(&mut self) {
        (self.guarded, self.lost) = (true, true);
    }

    /// Whether the card stopped answering since `guard`.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// The card's id register, which no other card has.
    pub fn cid(&self) -> [u32; 4] {
        self.id.cid
    }

    /// The card's size in blocks, if it gave one.
    pub fn blocks(&self) -> Option<u32> {
        self.id.blocks
    }

    /// Makes the card forget its state, as without power, if the remote
    /// control asked for that: CMD0 puts it back to idle.
    #[cfg(feature = "remote")]
    fn simulate(&mut self) {
        if crate::remote::take_card_reset() {
            let sent = self.slot.command_blocking(0, 0, ResponseLen::None, false, NO_FLAGS);
            log::info!("remote: the card was reset ({sent:?})");
        }
    }

    fn address(&self, lba: u32) -> u32 {
        if self.id.block_addressed { lba } else { lba.saturating_mul(BLOCK as u32) }
    }

    /// CMD13: the card's status (R1).
    fn status(&mut self) -> Result<u32, SdError> {
        #[cfg(feature = "remote")]
        self.simulate();
        Ok(self.slot.command_blocking(13, self.id.rca << 16, ResponseLen::Short, true, NO_FLAGS)?[0])
    }

    /// Whether the card answers: one status request (CMD13), 30 to 70 µs. Only
    /// between transfers. A card that was out doesn't answer: it forgot the
    /// address this asks.
    pub fn answers(&mut self) -> bool {
        !self.lost && self.status().is_ok()
    }

    /// Whether another card than the one `init` found is in the slot now.
    pub fn swapped(&self) -> bool {
        self.swapped
    }

    /// Whether the same card can be identified again after it stopped
    /// answering. Blocks for about a millisecond if the slot is empty, up to
    /// 2 s if a card is in that stays busy.
    pub fn find_again(&mut self) -> bool {
        self.recover();
        !self.swapped && self.answers()
    }

    /// Tries once to identify a card in the slot. Blocks for about a
    /// millisecond if it's empty, up to 1.5 s while a card starts.
    pub fn probe(&mut self) -> Probe {
        let started = Instant::now();
        match self.init(|| true) {
            Ok(()) => Probe::Card,
            // Whatever the error: what counts is how long it blocked. A quick
            // one may come from the open lines of an empty slot, or from a
            // card on its way in.
            Err(_) if started.elapsed() > SLOW_PROBE => Probe::Broken,
            Err(_) => Probe::Empty,
        }
    }

    /// Waits until the card has finished programming and takes commands
    /// again, timed by the clock.
    pub fn wait_ready(&mut self) -> Result<(), SdError> {
        self.wait_status().map(|_| ())
    }

    /// `wait_ready`, and an error if the card says that something failed
    /// since the last command: a block it couldn't store, for one.
    pub fn wait_stored(&mut self) -> Result<(), SdError> {
        if self.swapped {
            return Err(SdError::Swapped);
        }
        if self.lost {
            return Err(SdError::Lost);
        }
        match self.wait_status()? & R1_ERRORS {
            0 => Ok(()),
            errors => {
                log::warn!("sd: card status {errors:#010x} after a write");
                Err(SdError::Bus(Error::ResponseError))
            }
        }
    }

    /// Waits as `wait_ready` says. Returns every status bit seen meanwhile:
    /// reading the status clears its error bits.
    fn wait_status(&mut self) -> Result<u32, SdError> {
        let started = Instant::now();
        let mut seen = 0;
        loop {
            let status = self.status();
            if let Ok(r) = status {
                seen |= r;
            }
            match status {
                Ok(r) if r & R1_READY != 0 && (r >> R1_STATE_SHIFT) & 0xF == STATE_TRAN => return Ok(seen),
                Ok(_) | Err(SdError::Bus(_)) if started.elapsed() < PROGRAM_TIMEOUT => {}
                Ok(_) => return Err(SdError::Bus(Error::Timeout)),
                Err(e) => return Err(e),
            }
        }
    }

    /// After a failed transfer: stop it (CMD12), wait for the transfer
    /// state; if the card doesn't answer as it should (pulled and put back,
    /// reset by a glitch), identify it again. If that finds another card,
    /// `swapped` is set, until the first one is back.
    fn recover(&mut self) {
        let stop = CommandFlags { stop_abort: true, busy: true, ..NO_FLAGS };
        #[expect(clippy::let_underscore_must_use, reason = "CMD12 fails when no transfer is open; wait_ready below decides")]
        let _ = self.slot.command_blocking(12, 0, ResponseLen::Short, false, stop);
        if !self.swapped && self.wait_ready().is_ok() {
            return;
        }
        if self.guarded {
            // Once more: one missed answer isn't a pull. A card that had no
            // power doesn't answer this address however often it's asked.
            Delay::new().delay_millis(ASK_AGAIN_MS);
            if self.wait_ready().is_ok() {
                return;
            }
            log::warn!("sd: the mounted card stopped answering");
            self.lost = true;
            return;
        }
        match identify(&mut self.slot) {
            Ok(id) if id.cid == self.id.cid => {
                self.id = id;
                self.swapped = false;
            }
            Ok(_) => {
                log::warn!("sd: another card is in the slot");
                self.swapped = true;
            }
            Err(e) => log::warn!("sd: card lost ({e:?})"),
        }
    }

    /// Runs one block transfer, and once more after recovering if it fails.
    fn transfer(&mut self, write: bool, lba: u32, blocks: usize) -> Result<(), SdError> {
        #[cfg(feature = "remote")]
        self.simulate();
        if self.swapped {
            self.recover();
        }
        let mut attempt = 0;
        loop {
            if self.swapped {
                return Err(SdError::Swapped);
            }
            if self.lost {
                return Err(SdError::Lost);
            }
            let arg = self.address(lba);
            let len = blocks * BLOCK;
            let buf = &mut self.bounce.0[..len];
            let dma = DmaAlignedMut::new(buf).map_err(|_| SdError::Bus(Error::BufferNotDmaCapable))?;
            let result = if write {
                let cmd = if blocks == 1 { 24 } else { 25 };
                self.slot.write_blocks_blocking(cmd, arg, dma, BLOCK as u16, blocks as u32)
            } else {
                let cmd = if blocks == 1 { 17 } else { 18 };
                self.slot.read_blocks_blocking(cmd, arg, dma, BLOCK as u16, blocks as u32)
            };
            // For more than one block the controller stops the transfer
            // itself, and only the card's answer to that tells of blocks it
            // couldn't store so far. Not for reads: a card may report the
            // end of the card when its last block is read.
            let result = result.map(|r| if write && blocks > 1 { r[0] | stop_status() } else { r[0] });
            let result = match result {
                Ok(r) if r & R1_ERRORS != 0 => {
                    log::warn!("sd: card status {r:#010x} at block {lba}");
                    Err(SdError::Bus(Error::ResponseError))
                }
                Ok(_) => Ok(()),
                Err(e) => Err(SdError::from(e)),
            };
            match result {
                Ok(()) => return Ok(()),
                Err(e) if attempt == 0 => {
                    log::warn!("sd: {} of {blocks} blocks at {lba} failed ({e:?}), retrying", if write { "write" } else { "read" });
                    attempt += 1;
                    self.recover();
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The bounce buffer, for `read_bounce` and `store_bounce`.
    pub fn bounce(&mut self) -> &mut [u8] {
        &mut self.bounce.0
    }

    /// Reads up to `BOUNCE_BLOCKS` blocks from `lba` into the bounce buffer.
    pub fn read_bounce(&mut self, lba: u32, blocks: usize) -> Result<(), SdError> {
        self.transfer(false, lba, blocks)
    }

    /// Writes up to `BOUNCE_BLOCKS` blocks from the bounce buffer at `lba`,
    /// and returns once the card has stored them. A card reports a block it
    /// couldn't store only on a later command, so this asks while the data
    /// is still here, and writes it once more if it has to.
    pub fn store_bounce(&mut self, lba: u32, blocks: usize) -> Result<(), SdError> {
        kinda_usb::store::store(self, |card| card.transfer(true, lba, blocks), Self::wait_stored, |e| matches!(e, SdError::Bus(_)))
    }

    /// Reads whole blocks from `lba` into `out` (a multiple of 512 bytes).
    pub fn read(&mut self, mut lba: u32, out: &mut [u8]) -> Result<(), SdError> {
        for chunk in out.chunks_mut(BOUNCE_BYTES) {
            let blocks = chunk.len() / BLOCK;
            self.transfer(false, lba, blocks)?;
            chunk.copy_from_slice(&self.bounce.0[..chunk.len()]);
            lba += blocks as u32;
        }
        Ok(())
    }

    /// Writes whole blocks from `data` (a multiple of 512 bytes) at `lba`,
    /// and returns once the card has stored them.
    pub fn write(&mut self, mut lba: u32, data: &[u8]) -> Result<(), SdError> {
        for chunk in data.chunks(BOUNCE_BYTES) {
            let blocks = chunk.len() / BLOCK;
            self.bounce.0[..chunk.len()].copy_from_slice(chunk);
            self.store_bounce(lba, blocks)?;
            lba += blocks as u32;
        }
        Ok(())
    }
}
