//! The first pass of a progressive JPEG, decoded alone: one gray value for
//! each 8 × 8 block, a picture at an eighth of the size.
//!
//! A progressive JPEG sends the whole picture several times, each pass
//! adding detail, so a full decoder keeps every coefficient of every block
//! until the last pass: about 2 bytes a pixel for each colour channel, 21 MB
//! for a 1527 × 2291 cover, more than Kinda's decode budget. The first pass
//! (spectral selection 0 to 0) holds only each block's DC coefficient, its
//! average brightness. Decoding that pass for the luma channel needs a few
//! hundred KB, and the result is enough for the library and home covers.
//!
//! Follows ITU T.81 (the JPEG standard): F.2.2.3 for Huffman decoding,
//! F.2.2.1 for the sign extension, G.1.2.1 for DC scans.

use alloc::vec::Vec;

use super::{CoverError, Luma};

/// The largest first-pass picture, in blocks: a 64 MP source. Bigger isn't a
/// cover.
const MAX_BLOCKS: usize = 1 << 20;
/// Zero bytes the bit reader may make up past the scan's end before the data
/// counts as cut short (a scan's last code can need a few).
const MAX_PADDING: u32 = 4;

/// A Huffman table, in the form T.81 F.2.2.3 decodes with.
#[derive(Clone, Debug)]
struct Huffman {
    /// For each code length 1 to 16 (index 0 unused): the largest code, or
    /// -1 for none; the smallest code; and where its values start.
    max: [i32; 17],
    min: [i32; 17],
    first: [usize; 17],
    values: Vec<u8>,
}

impl Huffman {
    /// A DHT table from its 16 counts and its values.
    fn new(counts: &[u8], values: &[u8]) -> Result<Self, CoverError> {
        let mut table = Self { max: [-1; 17], min: [0; 17], first: [0; 17], values: values.to_vec() };
        let (mut code, mut k) = (0i32, 0usize);
        for (len, &count) in (1..=16).zip(counts) {
            let count = usize::from(count);
            *table.first.get_mut(len).ok_or(CoverError::Bad)? = k;
            *table.min.get_mut(len).ok_or(CoverError::Bad)? = code;
            // Fits: at most 256 codes.
            code += count as i32;
            k += count;
            if count > 0 {
                *table.max.get_mut(len).ok_or(CoverError::Bad)? = code - 1;
            }
            // More codes than this length has room for: a damaged table.
            if code > 1 << len {
                return Err(CoverError::Bad);
            }
            code <<= 1;
        }
        (k == values.len()).then_some(table).ok_or(CoverError::Bad)
    }

    /// The next value: reads a code bit by bit until it's one of a length.
    fn decode(&self, bits: &mut Bits<'_>) -> Result<u8, CoverError> {
        let mut code = bits.read(1)?;
        for len in 1..=16 {
            let (Some(&max), Some(&min), Some(&first)) = (self.max.get(len), self.min.get(len), self.first.get(len)) else {
                return Err(CoverError::Bad);
            };
            if code <= max {
                let at = first + usize::try_from(code - min).map_err(|_| CoverError::Bad)?;
                return self.values.get(at).copied().ok_or(CoverError::Bad);
            }
            code = (code << 1) | bits.read(1)?;
        }
        Err(CoverError::Bad)
    }
}

