//! How core 0 hands frames to core 1 during a panel update, and tells it
//! when the update ends.
//!
//! Core 0 writes `update` (the number of the update it wakes core 1 for)
//! and `go`: a frame number, or the update's stop token at its end. Core 1
//! answers on `awake` (the update it woke for), `table` (the frame whose
//! `PairTable` it built) and `done` (the frame it finished, or the stop
//! token it obeyed). Update and frame numbers come from one counter, so no
//! value repeats until it wraps (2^31 updates and frames), and a flag left
//! over from an earlier frame or update can't pass for a new one.
//!
//! Core 0 hands core 1 frames only once core 1 has said it's awake for this
//! update. If it hasn't, core 0 builds every frame of the update alone, and
//! core 1, whenever it wakes, finds the update over or waits for its stop:
//! a core 1 that never wakes costs speed, never a stuck update.
//!
//! Atomics, not Embassy primitives (rule 4.4): those wake the other side
//! through an interrupt, and a frame's handover must land within a few µs of
//! the scan's start. Between updates core 1 sleeps on an Embassy `Signal`
//! (`fw/src/core1.rs`); this type says when it may.

use core::sync::atomic::{AtomicU32, Ordering};

/// Set in stop tokens, clear in frame numbers.
const STOP_BIT: u32 = 1 << 31;

/// Whether `go` holds no frame: a stop token, or 0 before any update.
fn is_idle(go: u32) -> bool {
    go == 0 || go & STOP_BIT != 0
}

/// The flags, shared by both cores.
pub struct Handshake {
    update: AtomicU32,
    awake: AtomicU32,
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
        Self { update: AtomicU32::new(0), awake: AtomicU32::new(0), go: AtomicU32::new(0), table: AtomicU32::new(0), done: AtomicU32::new(0) }
    }

    /// Whether core 1 has woken for `update` and will serve its frames.
    pub fn awake(&self, update: u32) -> bool {
        self.awake.load(Ordering::Acquire) == update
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

    /// Starts an update and returns its number: write it before waking
    /// core 1, which answers `Handshake::awake` with it.
    pub fn begin_update(&mut self, flags: &Handshake) -> u32 {
        let update = self.next();
        flags.update.store(update, Ordering::Release);
        update
    }

    /// Hands core 1 a new frame and returns its number. Only once core 1
    /// is awake for this update. Whatever core 1 needs for it must be
    /// written before this (`Release`).
    pub fn start_frame(&mut self, flags: &Handshake) -> u32 {
        let frame = self.next();
        flags.go.store(frame, Ordering::Release);
        frame
    }

    /// Ends `update` and returns the token core 1 answers on `done` once it
    /// goes back to sleep. Call it only once the last frame is done.
    pub fn stop(&mut self, flags: &Handshake, update: u32) -> u32 {
        let token = update | STOP_BIT;
        flags.go.store(token, Ordering::Release);
        token
    }
}

/// What core 1 does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Help with this frame, then call `Follower::frame_done`.
    Frame(u32),
    /// The update runs and no new frame is out: spin and ask again.
    Wait,
    /// The update core 1 woke for is over: sleep until the next wake.
    Sleep,
}

/// Core 1's side, kept across sleeps.
pub struct Follower {
    /// The update core 1 last woke for.
    update: u32,
    /// The last frame it served.
    served: u32,
}

impl Default for Follower {
    fn default() -> Self {
        Self::new()
    }
}

impl Follower {
    #[must_use]
    pub const fn new() -> Self {
        Self { update: 0, served: 0 }
    }

    /// Core 1 has woken: it joins the latest update and says so. A wake for
    /// an update that's already over finds its stop at the next `poll`.
    pub fn woke(&mut self, flags: &Handshake) {
        self.update = flags.update.load(Ordering::Acquire);
        flags.awake.store(self.update, Ordering::Release);
    }

    /// Reads `go` (`Acquire`, so the frame's work is visible) and says what
    /// to do. The stop of the update it woke for is answered here. Another
    /// stop means wait, after joining a newer update if one has begun.
    pub fn poll(&mut self, flags: &Handshake) -> Step {
        let go = flags.go.load(Ordering::Acquire);
        if go == self.update | STOP_BIT {
            flags.done.store(go, Ordering::Release);
            return Step::Sleep;
        }
        if is_idle(go) {
            // A newer update began while core 1 waited for this one's stop
            // (it ran no frame, and core 0 didn't wait): join it instead of
            // waiting for a stop that has already passed.
            let latest = flags.update.load(Ordering::Acquire);
            if latest != self.update {
                self.update = latest;
                flags.awake.store(latest, Ordering::Release);
            }
            return Step::Wait;
        }
        if go == self.served {
            return Step::Wait;
        }
        self.served = go;
        Step::Frame(go)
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
