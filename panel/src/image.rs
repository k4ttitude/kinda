//! A 16-gray portrait image (684×1216) that the UI draws on, and the panel
//! frames that turn one image into another through a waveform.
//!
//! Panel layout: a gate row runs top to bottom in portrait, so portrait y is
//! the pixel within a panel row and portrait x picks the gate row, counted
//! from the right edge. Grays are stored as the UI draws them and as the
//! waveforms count them: 0 is black, 15 white.

use alloc::{boxed::Box, vec, vec::Vec};
use core::ops::{Deref, DerefMut, Range};

use embedded_graphics::{
    pixelcolor::{Gray4, GrayColor},
    prelude::*,
    primitives::Rectangle,
};

use crate::{FrameRow, GATE_ROWS, ROW_BYTES, ROW_PIXELS, waveform::Phase};

/// Portrait width: one pixel per gate row.
pub const WIDTH: u32 = GATE_ROWS as u32;
/// Portrait height: the pixels of one gate row.
pub const HEIGHT: u32 = ROW_PIXELS as u32;
/// Bytes of one gate row here, two pixels a byte (first in the high nibble).
const GRAY_ROW_BYTES: usize = ROW_PIXELS / 2;
/// Size of the image buffer.
const BYTES: usize = GATE_ROWS * GRAY_ROW_BYTES;
/// The same in 32-bit words.
const GRAY_ROW_WORDS: usize = GRAY_ROW_BYTES / 4;
const WORDS: usize = BYTES / 4;
const _: () = assert!(GRAY_ROW_BYTES.is_multiple_of(4));
// A frame byte holds 4 pixels: two image bytes.
const _: () = assert!(ROW_PIXELS.is_multiple_of(4) && ROW_BYTES * 2 == GRAY_ROW_BYTES);

const WHITE: u8 = 0xFF;

/// The waveform level that shows each UI luma (0 black .. 15 white) at the
/// gray it means. The panel's levels aren't even: a flatbed scan of a GC16
/// ramp put level 3 at 22% of the way from black to paper, 5 at 40%, 7 at 62%
/// and 10 at 86% (CrossPoint's `kInkLevel`, measured on this panel). So a
/// luma of 3 (20%) is level 3, 6 (40%) level 5, 11 (73%) level 8.
pub const LEVEL: [u8; 16] = [0, 1, 2, 3, 4, 4, 5, 6, 6, 7, 8, 8, 9, 10, 13, 15];

/// Four bits per pixel in panel order (gate row, then pixel).
pub struct Gray {
    pixels: Pixels,
}

/// The image bytes, stored as `u32` words so that `active` and `phase_row`
/// read whole words at aligned addresses (one `lw`, where an unaligned
/// `[u8; 4]` read is four byte loads on this RISC-V). It derefs to the bytes
/// in memory order. Word `i` covers bytes `4i..4i + 4`: read with
/// `u32::from_le`, byte `4i + k` is bits `8k..8k + 8`.
struct Pixels(Box<[u32; WORDS]>);

impl Deref for Pixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0[..])
    }
}

impl DerefMut for Pixels {
    fn deref_mut(&mut self) -> &mut [u8] {
        bytemuck::cast_slice_mut(&mut self.0[..])
    }
}

impl Default for Gray {
    fn default() -> Self {
        Self::new()
    }
}

impl Gray {
    /// A white image, on the heap (416 KB).
    pub fn new() -> Self {
        let words = vec![u32::from_ne_bytes([WHITE; 4]); WORDS].into_boxed_slice();
        Self { pixels: Pixels(words.try_into().expect("length is WORDS")) }
    }

    /// Makes every pixel white.
    pub fn clear_white(&mut self) {
        self.pixels.fill(WHITE);
    }