/// Reads the entropy-coded bits of a scan: a 0xFF data byte is stuffed as
/// FF 00, and a marker (FF xx) ends the data; past it, zeros (T.81 F.2.2.5).
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    acc: u32,
    count: u32,
    /// Zero bytes made up past a marker or the end.
    padded: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0, acc: 0, count: 0, padded: 0 }
    }

    /// The next `n` bits (at most 16), most significant first.
    fn read(&mut self, n: u32) -> Result<i32, CoverError> {
        while self.count < n {
            let byte = match (self.data.get(self.at), self.data.get(self.at + 1)) {
                (Some(&0xFF), Some(&0x00)) => {
                    self.at += 2;
                    0xFF
                }
                // A marker, or the end: zeros, and count them.
                (Some(&0xFF) | None, _) => {
                    self.padded += 1;
                    if self.padded > MAX_PADDING {
                        return Err(CoverError::Bad);
                    }
                    0
                }
                (Some(&byte), _) => {
                    self.at += 1;
                    byte
                }
            };
            self.acc = (self.acc << 8) | u32::from(byte);
            self.count += 8;
        }
        self.count -= n;
        // Fits: n is at most 16 bits.
        Ok(((self.acc >> self.count) & ((1 << n) - 1)) as i32)
    }

    /// After a restart interval: drops the bits left in the byte and steps
    /// over the RSTn marker that must come next.
    fn restart(&mut self) -> Result<(), CoverError> {
        self.acc = 0;
        self.count = 0;
        self.padded = 0;
        match (self.data.get(self.at), self.data.get(self.at + 1)) {
            (Some(&0xFF), Some(0xD0..=0xD7)) => {
                self.at += 2;
                Ok(())
            }
            _ => Err(CoverError::Bad),
        }
    }
}

/// The T.81 F.2.2.1 sign extension: `s` bits of a DC difference. An 8-bit
/// JPEG's DC categories go up to 11 (T.81 table F.1).
fn extend(bits: &mut Bits<'_>, s: u8) -> Result<i32, CoverError> {
    match s {
        0 => Ok(0),
        1..=11 => {
            let n = u32::from(s);
            let v = bits.read(n)?;
            Ok(if v < 1 << (n - 1) { v - (1 << n) + 1 } else { v })
        }
        _ => Err(CoverError::Bad),
    }
}

#[derive(Clone, Copy, Debug)]
struct Component {
    id: u8,
    /// Sampling factors, 1 to 4.
    h: usize,
    v: usize,
    /// Its quantization table.
    tq: usize,
}

/// Decodes the first (DC) pass of progressive JPEG `data` to one luma byte
/// per block.
pub(super) fn decode(data: &[u8]) -> Result<Luma, CoverError> {
    let mut at = 2;
    let mut frame: Option<(usize, usize, Vec<Component>)> = None;
    let mut quant: [Option<i32>; 4] = [None; 4];
    let mut tables: [Option<Huffman>; 4] = [None, None, None, None];
    let mut restart = 0usize;
    loop {
        // Fill bytes (extra 0xFF) may come before a marker.
        while data.get(at) == Some(&0xFF) && data.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let (Some(&0xFF), Some(&marker)) = (data.get(at), data.get(at + 1)) else { return Err(CoverError::Bad) };
        let len = usize::from(u16::from_be_bytes([*data.get(at + 2).ok_or(CoverError::Bad)?, *data.get(at + 3).ok_or(CoverError::Bad)?]));
        let segment = data.get(at + 4..(at + 2).checked_add(len).ok_or(CoverError::Bad)?).ok_or(CoverError::Bad)?;
        let next = at + 2 + len;
        match marker {
            0xC2 => frame = Some(parse_frame(segment)?),
            // Baseline, extended and lossless frames have no DC-only pass.
            0xC0 | 0xC1 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(CoverError::Bad),
            0xC4 => parse_huffman(segment, &mut tables)?,
            0xDB => parse_quant(segment, &mut quant)?,
            0xDD => restart = usize::from(u16::from_be_bytes([*segment.first().ok_or(CoverError::Bad)?, *segment.get(1).ok_or(CoverError::Bad)?])),
            0xDA => {
                let (width, height, components) = frame.as_ref().ok_or(CoverError::Bad)?;
                let scan = data.get(next..).ok_or(CoverError::Bad)?;
                if let Some(luma) = dc_scan(segment, scan, (*width, *height, components), &quant, &tables, restart)? {
                    return Ok(luma);
                }
                // Not the first DC pass: step over its data to the next marker.
                at = next + skip_entropy(scan).ok_or(CoverError::Bad)?;
                continue;
            }
            0xD9 => return Err(CoverError::Bad),
            _ => {}
        }
        at = next;
    }
}

