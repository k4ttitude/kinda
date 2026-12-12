//! The second core, as a helper for panel frames. During a panel update it
//! builds each phase's `PairTable` and takes half of the frame rows, so a
//! phase can run at the vendor's 12 ms (see `kinda_panel::schedule`).
//! Between updates it sleeps.
//!
//! One core can't: on the densest Dune page (32,240 driven chunks) the
//! rows of a frame take 16.3 ms and the table 1.08 ms (device log,
//! 2026-12-12), and the 2026-12-08 prototype built a frame 1.93 times
//! faster on two cores.
//!
//! How the cores hand over work. Rule 4.4 asks for Embassy primitives
//! between tasks; they wake through an interrupt, and a frame's handover
//! has to land within a few µs of the scan's start. So during an update
//! the cores meet on atomics (`GO`, `TABLE_READY`, `DONE`) and core 1
//! spins; outside one it waits on the Embassy `Signal` `WAKE`, so its
//! executor idles in `wfi` and costs no battery.
//!
//! Nothing here allocates: core 1 never takes the heap's lock, which would
//! stall core 0 (esp-alloc's lock is shared).

use core::{
    cell::Cell,
    sync::atomic::{AtomicU32, Ordering},
};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use esp_hal::{
    peripherals::CPU_CTRL,
    system::Stack,
    time::{Duration, Instant},
};
use kinda_panel::{
    GATE_ROWS,
    image::{Active, Gray, PairTable, Skip},
    waveform::Phase,
};
use static_cell::ConstStaticCell;

use crate::epd::RowWriter;

/// Core 1's stack: 8 KB of internal RAM (.bss). Its loop holds a few words;
/// `PairTable::build` keeps a 256-byte code table on it.
const STACK_BYTES: usize = 8192;

/// How long core 0 waits for core 1 before it gives up. Core 1 answers in
/// µs during an update, and wakes within a scheduler tick; a frame takes
/// about 12 ms. Past this, something is broken.
const TIMEOUT: Duration = Duration::from_millis(100);

/// Core 0 to core 1: an update starts, stay awake until `STOP`.
static WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Core 0 to core 1: the number of a new frame to help with (in `WORK`),
/// or `STOP`. Written with `Release` after `WORK`.
static GO: AtomicU32 = AtomicU32::new(0);
/// Core 1 to core 0: the frame whose table is built.
static TABLE_READY: AtomicU32 = AtomicU32::new(0);
/// Core 1 to core 0: the frame whose rows core 1 is done with, or `STOP`
/// once it goes back to sleep.
static DONE: AtomicU32 = AtomicU32::new(0);
/// `GO` value that ends the update.
const STOP: u32 = u32::MAX;
/// The frame for `GO`. Read by core 1 once per frame.
static WORK: critical_section::Mutex<Cell<Option<Work>>> = critical_section::Mutex::new(Cell::new(None));
/// The last table build on core 1 (µs).
static TABLE_US: AtomicU32 = AtomicU32::new(0);
/// Each gate row's build time (µs) on a timed frame, whichever core built it.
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
    /// The frame's rows. Its lifetime is the scan's; `Frame::drop` waits
    /// for core 1 before the writer can go.
    writer: *const RowWriter<'static>,
    phase: &'static Phase,
    skip: Skip,
    timed: bool,
}

// SAFETY: core 1 only reads `old`, `new` and `active`, writes `pairs` only
// before `TABLE_READY` and the writer's rows only through `RowWriter::take`.
// Core 0 keeps every pointee alive and leaves it alone (except reads of the
// table after `TABLE_READY`) from `GO` until it sees `DONE` for that frame.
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
    Helper { seq: 0 }
}

#[embassy_executor::task]
async fn helper_loop() -> ! {
    loop {
        WAKE.wait().await;
        let mut seen = DONE.load(Ordering::Relaxed);
        loop {
            let go = GO.load(Ordering::Acquire);
            if go == seen {
                core::hint::spin_loop();
                continue;
            }
            seen = go;
            if go == STOP {
                DONE.store(STOP, Ordering::Release);
                break;
            }
            if let Some(work) = critical_section::with(|cs| WORK.borrow(cs).get()) {
                serve(work, go);
            }
            DONE.store(go, Ordering::Release);
        }
    }
}