    /// The image bytes in panel order (two pixels a byte, gate row after
    /// gate row), for host tools that save or compare images.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.pixels
    }

    fn rows(&self) -> &[[u8; GRAY_ROW_BYTES]] {
        self.pixels.as_chunks::<GRAY_ROW_BYTES>().0
    }

    /// The gate rows as the stored words, each `[u32; 2]` one 16-pixel chunk.
    fn word_rows(&self) -> &[[[u32; CHUNK_WORDS]; CHUNKS]] {
        self.pixels.0.as_chunks::<CHUNK_WORDS>().0.as_chunks::<CHUNKS>().0
    }

    /// The gate rows where `self` and `other` differ, first to last; `None`
    /// when they are the same.
    pub fn changed_rows(&self, other: &Gray) -> Option<Range<usize>> {
        let differs = |(a, b): (&[u8; GRAY_ROW_BYTES], &[u8; GRAY_ROW_BYTES])| a != b;
        let pairs = || self.rows().iter().zip(other.rows());
        let first = pairs().position(differs)?;
        let last = GATE_ROWS - 1 - pairs().rev().position(differs)?;
        Some(first..last + 1)
    }

    /// The 16-pixel chunks, first to last, where `self` and `next` differ
    /// in gate rows `rows` (from `changed_rows`); empty when they don't. With
    /// the rows it is one box, so two distant changes give a large one.
    #[must_use]
    pub fn changed_chunks(&self, next: &Gray, rows: Range<usize>) -> Range<usize> {
        let (mut first, mut end) = (CHUNKS, 0);
        for (old, new) in self.word_rows()[rows.clone()].iter().zip(&next.word_rows()[rows]) {
            if old == new {
                continue;
            }
            for (c, (o, n)) in old.iter().zip(new).enumerate() {
                if o != n {
                    first = first.min(c);
                    end = end.max(c + 1);
                }
            }
        }
        first.min(end)..end
    }

    /// Copies `rows` of `other` into this image.
    pub fn copy_rows(&mut self, other: &Gray, rows: Range<usize>) {
        let bytes = rows.start * GRAY_ROW_BYTES..rows.end * GRAY_ROW_BYTES;
        self.pixels[bytes.clone()].copy_from_slice(&other.pixels[bytes]);
    }

    /// Which 16-pixel chunks of each gate row in `rows` an update from
    /// `self` to `next` must drive, out of `chunks` (`0..CHUNKS` for the
    /// whole row). Chunks outside `chunks` and chunks it may skip (`skip`)
    /// stay no-ops in every frame, which saves reading them from PSRAM once
    /// per phase. For GC16, chunks that are white before and after get a
    /// frame byte that doesn't depend on the image, so they aren't read
    /// either.
    pub fn active(&self, next: &Gray, rows: Range<usize>, chunks: Range<usize>, skip: Skip) -> Active {
        let old_rows = &self.word_rows()[rows.clone()];
        let new_rows = &next.word_rows()[rows];
        let mut region = [0u32; MASK_WORDS];
        for c in chunks.clone() {
            region[c / 32] |= 1 << (c % 32);
        }
        let mut active = Active { drive: Vec::with_capacity(old_rows.len()), white: Vec::with_capacity(old_rows.len()) };
        for (old, new) in old_rows.iter().zip(new_rows) {
            // Only the region's chunks: a narrow tap reads a few words a row.
            let mut stays_white = [0u32; MASK_WORDS];
            for (c, (o, n)) in chunks.clone().zip(old[chunks.clone()].iter().zip(&new[chunks.clone()])) {
                stays_white[c / 32] |= u32::from(o[0] & o[1] & n[0] & n[1] == u32::MAX) << (c % 32);
            }
            let drive = core::array::from_fn(|w| region[w] & !stays_white[w]);
            let white = match skip {
                Skip::Nothing => stays_white,
                Skip::White => [0; MASK_WORDS],
            };
            active.drive.push(drive);
            active.white.push(white);
        }
        active
    }

    /// Writes the active chunks of frame rows `rows` for one waveform phase
    /// going from `self` to `next`, through `pairs` built for that phase.
    /// `active` comes from `Gray::active` for these rows. Everything else in
    /// the frame (all `GATE_ROWS` rows) is left as it is.
    pub fn phase_frame(&self, next: &Gray, pairs: &PairTable, active: &Active, frame: &mut [FrameRow], rows: Range<usize>) {
        assert_eq!(frame.len(), GATE_ROWS);
        for (i, dst) in rows.clone().zip(&mut frame[rows.clone()]) {
            self.phase_row(next, pairs, active, rows.start, i, dst);
        }
    }

    /// One gate row of `phase_frame`: row `row` (in the range `active` was
    /// made for, starting at `first`) into `dst`.
    ///
    /// Each 16-pixel chunk is two image words in, one frame word out. The
    /// masks are walked a `u32` at a time: on this 32-bit core a `u128`
    /// shift and `trailing_zeros` cost as much as the table lookups.
    pub fn phase_row(&self, next: &Gray, pairs: &PairTable, active: &Active, first: usize, row: usize, dst: &mut FrameRow) {
        let table = &pairs.0;
        let (old, new) = (&self.word_rows()[row], &next.word_rows()[row]);
        let (drive, white) = (&active.drive[row - first], &active.white[row - first]);
        // Two white pixels staying white, then four, then a frame word of them.
        let white2 = u32::from(table[0xFFFF]);
        let white_word = (white2 << 4 | white2) * 0x0101_0101;
        for (w, (&drive_bits, &white_bits)) in drive.iter().zip(white).enumerate() {
            let mut bits = white_bits;
            while bits != 0 {
                let c = 32 * w + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if let Some(d) = dst.get_mut(c) {
                    *d = white_word;
                }
            }
            let mut bits = drive_bits;
            while bits != 0 {
                let c = 32 * w + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                // `Active` only sets bits below `CHUNKS`.
                let (Some(d), Some(o), Some(n)) = (dst.get_mut(c), old.get(c), new.get(c)) else { continue };
                *d = (chunk_codes(table, o[0], n[0]) | chunk_codes(table, o[1], n[1]) << 16).to_le();
            }
        }
    }
}

