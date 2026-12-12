//! The second core, as a helper for panel frames. During a panel update it
//! builds each phase's `PairTable`, then takes frame rows from the same
//! queue as core 0 (about half of them), so a phase can run at the vendor's
//! 12 ms (see `kinda_panel::schedule`). Between updates it sleeps.
//!
//! One core can't: on the densest Dune page (32,240 driven chunks) the
//! rows of a frame take 16.3 ms and the table 1.08 ms (device log,
//! 2026-12-12), and the 2026-12-08 prototype built a frame 1.93 times
//! faster on two cores.
//!
//! How the cores hand over work: `kinda_panel::handshake` (host-tested),
//! on atomics during an update while core 1 spins, because Embassy
//! primitives wake through an interrupt and a frame's handover has to land
//! within a few µs of the scan's start (an exception to rule 4.4). Between
//! updates core 1 waits on the Embassy `Signal` `WAKE`, so its executor
//! idles in `wfi` and costs no battery.
//!
//! Nothing here allocates: core 1 never takes the heap's lock, which would
//! stall core 0 (esp-alloc's lock is shared).

use core::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use esp_hal::{
    peripherals::CPU_CTRL,
    system::Stack,
    time::{Duration, Instant},
};
use kinda_panel::{
    GATE_ROWS,
    handshake::{Follower, Handshake, Leader, Step},
    image::{Active, Gray, PairTable, Skip},
    schedule::Cores,
    waveform::Phase,
};
use static_cell::ConstStaticCell;

use crate::epd::RowWriter;

/// Core 1's stack: 8 KB of internal RAM (.bss). Its loop holds a few words;
/// `PairTable::build` keeps a 256-byte code table on it.
const STACK_BYTES: usize = 8192;

/// How long core 0 waits for a core 1 that said it's awake for this update
/// before it gives up. Core 1 answers in µs once awake; a frame takes about
/// 12 ms. Past this, core 1 stopped mid-update: the panic turns the gate
/// driver off and restarts, and the next boot falls back to one core if
/// core 1 doesn't wake.
const TIMEOUT: Duration = Duration::from_millis(100);

/// How long core 0 waits at an update's first frame for core 1 to say it's
/// awake. Core 1 is woken before the rails come up (some ms earlier); past
/// this, the update runs on core 0 alone.
const WAKE_WAIT: Duration = Duration::from_millis(5);

/// Set by core 1 once its helper task runs, for the log: it tells a core 1
/// that never started from one that never wakes.
static UP: AtomicBool = AtomicBool::new(false);
/// Core 1 logs its first wake once.
static WOKEN_ONCE: AtomicBool = AtomicBool::new(false);

/// Core 0 to core 1: an update starts, stay awake until its stop token.
static WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The frame and stop flags (see `kinda_panel::handshake`).
static FLAGS: Handshake = Handshake::new();
/// The work of the frame in `FLAGS`. Written before the frame starts and
/// read by core 1 once per frame.
static WORK: critical_section::Mutex<Cell<Option<Work>>> = critical_section::Mutex::new(Cell::new(None));
/// The last table build on core 1 (µs).
static TABLE_US: AtomicU32 = AtomicU32::new(0);
/// Each gate row's build time (µs) on a timed frame, whichever core built
/// it. 2,736 bytes of internal RAM (.bss), written by both cores.
static ROW_COST_US: [AtomicU32; GATE_ROWS] = [const { AtomicU32::new(0) }; GATE_ROWS];

/// One frame's work, as raw pointers: core 1 can't borrow from core 0.
#[derive(Clone, Copy)]
struct Work {
    old: *const Gray,
    new: *const Gray,
    active: *const Active,
    pairs: *mut PairTable,
    /// The gate row `active` starts at.
    first: usize,
    /// The frame's rows. Its lifetime is the scan's; `Done::drop` waits
    /// for core 1 before the writer can go.
    writer: *const RowWriter<'static>,
    phase: &'static Phase,
    skip: Skip,
    timed: bool,
}

// SAFETY: core 1 only reads `old`, `new` and `active`, writes `pairs` only
// before it marks the table built, and writes the writer's rows only
// through `RowWriter::take`. Core 0 keeps every pointee alive and leaves it
// alone (except reads of the table once it's built) from the frame's start
// until core 1 is done with it: `Frames::build` waits for that on every way
// out, through the `Done` guard even when its future is dropped. A future
// leaked with `core::mem::forget` would skip that wait; Kinda never does
// that (`Screen::update` awaits its frames directly).
unsafe impl Send for Work {}

/// Starts core 1 with its helper loop. Once, at boot, after `esp_rtos::start`.
pub fn start(cpu: CPU_CTRL<'static>) -> Helper {
    static STACK: ConstStaticCell<Stack<STACK_BYTES>> = ConstStaticCell::new(Stack::new());
    esp_rtos::start_second_core(cpu, STACK.take(), || {
        static EXECUTOR: static_cell::StaticCell<esp_rtos::embassy::Executor> = static_cell::StaticCell::new();
        EXECUTOR.init(esp_rtos::embassy::Executor::new()).run(|spawner| match helper_loop() {
            Ok(task) => spawner.spawn(task),
            Err(e) => log::error!("core 1: helper task didn't spawn: {e:?}"),
        });
    });
    Helper { leader: Leader::new() }
}

