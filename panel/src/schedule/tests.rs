extern crate std;

use alloc::vec::Vec;

use super::*;
use crate::GATE_ROWS;

const TIMING: Timing = Timing { row_us: 16.9, lead_us: 40, jitter_us: 100 };

#[test]
fn two_cores_take_every_row_once() {
    let queue = RowQueue::new(10..GATE_ROWS);
    let take_all = || {
        let mut got = Vec::new();
        while let Some(row) = queue.take() {
            got.push(row);
        }
        got
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(take_all);
        let b = s.spawn(take_all);
        (a.join().unwrap_or_default(), b.join().unwrap_or_default())
    });
    // Each core sees its rows in order, and together they are every row once.
    assert!(a.is_sorted() && b.is_sorted());
    let mut all: Vec<usize> = a.into_iter().chain(b).collect();
    all.sort_unstable();
    assert_eq!(all, (10..GATE_ROWS).collect::<Vec<_>>());
    // Asking again after the end still gives nothing.
    assert_eq!(queue.take(), None);
    assert_eq!(queue.take(), None);
}

#[test]
fn an_empty_queue_gives_nothing() {
    assert_eq!(RowQueue::new(5..5).take(), None);
}

/// The densest Dune page on the device (2026-12-12): 32,240 driven chunks,
/// a 17,354 µs first frame of which 1,084 µs was the table, so about 24 µs
/// a gate row on one core. Two cores keep up with the scan.
#[test]
fn a_dense_page_runs_at_the_vendor_pace_on_two_cores() {
    let rows = [24u32; GATE_ROWS];
    assert_eq!(phase_period(rows, 0, 1_084, 460, Cores::Two, &TIMING), PHASE_FLOOR_US);
}

#[test]
fn a_fast_build_never_runs_below_the_floor() {
    assert_eq!(phase_period([1; GATE_ROWS], 0, 0, 0, Cores::Two, &TIMING), PHASE_FLOOR_US);
    assert_eq!(phase_period([0u32; 0], 0, 0, 0, Cores::Two, &TIMING), PHASE_FLOOR_US);
}

#[test]
fn rows_slower_than_the_scan_lengthen_the_period() {
    // 40 µs a row: 27.4 ms of work, 13.7 ms a core, more than the scan.
    let rows = [40u32; GATE_ROWS];
    let p = phase_period(rows, 0, 1_000, 0, Cores::Two, &TIMING);
    let per_core = GATE_ROWS as u32 * 40 / 2 * 17 / 16;
    assert!(p > per_core && p < per_core + 2_000, "{p}");
}

#[test]
fn the_period_grows_with_the_row_cost() {
    let mut last = 0;
    for cost in [10u32, 20, 30, 40, 50, 60] {
        let p = phase_period([cost; GATE_ROWS], 0, 1_000, 460, Cores::Two, &TIMING);
        assert!(p >= last, "{cost} µs a row: {p} < {last}");
        last = p;
    }
}

#[test]
fn rows_near_the_bottom_wait_for_the_scan() {
    // A tap in the last 84 rows: the LCD reaches them about 10 ms in.
    let rows = [40u32; 84];
    let p = phase_period(rows, 600, 1_000, 0, Cores::Two, &TIMING);
    let last_due = (683.0 + 3.0) * 16.9;
    assert!(f64::from(p) > last_due, "{p}");
    // Two cores share the 84 rows, so less than one core's 3.4 ms past row 600.
    assert!(f64::from(p) < 603.0 * 16.9 + 84.0 * 40.0, "{p}");
}

#[test]
fn a_long_poll_leaves_the_rows_to_the_other_core() {
    // While one core polls for 5 ms the other works alone and falls behind.
    let rows = [24u32; GATE_ROWS];
    let short = phase_period(rows, 0, 1_000, 0, Cores::Two, &TIMING);
    let long = phase_period(rows, 0, 1_000, 5_000, Cores::Two, &TIMING);
    assert!(long >= short);
}

#[test]
fn a_late_phase_still_lasts_the_whole_period() {
    let period = 12_000;
    // On time: the next start stays on the grid.
    assert_eq!(next_start(100_000, 100_000, period), 112_000);
    // Begun 700 µs late: the next phase is a whole period after the real
    // start, not 11,300 µs.
    let next = next_start(100_000, 100_700, period);
    assert_eq!(next - 100_700, u64::from(period));
}

/// Core 1 asleep: the same dense page on core 0 alone runs as before
/// step 3, the whole build plus the poll, far above the floor.
#[test]
fn one_core_needs_the_whole_build() {
    let rows = [24u32; GATE_ROWS];
    let p = phase_period(rows, 0, 1_084, 460, Cores::One, &TIMING);
    let build = 460 + 1_084 + GATE_ROWS as u32 * (24 + 1);
    assert!(p >= build && p < build + 1_000, "{p}");
    assert!(p > phase_period(rows, 0, 1_084, 460, Cores::Two, &TIMING));
}