/// The two frame bytes (low byte first) for 8 pixels: the old and new image
/// words that hold them, as stored. Frame byte `k` is image byte `2k`'s two
/// codes over image byte `2k + 1`'s.
// Always inlined, so the 8 table loads stay in `phase_row`'s chunk loop
// (checked with llvm-objdump).
#[inline(always)]
fn chunk_codes(table: &[u8; 65536], old: u32, new: u32) -> u32 {
    let (o, n) = (u32::from_le(old), u32::from_le(new));
    // The table indices, `old << 8 | new`, two to a word: image bytes 0 and
    // 2 in `even` (low half, high half), bytes 1 and 3 in `odd`.
    let even = (o & 0x00FF_00FF) << 8 | (n & 0x00FF_00FF);
    let odd = (o & 0xFF00_FF00) | (n >> 8 & 0x00FF_00FF);
    let code = |i: u32| u32::from(table[i as usize]);
    (code(even & 0xFFFF) << 4 | code(odd & 0xFFFF)) | (code(even >> 16) << 4 | code(odd >> 16)) << 8
}

/// Pixels per chunk of `Gray::active`, the image words they take, and the
/// chunks in a gate row. A chunk is one frame word.
pub const CHUNK_PIXELS: usize = 16;
const CHUNK_WORDS: usize = CHUNK_PIXELS / 8;
pub const CHUNKS: usize = ROW_PIXELS / CHUNK_PIXELS;
const _: () = assert!(ROW_PIXELS.is_multiple_of(CHUNK_PIXELS) && CHUNKS * CHUNK_WORDS == GRAY_ROW_WORDS);
const _: () = assert!(CHUNKS * 4 == ROW_BYTES);
/// `u32` mask words per gate row, one bit per chunk.
const MASK_WORDS: usize = CHUNKS.div_ceil(32);

