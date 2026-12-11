//! The band schedule, and ripple frames checked pixel by pixel against the
//! waveform.

extern crate std;

use std::{boxed::Box, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::*;
use crate::{
    ROW_PIXELS,
    image::{CHUNKS, HEIGHT, WIDTH},
    waveform::{CLEAR_DRAW, GC16_FAST},
};

const SWEEPS: [Sweep; 2] = [Sweep::Forward, Sweep::Backward];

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
            Sweep::Backward => [0, 1],
        };
        assert_eq!(running, expected);
        assert!(Plan::at(ticks(31), 31, sweep).0.iter().all(Option::is_none), "nothing after the last tick");
    }
}

#[test]
fn a_forward_turn_sweeps_from_gate_row_0_and_a_backward_one_from_the_last() {
    let forward: Vec<usize> = (0..BANDS).map(|b| start_tick(b, Sweep::Forward)).collect();
    let backward: Vec<usize> = (0..BANDS).map(|b| start_tick(b, Sweep::Backward)).collect();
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

#[test]
fn the_busiest_tick_runs_every_band() {
    for sweep in SWEEPS {
        let plan = Plan::at(busiest_tick(31), 31, sweep);
        assert!((0..BANDS).all(|b| plan.phase(b).is_some()));
    }
    // Fewer phases than starts: the last tick of the first band.
    assert_eq!(busiest_tick(3), 2);
    assert_eq!(busiest_tick(0), 0);
}

#[test]
fn equal_phases_make_the_same_frame() {
    let rows = 0..GATE_ROWS;
    let (a, b) = (Plan::at(10, 31, Sweep::Forward), Plan::at(11, 31, Sweep::Forward));
    // Phases 6 to 11 of the clear stage differ (grays join at their counts).
    assert!(!a.same_frame(&b, &CLEAR_DRAW, rows.clone()));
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
    for (waveform, sweep) in [(&CLEAR_DRAW[..], Sweep::Forward), (&CLEAR_DRAW[1..29], Sweep::Backward)] {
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
    let plan = ripple.plan(ripple.busiest_tick(), Sweep::Forward);
    let mut dst = [0u32; crate::ROW_WORDS];
    for row in 0..GATE_ROWS {
        ripple.row(&plan, &old, &new, &mut pairs, &active, 0, row, &mut dst);
    }
    // Phases 4, 3, 2, 1, 0, 0 of the clear stage. Phases 0 and 1 are the
    // same (only black lightens; level 1 joins on phase 2), so four tables.
    assert_eq!(CLEAR_DRAW[0], CLEAR_DRAW[1]);
    assert!((1..4).all(|p| CLEAR_DRAW[p] != CLEAR_DRAW[p + 1]));
    assert_eq!(ripple.builds(), 4);
}

/// With step 1's skip (`image::driven_phases`), a change that only darkens
/// starts at the draw stage, and the sweep takes those phases and its
/// four ticks.
#[test]
fn a_sweep_skips_the_phases_no_pixel_needs() {
    use crate::{image::driven_phases, waveform::{CLEAR_PHASES, DRAW_FRAMES, HOLD_PHASES}};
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
