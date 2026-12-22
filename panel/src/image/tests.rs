//! Frames checked pixel by pixel against the waveform tables, and drawing
//! checked against a plain per-pixel model.

extern crate std;

use std::{boxed::Box, vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, primitives::Rectangle};

use super::*;
use crate::{FRAME_BYTES, NOOP, ROW_WORDS, frame_rows, waveform};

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

/// A frame of no-ops, as the word rows `phase_frame` writes.
fn noop_frame() -> Vec<FrameRow> {
    vec![[u32::from_ne_bytes([NOOP; 4]); ROW_WORDS]; GATE_ROWS]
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
        (&waveform::DU[..], Skip::Nothing, 0..CHUNKS),
        (&waveform::GC16[..], Skip::Nothing, 0..CHUNKS),
        (&waveform::GC16[..], Skip::White, 0..CHUNKS),
        (&waveform::GC16_FAST[..], Skip::Nothing, 0..CHUNKS),
        // A tap's region: chunks outside it stay no-ops.
        (&waveform::GC16_FAST[..], Skip::Nothing, 10..30),
        (&waveform::ALIGNED[..], Skip::Nothing, 0..CHUNKS),
    ];
    for (wf, skip, chunks) in cases {
        let active = old.active(&new, rows.clone(), chunks.clone(), skip);
        for (i, phase) in wf.iter().enumerate() {
            let mut frame_rows = noop_frame();
            pairs.build(phase, skip);
            old.phase_frame(&new, &pairs, &active, &mut frame_rows, rows.clone());
            let frame: &[u8] = bytemuck::cast_slice(&frame_rows);
            for g in rows.clone() {
                for p in 0..ROW_PIXELS {
                    let got = (frame[g * ROW_BYTES + p / 4] >> (6 - 2 * (p % 4))) & 3;
                    let (from, to) = (mo.at(g, p), mn.at(g, p));
                    let skipped = !chunks.contains(&(p / CHUNK_PIXELS))
                        || match skip {
                            Skip::Nothing => false,
                            Skip::White => from == 15 && to == 15,
                        };
                    // A skipped pixel is never driven, in a driven chunk or not.
                    let want = if skipped { 0 } else { code(phase, from, to) };
                    assert_eq!(got, want, "{skip:?} {chunks:?} phase {i}, gate row {g}, pixel {p}");
                }
            }
            // Rows outside the range stay as they were.
            assert!(frame[..300 * ROW_BYTES].iter().chain(&frame[380 * ROW_BYTES..]).all(|&b| b == NOOP));
        }
    }
}

#[test]
fn the_tables_have_the_shapes_the_driver_expects() {
    // DU draws every target as black or white, an unchanged gray too.
    let du_final = |from: u8, to: u8| {
        waveform::DU.iter().fold(0i32, |level, phase| match code(phase, from, to) {
            1 => level - 1,
            2 => level + 1,
            _ => level,
        })
    };
    assert!(du_final(15, 3) < 0 && du_final(0, 12) > 0);
    // The trimmed GC16 and `ALIGNED` (the tap table) drive every change, so
    // a tap's region always has a first phase.
    for from in 0..16 {
        for to in (0..16).filter(|&to| to != from) {
            assert!(waveform::GC16_FAST.iter().any(|p| code(p, from, to) != 0), "{from} to {to}");
            assert!(waveform::ALIGNED.iter().any(|p| code(p, from, to) != 0), "{from} to {to}");
            assert!(waveform::TAP.iter().any(|p| code(p, from, to) != 0), "{from} to {to}");
        }
    }
    // No table uses the undefined code 11.
    for phase in waveform::DU.iter().chain(&waveform::GC16).chain(&waveform::GC16_FAST).chain(&waveform::ALIGNED).chain(&waveform::STRONG_BLACK).chain(&waveform::REDRIVE_BLACK) {
        for to in 0..16 {
            for from in 0..16 {
                assert_ne!(code(phase, from, to), 3);
            }
        }
    }
}