/// Gate rows a tap's region reaches past the change on either side.
const TAP_MARGIN_ROWS: usize = 16;

/// A tap's region: the changed gate rows and chunks with a margin of
/// unchanged paper round them (`TAP_MARGIN_ROWS`, one chunk), so the edge
/// between driven and untouched paper sits away from what changed.
#[must_use]
pub fn tap_region(rows: Range<usize>, chunks: Range<usize>) -> (Range<usize>, Range<usize>) {
    let rows = rows.start.saturating_sub(TAP_MARGIN_ROWS)..(rows.end + TAP_MARGIN_ROWS).min(GATE_ROWS);
    let chunks = chunks.start.saturating_sub(1)..(chunks.end + 1).min(CHUNKS);
    (rows, chunks)
}

/// The first phase of `waveform` that drives any pixel of the box `rows` ×
/// `chunks` from its gray in `old` to its gray in `new`. An update of that
/// box can start there: the phases before it are no-ops for every pixel in
/// it. `waveform.len()` when no phase drives any of them.
///
/// For the trimmed GC16, black to white starts at phase 16 and white to
/// black at 21; a pixel going to or from a gray may need earlier phases.
#[must_use]
pub fn first_phase(waveform: &[Phase], old: &Gray, new: &Gray, rows: Range<usize>, chunks: Range<usize>) -> usize {
    // The first phase that drives each (from, to), `from << 4 | to`.
    let first: [usize; 256] = core::array::from_fn(|i| {
        let (from, to) = (i >> 4, i & 15);
        waveform.iter().position(|p| (p[to][from / 4] >> (6 - 2 * (from % 4))) & 0b11 != 0).unwrap_or(waveform.len())
    });
    let mut best = waveform.len();
    for (o, n) in old.word_rows()[rows.clone()].iter().zip(&new.word_rows()[rows]) {
        for (o, n) in o[chunks.clone()].iter().zip(&n[chunks.clone()]) {
            // Paper that stays white, most of a page: one lookup for the chunk.
            if o[0] & o[1] & n[0] & n[1] == u32::MAX {
                best = best.min(first[0xFF]);
                continue;
            }
            // Byte order doesn't matter for the minimum.
            for (o, n) in o.iter().zip(n) {
                for (o, n) in o.to_ne_bytes().into_iter().zip(n.to_ne_bytes()) {
                    let (o, n) = (usize::from(o), usize::from(n));
                    best = best.min(first[(o & 0xF0) | n >> 4]).min(first[(o & 0x0F) << 4 | (n & 0x0F)]);
                }
            }
        }
    }
    best
}