/// Core 1's part of frame `seq`: the table, then rows until none are left.
fn serve(work: Work, seq: u32) {
    let built = Instant::now();
    // SAFETY: see `Work`. Core 0 doesn't read the table before `TABLE_READY`.
    unsafe { &mut *work.pairs }.build(work.phase, work.skip);
    TABLE_US.store(elapsed_us(built), Ordering::Relaxed);
    TABLE_READY.store(seq, Ordering::Release);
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

/// Spins until `flag` reads `want`. Panics after `TIMEOUT`: core 1 has
/// stopped, and the panic handler turns the gate driver off and restarts.
fn wait_for(flag: &AtomicU32, want: u32, what: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while flag.load(Ordering::Acquire) != want {
        assert!(Instant::now() < deadline, "core 1 didn't answer ({what}) in {} ms", TIMEOUT.as_millis());
        core::hint::spin_loop();
    }
}

/// Core 0's handle on core 1. One exists.
pub struct Helper {
    /// The last frame number used. It never repeats while `TABLE_READY` or
    /// `DONE` could still hold it from an earlier frame, so a stale flag
    /// can't pass for a new frame's.
    seq: u32,
}

impl Helper {
    /// Wakes core 1 for an update, ahead of its first frame: waking takes up
    /// to a scheduler tick. It sleeps again when the returned guard drops.
    pub fn wake(&mut self) -> Awake<'_> {
        WAKE.signal(());
        Awake { helper: self }
    }
}

/// Core 1 is awake and spinning, until this drops.
pub struct Awake<'h> {
    helper: &'h mut Helper,
}

impl Drop for Awake<'_> {
    fn drop(&mut self) {
        GO.store(STOP, Ordering::Release);
        wait_for(&DONE, STOP, "stop");
    }
}

/// Whether a frame times its rows (the first frame, for the period).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timed {
    Yes,
    No,
}

/// Whether core 0 yields once to other tasks (the input poller) while
/// core 1 builds the table: during a scan, where the poller has no other time.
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
    /// pointer and read only after `TABLE_READY`.
    pairs: *mut PairTable,
    first: usize,
    skip: Skip,
}

impl<'a, 'h> Frames<'a, 'h> {
    pub fn new(awake: &'a mut Awake<'h>, old: &'a Gray, new: &'a Gray, active: &'a Active, pairs: &'a mut PairTable, first: usize, skip: Skip) -> Self {
        Self { awake, old, new, active, pairs, first, skip }
    }

    /// Builds the rows `writer` hands out for `phase` on both cores: core 1
    /// builds the table first, then both take rows until none are left.
    /// Returns once both are done.
    pub async fn build(&mut self, phase: &'static Phase, writer: &RowWriter<'_>, timed: Timed, poll: Poll) {
        // Frame numbers skip `STOP` and the 0 the flags start at.
        let seq = match self.awake.helper.seq.wrapping_add(1) {
            0 | STOP => 1,
            n => n,
        };
        self.awake.helper.seq = seq;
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
        GO.store(seq, Ordering::Release);
        // Waits for core 1 even if this future is dropped at the yield, so
        // the writer and the images outlive its use of them.
        let done = Done(seq);
        if poll == Poll::Yield {
            embassy_futures::yield_now().await;
        }
        wait_for(&TABLE_READY, seq, "table");
        // SAFETY: core 1 built the table and only reads it until `DONE`;
        // core 0 doesn't write it.
        let pairs = unsafe { &*self.pairs };
        build_rows(self.old, self.new, self.active, pairs, self.first, writer, work.timed);
        drop(done);
    }

    /// Core 1's last table build (µs).
    pub fn table_us(&self) -> u32 {
        TABLE_US.load(Ordering::Relaxed)
    }

    /// Each row's build time (µs) on the last timed frame, for gate rows
    /// `rows`.
    pub fn row_costs(&self, rows: core::ops::Range<usize>) -> impl Iterator<Item = u32> {
        ROW_COST_US.get(rows).unwrap_or(&[]).iter().map(|c| c.load(Ordering::Relaxed))
    }
}

/// Waits for core 1 to finish frame `.0` when dropped.
struct Done(u32);

impl Drop for Done {
    fn drop(&mut self) {
        wait_for(&DONE, self.0, "rows");
    }
}