#[test]
fn active_counts_the_chunks_a_phase_builds() {
    let white = Gray::new();
    let all = || (0..GATE_ROWS, 0..CHUNKS);
    let (rows, chunks) = all();
    let none = white.active(&white, rows, chunks, Skip::Nothing);
    assert_eq!((none.driven_chunks(), none.white_chunks()), (0, (GATE_ROWS * CHUNKS) as u32));
    // Portrait 8..17 by 8..17: 9 gate rows, pixels 8..17 of each, so chunks 0 and 1.
    let mut square = Gray::new();
    square.fill_solid(&Rectangle::new(Point::new(8, 8), Size::new(9, 9)), Gray4::BLACK).unwrap();
    let (rows, chunks) = all();
    let one = white.active(&square, rows, chunks, Skip::Nothing);
    assert_eq!((one.driven_chunks(), one.white_chunks()), (18, (GATE_ROWS * CHUNKS - 18) as u32));
    // After a clear, white paper isn't written at all.
    let (rows, chunks) = all();
    let cleared = white.active(&square, rows, chunks, Skip::White);
    assert_eq!((cleared.driven_chunks(), cleared.white_chunks()), (18, 0));
    // Only the region's rows and chunks count.
    let tap = white.active(&square, 0..GATE_ROWS, 1..CHUNKS, Skip::Nothing);
    assert_eq!(tap.driven_chunks(), 9);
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
    assert_eq!(white.changed_chunks(&white, 0..GATE_ROWS), 0..0);
    // Portrait y 5..14 is pixels 5..14 of a gate row: chunk 0.
    assert_eq!(white.changed_chunks(&black, 670..679), 0..1);
    let mut far = Gray::new();
    far.fill_solid(&Rectangle::new(Point::new(5, 30), Size::new(1, 40)), Gray4::BLACK).unwrap();
    far.fill_solid(&Rectangle::new(Point::new(9, 1200), Size::new(1, 1)), Gray4::BLACK).unwrap();
    // Pixels 30..70 and 1200 of gate rows 678 and 674: chunks 1..76.
    assert_eq!(white.changed_chunks(&far, 674..679), 1..CHUNKS);
    // A tap's margin, clamped at the panel's edges.
    assert_eq!(tap_region(100..120, 10..12), (84..136, 9..13));
    assert_eq!(tap_region(0..5, 0..1), (0..21, 0..2));
    assert_eq!(tap_region(670..GATE_ROWS, 75..CHUNKS), (654..GATE_ROWS, 74..CHUNKS));

    let fast = &waveform::GC16_FAST[..];
    let all = || (0..GATE_ROWS, 0..CHUNKS);
    // Black and white only: the trimmed GC16's last 20 phases, from
    // black to white's first; white to black alone starts later.
    let mut moved = Gray::new();
    moved.fill_solid(&Rectangle::new(Point::new(8, 8), Size::new(9, 9)), Gray4::BLACK).unwrap();
    let (rows, chunks) = all();
    assert_eq!(first_phase(fast, &black, &moved, rows, chunks), 16);
    assert_eq!(first_phase(fast, &black, &white, 670..679, 0..1), 16);
    let (rows, chunks) = all();
    assert_eq!(first_phase(fast, &white, &black, rows, chunks), 21);
    // From a gray to white starts earlier.
    let (rows, chunks) = all();
    assert!(first_phase(fast, &gray, &white, rows, chunks) < 16);
    // Only the region counts: outside the gray square, white stays white
    // and gets only the 2 reinforcement phases.
    assert_eq!(first_phase(fast, &gray, &white, 670..679, 1..CHUNKS), 33);
    assert_eq!(first_phase(fast, &gray, &white, 0..600, 0..CHUNKS), 33);
}

/// The byte-wise `Gray::active` that the word version replaced, as `u128`
/// masks per gate row, limited to `chunks`.
fn active_bytewise(old: &Gray, new: &Gray, rows: Range<usize>, chunks: Range<usize>, skip: Skip) -> (Vec<u128>, Vec<u128>) {
    const CHUNK_BYTES: usize = CHUNK_PIXELS / 2;
    let white = [WHITE; CHUNK_BYTES];
    let (mut drives, mut whites) = (Vec::new(), Vec::new());
    for (old, new) in old.rows()[rows.clone()].iter().zip(&new.rows()[rows]) {
        let (mut drive, mut both_white) = (0u128, 0u128);
        for (c, (o, n)) in old.as_chunks::<CHUNK_BYTES>().0.iter().zip(new.as_chunks::<CHUNK_BYTES>().0).enumerate() {
            if !chunks.contains(&c) {
                continue;
            }
            let white_stays = o == &white && n == &white;
            let bit = 1u128 << c;
            match skip {
                Skip::Nothing if white_stays => both_white |= bit,
                Skip::Nothing => drive |= bit,
                Skip::White if !white_stays => drive |= bit,
                Skip::White => {}
            }
        }
        drives.push(drive);
        whites.push(both_white);
    }
    (drives, whites)
}