/// SOF2: the picture's size and components.
fn parse_frame(s: &[u8]) -> Result<(usize, usize, Vec<Component>), CoverError> {
    let [precision, h0, h1, w0, w1, n, rest @ ..] = s else { return Err(CoverError::Bad) };
    let (height, width) = (usize::from(u16::from_be_bytes([*h0, *h1])), usize::from(u16::from_be_bytes([*w0, *w1])));
    let n = usize::from(*n);
    // 8-bit only (12-bit levels center on 2048), and gray or YCbCr: the
    // first component is luma. Four components are CMYK or YCCK, whose
    // first isn't. (An Adobe RGB JPEG with 3 gets wrong grays, no crash.)
    if *precision != 8 || width == 0 || height == 0 || !matches!(n, 1 | 3) {
        return Err(CoverError::Bad);
    }
    let components: Vec<Component> = rest
        .as_chunks::<3>()
        .0
        .iter()
        .take(n)
        .map(|&[id, hv, tq]| Component { id, h: usize::from(hv >> 4), v: usize::from(hv & 15), tq: usize::from(tq) })
        .collect();
    let valid = |c: &Component| (1..=4).contains(&c.h) && (1..=4).contains(&c.v) && c.tq < 4;
    if components.len() != n || !components.iter().all(valid) {
        return Err(CoverError::Bad);
    }
    Ok((width, height, components))
}

/// DHT: keeps the DC tables (class 0); a segment can hold several.
fn parse_huffman(mut s: &[u8], tables: &mut [Option<Huffman>; 4]) -> Result<(), CoverError> {
    while let [class_id, rest @ ..] = s {
        let counts = rest.get(..16).ok_or(CoverError::Bad)?;
        let n: usize = counts.iter().map(|&c| usize::from(c)).sum();
        let values = rest.get(16..16 + n).ok_or(CoverError::Bad)?;
        let (class, id) = (class_id >> 4, usize::from(class_id & 15));
        if class == 0 {
            *tables.get_mut(id).ok_or(CoverError::Bad)? = Some(Huffman::new(counts, values)?);
        }
        s = rest.get(16 + n..).unwrap_or(&[]);
    }
    Ok(())
}

/// DQT: keeps each table's first (DC) step; a segment can hold several.
fn parse_quant(mut s: &[u8], quant: &mut [Option<i32>; 4]) -> Result<(), CoverError> {
    while let [pq_tq, rest @ ..] = s {
        let (wide, id) = (pq_tq >> 4 != 0, usize::from(pq_tq & 15));
        let size = if wide { 128 } else { 64 };
        let table = rest.get(..size).ok_or(CoverError::Bad)?;
        let dc = match table {
            [hi, lo, ..] if wide => i32::from(u16::from_be_bytes([*hi, *lo])),
            [step, ..] => i32::from(*step),
            [] => return Err(CoverError::Bad),
        };
        *quant.get_mut(id).ok_or(CoverError::Bad)? = Some(dc);
        s = rest.get(size..).unwrap_or(&[]);
    }
    Ok(())
}

/// How far the entropy data at the start of `scan` goes: to the first
/// marker that isn't a stuffed byte or a restart.
fn skip_entropy(scan: &[u8]) -> Option<usize> {
    let mut at = 0;
    loop {
        match (scan.get(at)?, scan.get(at + 1)) {
            (0xFF, Some(0x00 | 0xD0..=0xD7)) => at += 2,
            (0xFF, Some(_)) => return Some(at),
            _ => at += 1,
        }
    }
}

