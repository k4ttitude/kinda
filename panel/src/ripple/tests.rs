//! The band schedule, and ripple frames checked pixel by pixel against the
//! waveform.

extern crate std;

use std::{boxed::Box, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::*;
use crate::{
    ROW_PIXELS,
    image::{CHUNKS, HEIGHT, WIDTH},
    waveform::{CLEAR_DRAW, CLEAR_PHASES, GC16_FAST},
};

const SWEEPS: [Sweep; 2] = [Sweep::Forward, Sweep::Back];

#[test]
fn every_row_gets_every_phase_once_in_order() {
    for sweep in SWEEPS {
        for phases in [1, 3, CLEAR_DRAW.len(), GC16_FAST.len()] {
            for row in 0..GATE_ROWS {
                let band = scan_band(row);
                let got: Vec<usize> = (0..ticks(phases)).filter_map(|t| Plan::at(t, phases, sweep).phase(band)).collect();
                assert_eq!(got, (0..phases).collect::<Vec<_>>(), "{sweep:?}, {phases} phases, row {row}");
            }
        }
    }
}

#[test]
fn the_turn_takes_the_phases_and_four_ticks() {
    // 6 bands one tick apart, the last two together: the last starts on tick 4.
    assert_eq!(ticks(CLEAR_DRAW.len()), 35);
    assert_eq!(ticks(GC16_FAST.len()), 40);
    assert_eq!(ticks(0), 0);
    // On the last tick only the last bands still run.
    for sweep in SWEEPS {
        let last = Plan::at(ticks(31) - 1, 31, sweep);
        let running: Vec<usize> = (0..BANDS).filter(|&b| last.phase(b).is_some()).collect();
        let expected = match sweep {
            Sweep::Forward => [4, 5],
            Sweep::Back => [0, 1],
        };
        assert_eq!(running, expected);
        assert!(Plan::at(ticks(31), 31, sweep).0.iter().all(Option::is_none), "nothing after the last tick");
    }
}

#[test]
fn a_forward_turn_sweeps_from_gate_row_0_and_a_backward_one_from_the_last() {
    let forward: Vec<usize> = (0..BANDS).map(|b| start_tick(b, Sweep::Forward)).collect();
    let backward: Vec<usize> = (0..BANDS).map(|b| start_tick(b, Sweep::Back)).collect();
    assert_eq!(forward, [0, 1, 2, 3, 4, 4]);
    assert_eq!(backward, [4, 4, 3, 2, 1, 0]);
    // Gate row 0 is the right edge in portrait: forward starts there.
    assert_eq!(scan_band(0), 0);
    assert_eq!(scan_band(GATE_ROWS - 1), BANDS - 1);
    assert_eq!(scan_band(usize::MAX), BANDS - 1);
}

#[test]
fn the_bands_cover_the_panel() {
    let mut next = 0;
    for band in 0..BANDS {
        let rows = band_rows(band);
        assert_eq!(rows.start, next);
        assert!(rows.clone().all(|r| scan_band(r) == band));
        next = rows.end;
    }
    assert_eq!(next, GATE_ROWS);
}

/// The tick the period is timed on builds at least as many tables as any
/// other, counted by building each tick's frame from a table holding
/// something else.
#[test]
fn the_costliest_tick_builds_the_most_tables() {
    let (old, new) = (Gray::new(), Gray::new());
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let active = old.active(&new, 0..GATE_ROWS, 0..CHUNKS, Skip::Nothing);
    let mut dst = [0u32; crate::ROW_WORDS];
    for (waveform, sweep) in [(&CLEAR_DRAW[..], Sweep::Forward), (&CLEAR_DRAW[..], Sweep::Back), (&GC16_FAST[..], Sweep::Forward)] {
        let ripple = Ripple::new(waveform, Skip::Nothing);
        let mut builds = |tick: usize, pairs: &mut PairTable| {
            let mut fresh = Ripple::new(waveform, Skip::Nothing);
            let plan = fresh.plan(tick, sweep);
            for row in 0..GATE_ROWS {
                fresh.row(&plan, &old, &new, pairs, &active, 0, row, &mut dst);
            }
            fresh.builds()
        };
        let timed = builds(ripple.costliest_tick(), &mut pairs);
        let most = (0..ripple.ticks()).map(|t| builds(t, &mut pairs)).max();
        assert_eq!(Some(timed), most);
    }
    // In clear-then-draw that is a tick in the draw stage, where bands run
    // different phases.
    let ripple = Ripple::new(&CLEAR_DRAW, Skip::Nothing);
    let tick = ripple.costliest_tick();
    assert!(tick > CLEAR_PHASES, "tick {tick}");
    assert_eq!(Ripple::new(&[], Skip::Nothing).costliest_tick(), 0);
}

#[test]
fn the_frame_is_rebuilt_only_when_the_next_tick_differs() {
    let rows = 0..GATE_ROWS;
    for sweep in SWEEPS {
        for waveform in [&CLEAR_DRAW[..], &[CLEAR_DRAW[0]; 31][..]] {
            let ripple = Ripple::new(waveform, Skip::Nothing);
            let ticks = ripple.ticks();
            for tick in 0..ticks {
                let (now, next) = (ripple.plan(tick, sweep), ripple.plan(tick + 1, sweep));
                match ripple.next_frame(tick, sweep, rows.clone()) {
                    Some(plan) => {
                        assert_eq!(plan, next, "the next tick's plan");
                        assert!(!now.same_frame(&next, waveform, rows.clone()));
                    }
                    None => assert!(tick + 1 == ticks || now.same_frame(&next, waveform, rows.clone()), "{sweep:?} tick {tick}"),
                }
            }
            assert_eq!(ripple.next_frame(ticks - 1, sweep, rows.clone()), None, "nothing after the last tick");
        }
    }
    // A band starting is a new frame even when its phase repeats.
    let flat = [CLEAR_DRAW[0]; 31];
    assert!(Ripple::new(&flat, Skip::Nothing).next_frame(0, Sweep::Forward, rows).is_some());
    // Clear-then-draw ends on its hold phases, which drive.
    assert!(Ripple::new(&CLEAR_DRAW, Skip::Nothing).ends_driving());
    assert!(!Ripple::new(&[], Skip::Nothing).ends_driving());
}

#[test]
fn equal_phases_make_the_same_frame() {
    let rows = 0..GATE_ROWS;
    // Every band in the clear stage, which is one phase repeated: the
    // frame stays.
    let (a, b) = (Plan::at(10, 31, Sweep::Forward), Plan::at(11, 31, Sweep::Forward));
    assert!(a.same_frame(&b, &CLEAR_DRAW, rows.clone()));
    // In the draw stage grays join at their counts, so phases differ.
    let (c, d) = (Plan::at(24, 31, Sweep::Forward), Plan::at(25, 31, Sweep::Forward));
    assert!(!c.same_frame(&d, &CLEAR_DRAW, rows.clone()));
    // A waveform of one phase repeated: every running band has the same.
    let flat = [CLEAR_DRAW[0]; 31];
    assert!(a.same_frame(&b, &flat, rows.clone()));
    // A band starting changes the frame even if the phase is the same.
    let (a, b) = (Plan::at(0, 31, Sweep::Forward), Plan::at(1, 31, Sweep::Forward));
    assert!(!a.same_frame(&b, &flat, rows));
    // Only the rows given count: band 0's rows run in both.
    assert!(a.same_frame(&b, &flat, band_rows(0)));
    assert!(a.same_frame(&b, &flat, 0..0));
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        self.0 >> 8
    }
}

