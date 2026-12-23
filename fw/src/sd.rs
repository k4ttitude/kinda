//! The SD card on the SDMMC host, slot 0 (CLK GPIO24, CMD GPIO25, D0–D3
//! GPIO20–23), 4-bit. esp-hal's driver at the pinned commit sends commands
//! and moves blocks but has no card init, so this file runs the SD init
//! sequence (CMD0, CMD8, ACMD41, CMD2, CMD3, CMD7, ACMD6) and reads and
//! writes 512-byte blocks.
//!
//! The DMA can't be trusted with PSRAM on the S31 yet (`psram_dma` is a
//! placeholder in esp-hal's metadata), so transfers go through a bounce
//! buffer in internal SRAM.

use esp_hal::{
    Blocking,
    delay::Delay,
    dma::aligned::DmaAlignedMut,
    sdmmc::{BlockingError, BusWidth, CommandFlags, Error, ResponseLen, Slot},
    time::{Duration, Instant},
};

pub const BLOCK: usize = 512;
/// Blocks per transfer through the bounce buffer: 32 KiB of internal SRAM.
pub const BOUNCE_BLOCKS: usize = 64;

/// The bounce buffer: 64-byte aligned, for cache-line maintenance.
#[repr(C, align(64))]
pub struct Bounce(pub [u8; BOUNCE_BLOCKS * BLOCK]);

/// Clock while the card is identified (the spec's limit is 400 kHz).
const INIT_HZ: u32 = 400_000;
/// Clock for transfers: default speed, the most every card supports.
const DATA_HZ: u32 = 25_000_000;
/// Between tries to identify a card that may still be powering up.
const RETRY_MS: u32 = 10;
/// How long a card may stay busy in ACMD41 (the spec allows 1 s).
const INIT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy)]
pub enum SdError {
    /// The card didn't answer: none inserted, or not an SD card.
    NoCard,
    /// The card stayed busy past `INIT_TIMEOUT`.
    InitTimeout,
    /// A command or transfer failed.
    Bus(#[expect(dead_code, reason = "shown in logs through Debug")] Error),
    /// The engine was held elsewhere (shouldn't happen: one slot, blocking).
    Busy,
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

/// An initialized card.
pub struct Card<'d> {
    slot: Slot<'d, 0, Blocking>,
    /// SDHC and SDXC cards address blocks; old SDSC cards address bytes.
    block_addressed: bool,
    rca: u32,
    bounce: &'static mut Bounce,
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
/// Returns whether it addresses blocks, and its relative address.
fn identify(slot: &mut Slot<'_, 0, Blocking>) -> Result<(bool, u32), SdError> {
    slot.set_bus_low_level(BusWidth::Bit1, INIT_HZ).map_err(SdError::Bus)?;
    slot.send_init_sequence()?;
    // CMD0: go idle.
    slot.command_blocking(0, 0, ResponseLen::None, false, NO_FLAGS)?;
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
    // CMD2: card id (not used), CMD3: the card's relative address.
    slot.command_blocking(2, 0, ResponseLen::Long, true, NO_FLAGS)?;
    let rca = slot.command_blocking(3, 0, ResponseLen::Short, true, NO_FLAGS)?[0] >> 16;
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
    log::info!("sd: card ready, {} addressing, v{}", if block_addressed { "block" } else { "byte" }, if v2 { 2 } else { 1 });
    Ok((block_addressed, rca))
}

impl<'d> Card<'d> {
    /// Identifies the card and switches it to 4-bit transfers at 25 MHz.
    /// A try that began before `settled` (the card may still have been
    /// powering up) is repeated if it fails, so with no card this blocks
    /// until then, 300 ms after the rails came up.
    pub fn init(mut slot: Slot<'d, 0, Blocking>, bounce: &'static mut Bounce, settled: impl Fn() -> bool) -> Result<Self, SdError> {
        let (block_addressed, rca) = loop {
            let last_try = settled();
            match identify(&mut slot) {
                Ok(card) => break card,
                Err(e) if last_try => return Err(e),
                Err(e) => {
                    log::info!("sd: not ready ({e:?}), trying again");
                    Delay::new().delay_millis(RETRY_MS);
                }
            }
        };
        Ok(Self { slot, block_addressed, rca, bounce })
    }

    fn address(&self, lba: u32) -> u32 {
        if self.block_addressed { lba } else { lba.saturating_mul(BLOCK as u32) }
    }

    /// CMD13: the card's status (R1).
    fn status(&mut self) -> Result<u32, SdError> {
        Ok(self.slot.command_blocking(13, self.rca << 16, ResponseLen::Short, true, NO_FLAGS)?[0])
    }

    /// Waits until the card has finished programming and takes commands
    /// again, timed by the clock.
    pub fn wait_ready(&mut self) -> Result<(), SdError> {
        let started = Instant::now();
        loop {
            match self.status() {
                Ok(r) if r & R1_READY != 0 && (r >> R1_STATE_SHIFT) & 0xF == STATE_TRAN => return Ok(()),
                Ok(_) | Err(SdError::Bus(_)) if started.elapsed() < PROGRAM_TIMEOUT => {}
                Ok(_) => return Err(SdError::Bus(Error::Timeout)),
                Err(e) => return Err(e),
            }
        }
    }

    /// After a failed transfer: stop it (CMD12), wait for the transfer
    /// state; if the card doesn't answer as it should (pulled and put back,
    /// reset by a glitch), identify it again.
    fn recover(&mut self) {
        let stop = CommandFlags { stop_abort: true, busy: true, ..NO_FLAGS };
        #[expect(clippy::let_underscore_must_use, reason = "CMD12 fails when no transfer is open; wait_ready below decides")]
        let _ = self.slot.command_blocking(12, 0, ResponseLen::Short, false, stop);
        if self.wait_ready().is_ok() {
            return;
        }
        match identify(&mut self.slot) {
            Ok((block_addressed, rca)) => {
                self.block_addressed = block_addressed;
                self.rca = rca;
            }
            Err(e) => log::warn!("sd: card lost ({e:?})"),
        }
    }

    /// Runs one block transfer, and once more after recovering if it fails.
    fn transfer(&mut self, write: bool, lba: u32, blocks: usize) -> Result<(), SdError> {
        let mut attempt = 0;
        loop {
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
            let result = match result {
                Ok(r) if r[0] & R1_ERRORS != 0 => {
                    log::warn!("sd: card status {:#010x} at block {lba}", r[0]);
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

    /// Reads whole blocks from `lba` into `out` (a multiple of 512 bytes).
    pub fn read(&mut self, mut lba: u32, out: &mut [u8]) -> Result<(), SdError> {
        for chunk in out.chunks_mut(BOUNCE_BLOCKS * BLOCK) {
            let blocks = chunk.len() / BLOCK;
            self.transfer(false, lba, blocks)?;
            chunk.copy_from_slice(&self.bounce.0[..chunk.len()]);
            lba += blocks as u32;
        }
        Ok(())
    }

    /// Writes whole blocks from `data` (a multiple of 512 bytes) at `lba`.
    pub fn write(&mut self, mut lba: u32, data: &[u8]) -> Result<(), SdError> {
        for chunk in data.chunks(BOUNCE_BLOCKS * BLOCK) {
            let blocks = chunk.len() / BLOCK;
            self.bounce.0[..chunk.len()].copy_from_slice(chunk);
            self.transfer(true, lba, blocks)?;
            lba += blocks as u32;
        }
        Ok(())
    }
}