/// The byte-wise `Gray::phase_row` that the word version replaced, writing
/// gate row `row` of a byte frame.
fn phase_row_bytewise(old: &Gray, new: &Gray, pairs: &PairTable, drive: u128, white: u128, row: usize, frame: &mut [u8]) {
    const CHUNK_BYTES: usize = CHUNK_PIXELS / 2;
    let table = &pairs.0;
    let (old, new) = (&old.rows()[row], &new.rows()[row]);
    let dst = &mut frame[row * ROW_BYTES..][..ROW_BYTES];
    let (mut mask, mut white) = (drive, white);
    let white2 = table[0xFFFF];
    let white4 = white2 << 4 | white2;
    while white != 0 {
        let c = white.trailing_zeros() as usize;
        white &= white - 1;
        dst[c * CHUNK_BYTES / 2..][..CHUNK_BYTES / 2].fill(white4);
    }
    while mask != 0 {
        let c = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let old = &old[c * CHUNK_BYTES..][..CHUNK_BYTES];
        let new = &new[c * CHUNK_BYTES..][..CHUNK_BYTES];
        let dst = &mut dst[c * CHUNK_BYTES / 2..][..CHUNK_BYTES / 2];
        for ((o, n), d) in old.as_chunks::<2>().0.iter().zip(new.as_chunks::<2>().0).zip(dst.iter_mut()) {
            *d = table[usize::from(o[0]) << 8 | usize::from(n[0])] << 4 | table[usize::from(o[1]) << 8 | usize::from(n[1])];
        }
    }
}

/// Lines of "text" as a book page has them: 24 px bands of every gray each
/// 40 px, the old page shifted by 20 px, and glyph-sized gaps in the bands.
fn text_pages() -> (Gray, Gray) {
    let (mut old, mut new) = (Gray::new(), Gray::new());
    for (image, shift) in [(&mut new, 0), (&mut old, 20)] {
        for (i, y) in (60 + shift..1150).step_by(40).enumerate() {
            image.fill_solid(&Rectangle::new(Point::new(40, y), Size::new(600, 24)), Gray4::new((i % 16) as u8)).unwrap();
            for x in (50..640).step_by(37) {
                image.fill_solid(&Rectangle::new(Point::new(x, y + 3), Size::new(5, 17)), Gray4::WHITE).unwrap();
            }
        }
    }
    (old, new)
}

#[test]
fn word_frames_match_the_bytewise_frames() {
    let mut rng = Rng(3);
    let (mut old, mut new) = (Gray::new(), Gray::new());
    let (mut mo, mut mn) = (Model::new(), Model::new());
    paint(&mut old, &mut mo, &mut rng);
    paint(&mut new, &mut mn, &mut rng);
    // White staying white over a band of rows, so Skip::White has work.
    for image in [&mut old, &mut new] {
        image.fill_solid(&Rectangle::new(Point::new(0, 0), Size::new(WIDTH, 300)), Gray4::WHITE).unwrap();
    }
    let (text_old, text_new) = text_pages();
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let images = [("random", &old, &new), ("text", &text_old, &text_new), ("same", &text_new, &text_new)];
    let ranges = [0..GATE_ROWS, 43..643, 300..380, 683..684, 1..2];
    let cases = [
        (&waveform::GC16[..], Skip::Nothing, 0..CHUNKS),
        (&waveform::GC16[..], Skip::White, 0..CHUNKS),
        (&waveform::GC16_FAST[..], Skip::Nothing, 0..CHUNKS),
        // A tap's region, across a mask word boundary.
        (&waveform::GC16_FAST[..], Skip::Nothing, 20..40),
    ];
    for (name, old, new) in images {
        for rows in ranges.clone() {
            for (wf, skip, chunks) in cases.clone() {
                let active = old.active(new, rows.clone(), chunks.clone(), skip);
                let (drives, whites) = active_bytewise(old, new, rows.clone(), chunks, skip);
                let join = |m: &[u32; MASK_WORDS]| m.iter().rev().fold(0u128, |all, &w| all << 32 | u128::from(w));
                assert_eq!(active.drive.iter().map(join).collect::<Vec<_>>(), drives, "{name} {rows:?} {skip:?} drive");
                assert_eq!(active.white.iter().map(join).collect::<Vec<_>>(), whites, "{name} {rows:?} {skip:?} white");
                // A few phases each, on a frame of junk so untouched bytes show.
                for phase in wf.iter().step_by(5) {
                    pairs.build(phase, skip);
                    let mut words = vec![[0xA5A5_A5A5u32; ROW_WORDS]; GATE_ROWS];
                    old.phase_frame(new, &pairs, &active, &mut words, rows.clone());
                    let mut bytes = vec![0xA5u8; FRAME_BYTES];
                    for (i, row) in rows.clone().enumerate() {
                        phase_row_bytewise(old, new, &pairs, drives[i], whites[i], row, &mut bytes);
                    }
                    assert!(bytemuck::cast_slice::<FrameRow, u8>(&words) == &bytes[..], "{name} {rows:?} {skip:?}");
                }
            }
        }
    }
}