/// The phases of `waveform` an update of the box `rows` × `chunks` from
/// `old` to `new` needs: from `lead` phases before the first that drives
/// any of its pixels (see `first_phase`), or phase 0, to the last that
/// drives one. The phases after it are no-ops for every pixel in the box.
/// Empty, at `waveform.len()`, when no phase drives any of them.
///
/// For the trimmed GC16 (36 phases), a page of black and white drives
/// phases 16 to 34, the last two only to reinforce pixels that stay black
/// or white. A pixel going to a light gray needs phase 1, so an
/// anti-aliased page drives phases 1 to 34.
///
/// The scan stops once the range can't grow: once the start, less `lead`,
/// reaches 0 and the end reaches the widest pair's end. On an anti-aliased
/// page that is within the first lines of text, so the update doesn't wait
/// for a read of both images. Taps use `first_phase`, which tracks only the
/// start.
#[must_use]
pub fn driven_phases(waveform: &[Phase], old: &Gray, new: &Gray, rows: Range<usize>, chunks: Range<usize>, lead: usize) -> Range<usize> {
    let len = waveform.len();
    let drives = |p: &Phase, i: usize| {
        let (from, to) = (i >> 4, i & 15);
        (p[to][from / 4] >> (6 - 2 * (from % 4))) & 0b11 != 0
    };
    // Per (from, to), `from << 4 | to`: the first phase that drives it, and
    // the end of the last (0 for a pair no phase drives).
    let first: [usize; 256] = core::array::from_fn(|i| waveform.iter().position(|p| drives(p, i)).unwrap_or(len));
    let end: [usize; 256] = core::array::from_fn(|i| waveform.iter().rposition(|p| drives(p, i)).map_or(0, |l| l + 1));
    let widest_end = end.iter().copied().max().unwrap_or(0);
    // The range so far, as (first phase, end). `add` takes it as a
    // parameter: a closure that captured it mutably would hold the borrow
    // until its last call, and the early exit reads it between calls.
    let mut span = (len, 0);
    let add = |span: &mut (usize, usize), i: usize| {
        if let (Some(&f), Some(&e)) = (first.get(i), end.get(i)) {
            *span = (span.0.min(f), span.1.max(e));
        }
    };
    for (o, n) in old.word_rows()[rows.clone()].iter().zip(&new.word_rows()[rows]) {
        for (o, n) in o[chunks.clone()].iter().zip(&n[chunks.clone()]) {
            // Paper that stays white, most of a page: one lookup for the chunk.
            if o[0] & o[1] & n[0] & n[1] == u32::MAX {
                add(&mut span, 0xFF);
                continue;
            }
            // Byte order doesn't matter for the range.
            for (o, n) in o.iter().zip(n) {
                for (o, n) in o.to_ne_bytes().into_iter().zip(n.to_ne_bytes()) {
                    let (o, n) = (usize::from(o), usize::from(n));
                    add(&mut span, (o & 0xF0) | n >> 4);
                    add(&mut span, (o & 0x0F) << 4 | (n & 0x0F));
                }
            }
        }
        if span.0 <= lead && span.1 == widest_end {
            break;
        }
    }
    let (start, stop) = span;
    if start >= stop {
        return len..len;
    }
    start.saturating_sub(lead)..stop
}

/// The chunks an update drives, per gate row (bit `c % 32` of word `c / 32`
/// for pixels `16c..16c + 16`): `drive` from the images, `white` (GC16 only)
/// white before and after, the same frame word everywhere.
pub struct Active {
    drive: Vec<[u32; MASK_WORDS]>,
    white: Vec<[u32; MASK_WORDS]>,
}

impl Active {
    /// The chunks `phase_row` computes from the images, over all its rows.
    /// Each costs about the same, so a phase's rebuild time follows this.
    #[must_use]
    pub fn driven_chunks(&self) -> u32 {
        self.drive.iter().flatten().map(|w| w.count_ones()).sum()
    }

    /// The chunks `phase_row` fills with the fixed white word.
    #[must_use]
    pub fn white_chunks(&self) -> u32 {
        self.white.iter().flatten().map(|w| w.count_ones()).sum()
    }
}

/// Which pixels an update leaves alone, so it needn't compute them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// Drive every pixel (GC16 after anything but a clear).
    Nothing,
    /// Leave pixels that stay white alone: right after a clear to white.
    White,
}

/// For one phase: two pixels' old grays (one image byte) and new grays (the
/// other byte), `old << 8 | new`, to their two codes (first pixel in bits
/// 3:2). 64 KB, kept in internal RAM. It halves the cost of a frame against
/// looking each pixel up in a 256-entry table.
pub struct PairTable(pub [u8; 65536]);