#[embassy_executor::task]
async fn helper_loop() -> ! {
    log::info!("core 1: helper running");
    UP.store(true, Ordering::Release);
    // Kept across sleeps: a wake for an update that's over goes back to sleep.
    let mut follower = Follower::new();
    loop {
        WAKE.wait().await;
        follower.woke(&FLAGS);
        loop {
            match follower.poll(&FLAGS) {
                Step::Frame(frame) => {
                    if let Some(work) = critical_section::with(|cs| WORK.borrow(cs).get()) {
                        serve(&follower, work, frame);
                    }
                    follower.frame_done(&FLAGS, frame);
                }
                Step::Wait => core::hint::spin_loop(),
                Step::Sleep => break,
            }
        }
        // Logged once the update is over: a log line can block on a full
        // USB FIFO, and during the update core 0 may wait for a table.
        if !WOKEN_ONCE.swap(true, Ordering::Relaxed) {
            log::info!("core 1: first wake for a panel update done");
        }
    }
}

/// Core 1's part of `frame`: the table, then rows until none are left.
fn serve(follower: &Follower, work: Work, frame: u32) {
    let built = Instant::now();
    // SAFETY: see `Work`. Core 0 doesn't read the table before it's built.
    unsafe { &mut *work.pairs }.build(work.phase, work.skip);
    TABLE_US.store(elapsed_us(built), Ordering::Relaxed);
    follower.table_built(&FLAGS, frame);
    // SAFETY: see `Work`. From here on both cores only read the table.
    let (old, new, active, pairs, writer) = unsafe { (&*work.old, &*work.new, &*work.active, &*work.pairs, &*work.writer) };
    build_rows(old, new, active, pairs, work.first, writer, work.timed);
}

/// Builds rows from `writer` until none are left, timing each if `timed`.
fn build_rows(old: &Gray, new: &Gray, active: &Active, pairs: &PairTable, first: usize, writer: &RowWriter<'_>, timed: bool) {
    while let Some((row, words)) = writer.take() {
        let started = timed.then(Instant::now);
        old.phase_row(new, pairs, active, first, row, words);
        if let (Some(started), Some(cost)) = (started, ROW_COST_US.get(row)) {
            cost.store(elapsed_us(started), Ordering::Relaxed);
        }
    }
}

/// µs since `t`. A row or table takes ms; a u32 of µs holds 71 minutes.
fn elapsed_us(t: Instant) -> u32 {
    u32::try_from(t.elapsed().as_micros()).unwrap_or(u32::MAX)
}

/// Spins until `answered` says yes. Only for a core 1 that said it's awake
/// for this update. Panics after `TIMEOUT`: core 1 stopped mid-update, and
/// the panic handler turns the gate driver off and restarts.
fn wait_for(answered: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while !answered() {
        assert!(Instant::now() < deadline, "core 1 didn't answer ({what}) in {} ms", TIMEOUT.as_millis());
        core::hint::spin_loop();
    }
}

/// Core 0's handle on core 1. One exists.
pub struct Helper {
    /// Numbers updates and frames so no flag value repeats.
    leader: Leader,
}

impl Helper {
    /// Starts an update and wakes core 1 for it, ahead of its first frame.
    /// Core 1 sleeps again when the returned guard drops.
    pub fn wake(&mut self) -> Awake<'_> {
        let update = self.leader.begin_update(&FLAGS);
        WAKE.signal(());
        Awake { helper: self, update, cores: None, handed: false }
    }
}

/// One update's hold on core 1, until this drops.
pub struct Awake<'h> {
    helper: &'h mut Helper,
    update: u32,
    /// Decided at the first frame: whether core 1 woke for this update.
    cores: Option<Cores>,
    /// Whether core 1 got a frame this update.
    handed: bool,
}

impl Awake<'_> {
    /// The cores that build this update's frames: both if core 1 says it's
    /// awake within `WAKE_WAIT` of the first ask, else core 0 alone for the
    /// whole update, so a core 1 that never wakes costs speed, never a hang.
    /// Waits by yielding, so the input poller runs meanwhile.
    async fn cores(&mut self) -> Cores {
        if let Some(cores) = self.cores {
            return cores;
        }
        let deadline = Instant::now() + WAKE_WAIT;
        let cores = loop {
            if FLAGS.awake(self.update) {
                break Cores::Two;
            }
            if Instant::now() > deadline {
                let up = if UP.load(Ordering::Acquire) { "its task runs" } else { "its task never ran" };
                log::warn!("core 1 didn't wake for this update ({up}): building on core 0 alone");
                break Cores::One;
            }
            embassy_futures::yield_now().await;
        };
        self.cores = Some(cores);
        cores
    }
}