/// Random rectangles of every gray, and some pixels.
fn paint(image: &mut Gray, rng: &mut Rng) {
    for _ in 0..400 {
        let r = Rectangle::new(Point::new((rng.next() % WIDTH) as i32, (rng.next() % HEIGHT) as i32), Size::new(rng.next() % 60 + 1, rng.next() % 60 + 1));
        image.fill_solid(&r, Gray4::new((rng.next() % 16) as u8)).unwrap();
    }
    for _ in 0..20_000 {
        let p = Point::new((rng.next() % WIDTH) as i32, (rng.next() % HEIGHT) as i32);
        image.draw_iter([Pixel(p, Gray4::new((rng.next() % 16) as u8))]).unwrap();
    }
}

/// The gray of pixel `p` of gate row `row`.
fn gray(image: &Gray, row: usize, p: usize) -> u8 {
    let byte = image.as_bytes()[row * ROW_PIXELS / 2 + p / 2];
    if p.is_multiple_of(2) { byte >> 4 } else { byte & 15 }
}

/// The code of pixel `p` in a frame row.
fn code_in(dst: &FrameRow, p: usize) -> u8 {
    let bytes: &[u8] = bytemuck::cast_slice(&dst[..]);
    (bytes[p / 4] >> (6 - 2 * (p % 4))) & 3
}

fn code(phase: &Phase, from: u8, to: u8) -> u8 {
    (phase[usize::from(to)][usize::from(from) / 4] >> (6 - 2 * (from % 4))) & 3
}

