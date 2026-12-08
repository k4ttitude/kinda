//! Frames checked pixel by pixel against the waveform tables, and drawing
//! checked against a plain per-pixel model.

extern crate std;

use std::{boxed::Box, vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, primitives::Rectangle};

use super::*;
use crate::{NOOP, waveform};

/// A portrait image as one gray per pixel, the model the tests compare with.
struct Model(Vec<u8>);

impl Model {
    fn new() -> Self {
        Self(vec![15; GATE_ROWS * ROW_PIXELS])
    }

    /// Sets the pixel at `p` to UI luma `gray`, stored as its panel level.
    fn set(&mut self, p: Point, gray: u8) {
        self.0[p.y as usize * GATE_ROWS + p.x as usize] = LEVEL[usize::from(gray)];
    }

    /// The gray at gate row `g`, pixel `p`.
    fn at(&self, g: usize, p: usize) -> u8 {
        self.0[p * GATE_ROWS + (GATE_ROWS - 1 - g)]
    }
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        self.0 >> 8
    }
}

/// Paints the same random content into `image` and `model`: pixels, then
/// rectangles of every parity, some clipped at the edges.
fn paint(image: &mut Gray, model: &mut Model, rng: &mut Rng) {
    for _ in 0..40_000 {
        let p = Point::new((rng.next() % WIDTH) as i32, (rng.next() % HEIGHT) as i32);
        let gray = (rng.next() % 16) as u8;
        image.draw_iter([Pixel(p, Gray4::new(gray))]).unwrap();
        model.set(p, gray);
    }
    for _ in 0..200 {
        let r = Rectangle::new(
            Point::new((rng.next() % WIDTH) as i32 - 10, (rng.next() % HEIGHT) as i32 - 10),
            Size::new(rng.next() % 50 + 1, rng.next() % 50 + 1),
        );
        let gray = (rng.next() % 16) as u8;
        image.fill_solid(&r, Gray4::new(gray)).unwrap();
        for p in r.intersection(&image.bounding_box()).points() {
            model.set(p, gray);
        }
    }
}

fn code(phase: &waveform::Phase, from: u8, to: u8) -> u8 {
    (phase[usize::from(to)][usize::from(from) / 4] >> (6 - 2 * (from % 4))) & 3
}

#[test]
fn drawing_matches_the_model() {
    let mut rng = Rng(7);
    let (mut image, mut model) = (Gray::new(), Model::new());
    paint(&mut image, &mut model, &mut rng);
    for g in 0..GATE_ROWS {
        for p in 0..ROW_PIXELS {
            let byte = image.pixels[g * GRAY_ROW_BYTES + p / 2];
            let gray = if p % 2 == 0 { byte >> 4 } else { byte & 15 };
            assert_eq!(gray, model.at(g, p), "gate row {g}, pixel {p}");
        }
    }
}