#[test]
fn frame_rows_needs_a_whole_aligned_frame() {
    let mut words = vec![0u32; FRAME_BYTES / 4 + 1];
    let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut words);
    assert_eq!(frame_rows(&mut bytes[..FRAME_BYTES]).map(|rows| rows.len()), Some(GATE_ROWS));
    assert!(frame_rows(&mut bytes[1..=FRAME_BYTES]).is_none(), "misaligned");
    assert!(frame_rows(&mut bytes[..FRAME_BYTES - 4]).is_none(), "short");
}

/// A page turn of black text on white: lines of glyph-sized black bars,
/// the old page shifted by 20 px so every black and white pair occurs.
fn black_text_pages() -> (Gray, Gray) {
    let (mut old, mut new) = (Gray::new(), Gray::new());
    for (image, shift) in [(&mut new, 0), (&mut old, 20)] {
        for y in (60 + shift..1150).step_by(40) {
            for x in (40..640).step_by(9) {
                image.fill_solid(&Rectangle::new(Point::new(x, y), Size::new(5, 24)), Gray4::BLACK).unwrap();
            }
        }
    }
    (old, new)
}

#[test]
fn driven_phases_skip_the_no_op_lead_in_and_tail() {
    let fast = &waveform::GC16_FAST[..];
    let all = || (0..GATE_ROWS, 0..CHUNKS);
    // Black text: black to white starts at phase 16; phase 35 drives nothing.
    let (old, new) = black_text_pages();
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &old, &new, rows, chunks, 0), 16..35);
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &old, &new, rows, chunks, 1), 15..35);
    // A lead past phase 0 stops there.
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &old, &new, rows, chunks, 20), 0..35);
    // An empty box drives nothing.
    assert_eq!(driven_phases(fast, &old, &new, 0..0, 0..CHUNKS, 1), 36..36);
    assert_eq!(driven_phases(fast, &old, &new, 0..GATE_ROWS, 5..5, 1), 36..36);
    // The same page again: only the reinforcement of black and white.
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &new, &new, rows, chunks, 1), 32..35);
    // All white, nothing changes: white is reinforced in phases 33 and 34.
    let white = Gray::new();
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &white, &white, rows, chunks, 0), 33..35);
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &white, &white, rows, chunks, 1), 32..35);
    // Every gray: a pixel going to a light gray drives phase 1, so the lead
    // reaches phase 0. The scan stops early here and must still find the end.
    let (old, new) = text_pages();
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &old, &new, rows, chunks, 0), 1..35);
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &old, &new, rows, chunks, 1), 0..35);
    // A gray that stays the same is never driven: nothing to do.
    let mut flat = Gray::new();
    flat.fill_solid(&Rectangle::new(Point::zero(), Size::new(WIDTH, HEIGHT)), Gray4::new(1)).unwrap();
    let (rows, chunks) = all();
    assert_eq!(driven_phases(fast, &flat, &flat, rows, chunks, 1), 36..36);
    // Only the box counts: a small change in a white box.
    let mut dot = Gray::new();
    dot.fill_solid(&Rectangle::new(Point::new(5, 5), Size::new(9, 9)), Gray4::BLACK).unwrap();
    assert_eq!(driven_phases(fast, &white, &dot, 670..679, 0..1, 1), 20..35);
    assert_eq!(driven_phases(fast, &white, &dot, 0..600, 0..CHUNKS, 1), 32..35);
}

/// A page with every gray (`text_pages`, as anti-aliased text has): the
/// trimmed GC16 starts at phase 0, `ALIGNED` at its erase cut (phase 12,
/// where the tail to these pages' level 13 edges starts too) less the lead
/// phase. Black and white pages are the same in both.
#[test]
fn aligned_starts_a_gray_page_at_its_cut() {
    let all = || (0..GATE_ROWS, 0..CHUNKS);
    let (old, new) = text_pages();
    let ((rows, chunks), (rows2, chunks2)) = (all(), all());
    assert_eq!(driven_phases(&waveform::GC16_FAST, &old, &new, rows, chunks, 1), 0..35);
    assert_eq!(driven_phases(&waveform::ALIGNED, &old, &new, rows2, chunks2, 1), 11..35);
    let (old, new) = black_text_pages();
    let ((rows, chunks), (rows2, chunks2)) = (all(), all());
    assert_eq!(driven_phases(&waveform::ALIGNED, &old, &new, rows, chunks, 1), driven_phases(&waveform::GC16_FAST, &old, &new, rows2, chunks2, 1));
}