impl PairTable {
    /// Fills the table for `phase`, with no drive for the pixels `skip`
    /// leaves alone. `active` skips whole chunks; this skips them inside the
    /// chunks it drives, so a skipped pixel next to a changed one stays put
    /// (a white pixel next to a changed one in the first update).
    pub fn build(&mut self, phase: &Phase, skip: Skip) {
        // The code for each (from, to), `from << 4 | to`.
        let mut code = [0u8; 256];
        for (i, c) in code.iter_mut().enumerate() {
            let (from, to) = (i >> 4, i & 15);
            let skipped = match skip {
                Skip::Nothing => false,
                Skip::White => from == 15 && to == 15,
            };
            *c = if skipped { 0 } else { (phase[to][from / 4] >> (6 - 2 * (from % 4))) & 0b11 };
        }
        // Each old byte's row is 16 runs of 16: the first pixel's code
        // (`new >> 4`) is the same along a run, the second's repeats per run.
        for (old, row) in self.0.as_chunks_mut::<256>().0.iter_mut().enumerate() {
            let hi: [u8; 16] = core::array::from_fn(|n| code[(old & 0xF0) | n] << 2);
            let lo: [u8; 16] = core::array::from_fn(|n| code[(old & 0x0F) << 4 | n]);
            for (run, &h) in row.as_chunks_mut::<16>().0.iter_mut().zip(&hi) {
                *run = lo.map(|l| l | h);
            }
        }
    }
}

impl OriginDimensions for Gray {
    fn size(&self) -> Size {
        Size::new(WIDTH, HEIGHT)
    }
}

impl DrawTarget for Gray {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(p.x), usize::try_from(p.y)) else { continue };
            if x >= GATE_ROWS || y >= ROW_PIXELS {
                continue;
            }
            // Gate row 0 is the right edge in portrait.
            let byte = &mut self.pixels[(GATE_ROWS - 1 - x) * GRAY_ROW_BYTES + y / 2];
            let level = LEVEL[usize::from(color.luma())];
            *byte = if y % 2 == 0 { (*byte & 0x0F) | level << 4 } else { (*byte & 0xF0) | level };
        }
        Ok(())
    }

    /// Byte at a time: a rectangle is a run of bytes in each gate row.
    fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Self::Error> {
        let area = area.intersection(&self.bounding_box());
        let Some(end) = area.bottom_right() else { return Ok(()) };
        let (y0, y1) = (area.top_left.y as usize, end.y as usize);
        let luma = LEVEL[usize::from(color.luma())];
        let both = luma << 4 | luma;
        for x in area.top_left.x..=end.x {
            let row = &mut self.pixels[(GATE_ROWS - 1 - x as usize) * GRAY_ROW_BYTES..][..GRAY_ROW_BYTES];
            // Odd first pixel and even last pixel are half bytes.
            let mut a = y0;
            if a % 2 == 1 {
                row[a / 2] = (row[a / 2] & 0xF0) | luma;
                a += 1;
            }
            let mut b = y1 + 1;
            if b % 2 == 1 && b > a {
                b -= 1;
                row[b / 2] = (row[b / 2] & 0x0F) | luma << 4;
            }
            if b > a {
                row[a / 2..b / 2].fill(both);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

/// The shortest period between phase starts that lets the next frame be
/// rewritten behind the scan, with every phase driving equally long.
///
/// `row_done[i]` is the time from the start of a frame build to the end of
/// row `first + i` (µs), measured on a build that didn't wait. During a
/// scan, row `r` can be rewritten only once the LCD has sent it, at
/// `(r + 3) × row_us`; the rewrite of the remaining rows then takes as long
/// as it did in the measured build. The period also covers a whole scan
/// (`scan_us`) plus `spare_us`, the time the input poller gets per phase.
pub fn phase_period(row_done: &[u32], first: usize, row_us: f32, scan_us: u32, spare_us: u32) -> u32 {
    let total = row_done.last().copied().unwrap_or(0);
    let mut before = 0;
    let mut need = 0u32;
    for (i, &done) in row_done.iter().enumerate() {
        let due = ((first + i + 3) as f32 * row_us) as u32;
        need = need.max(due + (total - before));
        before = done;
    }
    // A margin for the table build at the start of each rewrite and for timing jitter.
    (need + need / 16 + 300).max(scan_us + spare_us)
}