#[test]
fn frames_match_the_waveforms_pixel_by_pixel() {
    let mut rng = Rng(1);
    let (mut old, mut new) = (Gray::new(), Gray::new());
    let (mut mo, mut mn) = (Model::new(), Model::new());
    paint(&mut old, &mut mo, &mut rng);
    paint(&mut new, &mut mn, &mut rng);
    // White staying white, and a gray staying the same, so every skip has work.
    let same = [(Rectangle::new(Point::new(0, 0), Size::new(WIDTH, 300)), 15), (Rectangle::new(Point::new(300, 600), Size::new(80, 80)), 7)];
    for (r, gray) in same {
        for (image, model) in [(&mut old, &mut mo), (&mut new, &mut mn)] {
            image.fill_solid(&r, Gray4::new(gray)).unwrap();
            for p in r.points() {
                model.set(p, gray);
            }
        }
    }
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    // Gate rows 300..380 hold all three kinds of chunk.
    let rows = 300..380;
    let cases = [
        (&waveform::DU[..], Skip::Unchanged),
        (&waveform::GC16[..], Skip::Nothing),
        (&waveform::GC16[..], Skip::White),
        (&waveform::GC16_FAST[..], Skip::Nothing),
        (&waveform::GC16_FAST[..], Skip::Unchanged),
    ];
    for (wf, skip) in cases {
        let active = old.active(&new, rows.clone(), skip);
        for (i, phase) in wf.iter().enumerate() {
            let mut frame = vec![NOOP; FRAME_BYTES];
            pairs.build(phase, skip);
            old.phase_frame(&new, &pairs, &active, &mut frame, rows.clone());
            for g in rows.clone() {
                for p in 0..ROW_PIXELS {
                    let got = (frame[g * ROW_BYTES + p / 4] >> (6 - 2 * (p % 4))) & 3;
                    let (from, to) = (mo.at(g, p), mn.at(g, p));
                    let skipped = match skip {
                        Skip::Nothing => false,
                        Skip::White => from == 15 && to == 15,
                        Skip::Unchanged => from == to,
                    };
                    // A skipped pixel is never driven, in a driven chunk or not.
                    let want = if skipped { 0 } else { code(phase, from, to) };
                    assert_eq!(got, want, "{skip:?} phase {i}, gate row {g}, pixel {p}");
                }
            }
            // Rows outside the range stay as they were.
            assert!(frame[..300 * ROW_BYTES].iter().chain(&frame[380 * ROW_BYTES..]).all(|&b| b == NOOP));
        }
    }
}

#[test]
fn the_tables_have_the_shapes_the_driver_expects() {
    // DU draws every target as black or white (an unchanged gray too, which
    // is why taps skip unchanged pixels).
    let du_final = |from: u8, to: u8| {
        waveform::DU.iter().fold(0i32, |level, phase| match code(phase, from, to) {
            1 => level - 1,
            2 => level + 1,
            _ => level,
        })
    };
    assert!(du_final(15, 3) < 0 && du_final(0, 12) > 0);
    // No table uses the undefined code 11.
    for phase in waveform::DU.iter().chain(&waveform::GC16).chain(&waveform::GC16_FAST) {
        for to in 0..16 {
            for from in 0..16 {
                assert_ne!(code(phase, from, to), 3);
            }
        }
    }
}

#[test]
fn changes_and_grays() {
    let (white, mut black, mut gray) = (Gray::new(), Gray::new(), Gray::new());
    let square = Rectangle::new(Point::new(5, 5), Size::new(9, 9));
    black.fill_solid(&square, Gray4::BLACK).unwrap();
    gray.fill_solid(&square, Gray4::new(8)).unwrap();
    assert_eq!(white.changed_rows(&white), None);
    // Portrait x 5..14 is gate rows 670..679.
    assert_eq!(white.changed_rows(&black), Some(670..679));
    assert!(!white.makes_grays(&black, 0..GATE_ROWS));
    assert!(white.makes_grays(&gray, 0..GATE_ROWS));
    assert!(!gray.makes_grays(&white, 0..GATE_ROWS), "gray to white is DU's job");
}

#[test]
fn the_phase_period_lets_rewrites_follow_the_scan() {
    let row = 16.9;
    // A fast build: the scan and the poller's spare time set the period.
    let fast: Vec<u32> = (1..=684).map(|r| r * 5).collect();
    assert_eq!(phase_period(&fast, 0, row, 11_600, 1_500), 13_100);
    // A slow build over all rows: about the build itself, with its margin.
    let slow: Vec<u32> = (1..=684).map(|r| r * 40).collect();
    let p = phase_period(&slow, 0, row, 11_600, 1_500);
    assert!((27_360..30_000).contains(&p), "{p}");
    // Late rows only (a short page, or DU near the bottom): their due time
    // comes first, so the period is longer than the build.
    let late: Vec<u32> = (1..=84).map(|r| r * 40).collect();
    let p = phase_period(&late, 600, row, 0, 0);
    assert!(p > 600 * 17 + 84 * 40, "{p}");
}