/// `STRONG_BLACK` and `REDRIVE_BLACK` scan the phases `ALIGNED` does on a
/// page with every gray and on a black and white one: their longer runs start
/// inside the scan.
#[test]
fn the_stronger_tables_add_no_phases_to_a_page() {
    let range = |table: &[waveform::Phase], (old, new): &(Gray, Gray)| driven_phases(table, old, new, 0..GATE_ROWS, 0..CHUNKS, 1);
    let (gray, black) = (text_pages(), black_text_pages());
    for table in [&waveform::ALIGNED, &waveform::STRONG_BLACK, &waveform::REDRIVE_BLACK] {
        assert_eq!((range(table, &gray), range(table, &black)), (11..35, 15..35));
    }
}

/// The phase a tap of `old` to `new` starts on with `table`, over the
/// region the firmware drives: the changed box with `tap_region`'s margin.
fn tap_start(table: &[waveform::Phase], old: &Gray, new: &Gray) -> usize {
    let rows = old.changed_rows(new).expect("the images differ");
    let chunks = old.changed_chunks(new, rows.clone());
    let (rows, chunks) = tap_region(rows, chunks);
    first_phase(table, old, new, rows, chunks)
}

/// A row of glyph edges on paper: one 1 px column of each UI luma, 0 to 15,
/// at `x`, or with every luma `k` swapped for `15 - k` (the chosen option of
/// a button group: paper becomes black, black text paper, edges flip).
fn edge_row(x: i32, inverted: bool) -> Gray {
    let mut image = Gray::new();
    for k in 0..16u8 {
        let luma = if inverted { 15 - k } else { k };
        image.fill_solid(&Rectangle::new(Point::new(x + i32::from(k), 100), Size::new(1, 30)), Gray4::new(luma)).unwrap();
    }
    image
}

/// The earliest phase a tap that inverts a row of anti-aliased text may
/// start on. A tap scans from there to the table's end (36 phases), each
/// 12 ms or more, so 12 means 24 phases, about 290 ms: what `ALIGNED` gives.
const TAP_INVERT_FIRST_PHASE: usize = 12;

/// Taps on anti-aliased UI text with the trimmed GC16 and with `ALIGNED`,
/// each start phase from the tables. The tap table must start an inverted
/// row no earlier than `TAP_INVERT_FIRST_PHASE`.
#[test]
fn taps_on_gray_text_start_late_with_the_tap_table() {
    let (fast, aligned) = (&waveform::GC16_FAST[..], &waveform::ALIGNED[..]);
    let both = |old: &Gray, new: &Gray| (tap_start(fast, old, new), tap_start(aligned, old, new));
    let (white, mut black) = (Gray::new(), Gray::new());
    black.fill_solid(&Rectangle::new(Point::new(100, 100), Size::new(40, 30)), Gray4::BLACK).unwrap();
    // Black and white: white to black at 21, black to white at 16, in both.
    assert_eq!(both(&white, &black), (21, 21));
    assert_eq!(both(&black, &white), (16, 16));
    // An inverted row: luma 1 (level 1) to luma 14 (level 13) starts at 1
    // in the trimmed GC16, 35 phases; `ALIGNED` cuts its erase, so 12.
    let (row, inverted) = (edge_row(100, false), edge_row(100, true));
    assert_eq!(both(&row, &inverted), (1, TAP_INVERT_FIRST_PHASE));
    assert_eq!(both(&inverted, &row), (1, TAP_INVERT_FIRST_PHASE));
    // A label that changes: its old edges go to white, the faintest (luma
    // 14, level 13) from phase 8 in the trimmed GC16 and 12 in `ALIGNED`,
    // where its erase is cut; the new edges come from white, which has no
    // erase: 12 in both.
    let mut faint = Gray::new();
    faint.fill_solid(&Rectangle::new(Point::new(100, 100), Size::new(1, 30)), Gray4::new(14)).unwrap();
    assert_eq!(both(&faint, &white), (8, 12));
    assert_eq!(both(&white, &faint), (12, 12));
    assert_eq!(both(&edge_row(100, false), &edge_row(120, false)), (8, 12));
    // The firmware's tap table.
    assert!(tap_start(waveform::TAP, &row, &inverted) >= TAP_INVERT_FIRST_PHASE);
}