/// Every pixel of sampled rows in every band gets its waveform's codes in
/// order over the ticks, and no-ops while its band waits or is done.
#[test]
fn every_pixel_gets_its_transition_in_its_bands_ticks() {
    let mut rng = Rng(3);
    let (mut old, mut new) = (Gray::new(), Gray::new());
    paint(&mut old, &mut rng);
    paint(&mut new, &mut rng);
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let rows: Vec<usize> = (0..BANDS).flat_map(|b| [band_rows(b).start, band_rows(b).start + 57, band_rows(b).end - 1]).collect();
    let active = old.active(&new, 0..GATE_ROWS, 0..CHUNKS, Skip::Nothing);
    // The whole table, and the part `driven_phases` might leave.
    for (waveform, sweep) in [(&CLEAR_DRAW[..], Sweep::Forward), (&CLEAR_DRAW[1..29], Sweep::Back)] {
        let mut ripple = Ripple::new(waveform, Skip::Nothing);
        // Per sampled row and pixel, the codes it got on ticks its band ran.
        let mut got = vec_of(rows.len() * ROW_PIXELS);
        let mut dst = [0u32; crate::ROW_WORDS];
        for tick in 0..ripple.ticks() {
            let plan = ripple.plan(tick, sweep);
            for (i, &row) in rows.iter().enumerate() {
                ripple.row(&plan, &old, &new, &mut pairs, &active, 0, row, &mut dst);
                let running = plan.phase(scan_band(row)).is_some();
                for p in 0..ROW_PIXELS {
                    let c = code_in(&dst, p);
                    if running {
                        got[i * ROW_PIXELS + p].push(c);
                    } else {
                        assert_eq!(c, 0, "row {row} pixel {p} idle on tick {tick}");
                    }
                }
            }
        }
        for (i, &row) in rows.iter().enumerate() {
            for p in 0..ROW_PIXELS {
                let (from, to) = (gray(&old, row, p), gray(&new, row, p));
                let expected: Vec<u8> = waveform.iter().map(|ph| code(ph, from, to)).collect();
                assert_eq!(got[i * ROW_PIXELS + p], expected, "{sweep:?}: row {row} pixel {p}, {from} to {to}");
            }
        }
        // At most one build per band a tick, fewer where phases repeat.
        assert!(ripple.builds() as usize <= ripple.ticks() * BANDS);
    }
}

fn vec_of(n: usize) -> Vec<Vec<u8>> {
    (0..n).map(|_| Vec::new()).collect()
}

/// A frame of rows in scan order builds the table once per band at most.
#[test]
fn a_frame_builds_a_table_per_band_at_most() {
    let (old, new) = (Gray::new(), Gray::new());
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let active = old.active(&new, 0..GATE_ROWS, 0..CHUNKS, Skip::Nothing);
    let mut ripple = Ripple::new(&CLEAR_DRAW, Skip::Nothing);
    let mut dst = [0u32; crate::ROW_WORDS];
    let mut frame = |tick: usize, ripple: &mut Ripple<'_>| {
        let plan = ripple.plan(tick, Sweep::Forward);
        for row in 0..GATE_ROWS {
            ripple.row(&plan, &old, &new, &mut pairs, &active, 0, row, &mut dst);
        }
    };
    // Phases 4, 3, 2, 1, 0, 0: all the clear stage, one phase repeated, so
    // one table.
    frame(4, &mut ripple);
    assert_eq!(ripple.builds(), 1);
    // Phases 24, 23, 22, 21, 20, 20 of the draw stage, where a gray joins
    // on each: five tables, the last two bands sharing one.
    assert!((20..24).all(|p| CLEAR_DRAW[p] != CLEAR_DRAW[p + 1]));
    frame(24, &mut ripple);
    assert_eq!(ripple.builds(), 1 + 5);
}

/// With step 1's skip (`image::driven_phases`), a change that only darkens
/// starts at the draw stage, and the sweep takes those phases and its
/// four ticks.
#[test]
fn a_sweep_skips_the_phases_no_pixel_needs() {
    use crate::{image::driven_phases, waveform::{DRAW_FRAMES, HOLD_PHASES}};
    let (white, mut text) = (Gray::new(), Gray::new());
    text.fill_solid(&Rectangle::new(Point::new(100, 100), Size::new(200, 40)), Gray4::BLACK).unwrap();
    let all = (0..GATE_ROWS, 0..CHUNKS);
    // Black text on white paper drawn: from black's draw, less one lead phase.
    let lead = 1;
    let phases = driven_phases(&CLEAR_DRAW, &white, &text, all.0.clone(), all.1.clone(), lead);
    assert_eq!(phases, CLEAR_PHASES - lead..CLEAR_DRAW.len());
    assert_eq!(ticks(phases.len()), usize::from(DRAW_FRAMES[0]) + HOLD_PHASES + lead + 4);
    // The text cleared: the whole clear stage, so every phase.
    assert_eq!(driven_phases(&CLEAR_DRAW, &text, &white, all.0, all.1, lead), 0..CLEAR_DRAW.len());
}

/// `row_with` calls its build exactly when `row` would build, so the
/// firmware's timed builds are the ones `builds` counts.
#[test]
fn row_with_builds_through_its_closure() {
    let (old, new) = (Gray::new(), Gray::new());
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let active = old.active(&new, 0..GATE_ROWS, 0..CHUNKS, Skip::Nothing);
    let mut ripple = Ripple::new(&CLEAR_DRAW, Skip::Nothing);
    let mut dst = [0u32; crate::ROW_WORDS];
    let mut calls = 0u32;
    for tick in 0..ripple.ticks() {
        let plan = ripple.plan(tick, Sweep::Back);
        for row in 0..GATE_ROWS {
            ripple.row_with(&plan, &old, &new, &mut pairs, &active, 0, row, &mut dst, |pairs, phase, skip| {
                calls += 1;
                pairs.build(phase, skip);
            });
        }
    }
    assert!(calls > 0);
    assert_eq!(calls, ripple.builds());
}