impl Drop for Awake<'_> {
    /// Ends the update. If core 1 got a frame, waits for it to answer the
    /// update's own stop token, so it's asleep (or about to be) whether or
    /// not a frame ran. If it got none, it touches nothing of this update,
    /// and it answers the stop whenever it wakes.
    fn drop(&mut self) {
        let stop = self.helper.leader.stop(&FLAGS, self.update);
        if self.handed {
            wait_for(|| FLAGS.done(stop), "stop");
        }
    }
}

/// Whether a frame times its rows (the first frame, for the period).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timed {
    Yes,
    No,
}

/// Whether core 0 yields once to other tasks (the input poller) while
/// core 1 builds the table: during a scan, where the poller has no other
/// time. The poll may hold core 0 longer than `POLL_US` (a gesture's log
/// line on a slow link); core 1 then takes more rows, and if the rows end
/// late the next phase starts late but still drives a whole period.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    Yield,
    No,
}

/// The images and masks of one update, shared with core 1 frame by frame.
pub struct Frames<'a, 'h> {
    awake: &'a mut Awake<'h>,
    old: &'a Gray,
    new: &'a Gray,
    active: &'a Active,
    /// Borrowed for the whole update; core 1 writes it, so it's held as a
    /// pointer and read only once core 1 has built it.
    pairs: *mut PairTable,
    first: usize,
    skip: Skip,
}

impl<'a, 'h> Frames<'a, 'h> {
    pub fn new(awake: &'a mut Awake<'h>, old: &'a Gray, new: &'a Gray, active: &'a Active, pairs: &'a mut PairTable, first: usize, skip: Skip) -> Self {
        Self { awake, old, new, active, pairs, first, skip }
    }

    /// Builds the rows `writer` hands out for `phase`. On both cores, core 1
    /// builds the table first, then both take rows until none are left; on
    /// core 0 alone, core 0 does it all (see `Awake::cores`). Returns once
    /// every row is built.
    pub async fn build(&mut self, phase: &'static Phase, writer: &RowWriter<'_>, timed: Timed, poll: Poll) {
        match self.awake.cores().await {
            Cores::Two => self.build_on_two(phase, writer, timed, poll).await,
            Cores::One => {
                if poll == Poll::Yield {
                    embassy_futures::yield_now().await;
                }
                let built = Instant::now();
                // SAFETY: core 1 got no frame this update (`Awake::cores` said
                // One before any), and the last update that gave it one
                // waited for its stop, so nothing else touches the table.
                let pairs = unsafe { &mut *self.pairs };
                pairs.build(phase, self.skip);
                TABLE_US.store(elapsed_us(built), Ordering::Relaxed);
                build_rows(self.old, self.new, self.active, pairs, self.first, writer, timed == Timed::Yes);
            }
        }
    }

    /// The cores this update's frames run on: `None` before the first frame.
    pub fn cores(&self) -> Option<Cores> {
        self.awake.cores
    }

    async fn build_on_two(&mut self, phase: &'static Phase, writer: &RowWriter<'_>, timed: Timed, poll: Poll) {
        let work = Work {
            old: self.old,
            new: self.new,
            active: self.active,
            pairs: self.pairs,
            first: self.first,
            writer: core::ptr::from_ref(writer).cast::<RowWriter<'static>>(),
            phase,
            skip: self.skip,
            timed: timed == Timed::Yes,
        };
        critical_section::with(|cs| WORK.borrow(cs).set(Some(work)));
        self.awake.handed = true;
        let frame = self.awake.helper.leader.start_frame(&FLAGS);
        // Waits for core 1 even if this future is dropped at the yield, so
        // the writer and the images outlive its use of them.
        let done = Done(frame);
        if poll == Poll::Yield {
            embassy_futures::yield_now().await;
        }
        wait_for(|| FLAGS.table_ready(frame), "table");
        // SAFETY: core 1 built the table and only reads it until it is done with the frame;
        // core 0 doesn't write it.
        let pairs = unsafe { &*self.pairs };
        build_rows(self.old, self.new, self.active, pairs, self.first, writer, work.timed);
        drop(done);
    }

    /// Core 1's last table build (µs). It reads a static; the receiver ties
    /// the read to frames that have run.
    pub fn table_us(&self) -> u32 {
        TABLE_US.load(Ordering::Relaxed)
    }

    /// Each row's build time (µs) on the last timed frame, for gate rows
    /// `rows`. Reads a static, as `table_us` does.
    pub fn row_costs(&self, rows: core::ops::Range<usize>) -> impl Iterator<Item = u32> {
        ROW_COST_US.get(rows).unwrap_or(&[]).iter().map(|c| c.load(Ordering::Relaxed))
    }
}

/// Waits for core 1 to finish frame `.0` when dropped.
struct Done(u32);

impl Drop for Done {
    fn drop(&mut self) {
        let frame = self.0;
        wait_for(|| FLAGS.done(frame), "rows");
    }
}