/// Decodes `scan` if it's the first DC pass holding the luma component (the
/// frame's first); `Ok(None)` for another scan.
fn dc_scan(
    header: &[u8],
    scan: &[u8],
    (width, height, components): (usize, usize, &[Component]),
    quant: &[Option<i32>; 4],
    tables: &[Option<Huffman>; 4],
    restart: usize,
) -> Result<Option<Luma>, CoverError> {
    let [n, rest @ ..] = header else { return Err(CoverError::Bad) };
    let n = usize::from(*n);
    let selectors = rest.get(..2 * n).ok_or(CoverError::Bad)?;
    let [ss, se, ah_al, ..] = rest.get(2 * n..).ok_or(CoverError::Bad)? else { return Err(CoverError::Bad) };
    let luma = components.first().ok_or(CoverError::Bad)?;
    // The scan's components, as indexes into the frame's, with their tables.
    let mut in_scan: Vec<(usize, &Huffman)> = Vec::with_capacity(n);
    for &[id, td_ta] in selectors.as_chunks::<2>().0 {
        let index = components.iter().position(|c| c.id == id).ok_or(CoverError::Bad)?;
        let table = tables.get(usize::from(td_ta >> 4)).and_then(Option::as_ref).ok_or(CoverError::Bad)?;
        in_scan.push((index, table));
    }
    if *ss != 0 || *se != 0 || ah_al >> 4 != 0 || !in_scan.iter().any(|&(i, _)| i == 0) {
        return Ok(None);
    }
    let al = u32::from(ah_al & 15);
    let q = quant.get(luma.tq).copied().flatten().ok_or(CoverError::Bad)?;

    let h_max = components.iter().map(|c| c.h).max().unwrap_or(1);
    let v_max = components.iter().map(|c| c.v).max().unwrap_or(1);
    // Luma's size in blocks, and the MCU grid of an interleaved scan.
    let out_w = (width * luma.h).div_ceil(h_max).div_ceil(8);
    let out_h = (height * luma.v).div_ceil(v_max).div_ceil(8);
    if out_w.checked_mul(out_h).is_none_or(|blocks| blocks > MAX_BLOCKS) {
        return Err(CoverError::Bad);
    }
    // Reserved, not `vec!`: a failed allocation is an error, not an abort.
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(out_w * out_h).map_err(|_| CoverError::Bad)?;
    pixels.resize(out_w * out_h, 128);
    let mut bits = Bits::new(scan);
    let mut pred = [0i32; 4];
    let interleaved = n > 1;
    let (mcus_x, mcus_y) = if interleaved { (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max)) } else { (out_w, out_h) };
    let mut put = |x: usize, y: usize, dc: i32| {
        if x < out_w
            && let Some(p) = pixels.get_mut(y * out_w + x)
        {
            // The DC coefficient is 8 times the block's mean (T.81 A.3.3),
            // around 128. Fits: clamped to a byte.
            // In i64: the predictor is at most 2^31, `al` at most 15 and
            // `q` 2^16, so the product stays under 2^62.
            *p = ((i64::from(dc) << al) * i64::from(q) / 8 + 128).clamp(0, 255) as u8;
        }
    };
    for mcu in 0..mcus_x * mcus_y {
        if restart > 0 && mcu > 0 && mcu % restart == 0 {
            bits.restart()?;
            pred = [0; 4];
        }
        let (mx, my) = (mcu % mcus_x, mcu / mcus_x);
        for &(index, table) in &in_scan {
            let c = components.get(index).ok_or(CoverError::Bad)?;
            let (bh, bv) = if interleaved { (c.h, c.v) } else { (1, 1) };
            for v in 0..bv {
                for h in 0..bh {
                    let s = table.decode(&mut bits)?;
                    let p = pred.get_mut(index).ok_or(CoverError::Bad)?;
                    *p = p.saturating_add(extend(&mut bits, s)?);
                    if index == 0 {
                        put(mx * bh + h, my * bv + v, *p);
                    }
                }
            }
        }
    }
    Ok(Some(Luma { width: out_w, height: out_h, pixels }))
}
