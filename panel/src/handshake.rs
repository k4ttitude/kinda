//! How core 0 hands frames to core 1 during a panel update, and tells it
//! when the update ends.
//!
//! Three flags. Core 0 writes `go`: a frame number, or a stop token at the
//! end of an update. Core 1 answers on `table` (the frame whose `PairTable`
//! it built) and `done` (the frame it finished, or the stop token it
//! obeyed). Frame numbers and stop tokens come from one counter, so no value
//! repeats until it wraps (2^31 updates and frames), and a flag left over
//! from an earlier frame or update can't pass for a new one.
//!
//! Atomics, not Embassy primitives (rule 4.4): those wake the other side
//! through an interrupt, and a frame's handover must land within a few µs of
//! the scan's start. Between updates core 1 sleeps on an Embassy `Signal`
//! (`fw/src/core1.rs`); this type says when it may.

use core::sync::atomic::{AtomicU32, Ordering};

/// Set in stop tokens, clear in frame numbers.
const STOP_BIT: u32 = 1 << 31;

/// Whether `go` asks core 1 to sleep: a stop token, or 0 before any update.
fn is_idle(go: u32) -> bool {
    go == 0 || go & STOP_BIT != 0
}

/// The three flags, shared by both cores.
pub struct Handshake {
    go: AtomicU32,
    table: AtomicU32,
    done: AtomicU32,
}

impl Default for Handshake {
    fn default() -> Self {
        Self::new()
    }
}

impl Handshake {
    #[must_use]
    pub const fn new() -> Self {
        Self { go: AtomicU32::new(0), table: AtomicU32::new(0), done: AtomicU32::new(0) }
    }

    /// Whether core 1 has built the table of `frame`. `Acquire`: the table
    /// it wrote is visible after this says yes.
    pub fn table_ready(&self, frame: u32) -> bool {
        self.table.load(Ordering::Acquire) == frame
    }

    /// Whether core 1 is done with `token` (a frame or a stop). `Acquire`:
    /// everything it wrote for that frame is visible after this says yes.
    pub fn done(&self, token: u32) -> bool {
        self.done.load(Ordering::Acquire) == token
    }
}

/// Core 0's side: numbers frames and stops.
pub struct Leader {
    last: u32,
}

impl Default for Leader {
    fn default() -> Self {
        Self::new()
    }
}

impl Leader {
    #[must_use]
    pub const fn new() -> Self {
        Self { last: 0 }
    }

    /// The next number: never 0, never with `STOP_BIT`.
    fn next(&mut self) -> u32 {
        self.last = match self.last.wrapping_add(1) & !STOP_BIT {
            0 => 1,
            n => n,
        };
        self.last
    }

    /// Hands core 1 a new frame and returns its number. Whatever core 1
    /// needs for it must be written before this (`Release`).
    pub fn start_frame(&mut self, flags: &Handshake) -> u32 {
        let frame = self.next();
        flags.go.store(frame, Ordering::Release);
        frame
    }

    /// Ends the update and returns the token core 1 answers on `done` once
    /// it goes back to sleep. Call it only once the last frame is done.
    pub fn stop(&mut self, flags: &Handshake) -> u32 {
        let token = self.next() | STOP_BIT;
        flags.go.store(token, Ordering::Release);
        token
    }
}

/// What core 1 does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Help with this frame, then call `Follower::frame_done`.
    Frame(u32),
    /// An update runs and the last frame is done: spin and ask again.
    Wait,
    /// No update runs: sleep until the next wake.
    Sleep,
}

/// Core 1's side. It keeps the last `go` it answered across sleeps, so a
/// wake with no new update (a stale wake signal, or an update that ran no
/// frame and was already answered) goes straight back to sleep.
pub struct Follower {
    seen: u32,
}

impl Default for Follower {
    fn default() -> Self {
        Self::new()
    }
}

impl Follower {
    #[must_use]
    pub const fn new() -> Self {
        Self { seen: 0 }
    }

    /// Reads `go` (`Acquire`, so the frame's work is visible) and says what
    /// to do. A new stop token is answered here.
    pub fn poll(&mut self, flags: &Handshake) -> Step {
        let go = flags.go.load(Ordering::Acquire);
        if go != self.seen {
            self.seen = go;
            if is_idle(go) {
                flags.done.store(go, Ordering::Release);
                return Step::Sleep;
            }
            return Step::Frame(go);
        }
        if is_idle(go) { Step::Sleep } else { Step::Wait }
    }

    /// The table of `frame` is built (`Release`).
    pub fn table_built(&self, flags: &Handshake, frame: u32) {
        flags.table.store(frame, Ordering::Release);
    }

    /// Core 1 is done with `frame` (`Release`).
    pub fn frame_done(&self, flags: &Handshake, frame: u32) {
        flags.done.store(frame, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
