//! Covers and lock screen images: decoded from JPEG or PNG once, scaled to
//! the size a screen draws them at, dithered to the panel's 16 grays, and
//! kept on the card under `/.kinda/covers/`, so later draws only read a small
//! file.

use alloc::{boxed::Box, format, string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

use crate::{
    gfx,
    reader::{epub, progress::fnv, zip::ZipError},
    storage::{Storage, StorageError},
};

/// The largest picture Kinda decodes, in pixels. Covers are usually 1–4 MP;
/// `DECODE_BUDGET` usually refuses a big PNG sooner.
const MAX_PIXELS: usize = 8 << 20;
/// The largest side the decoders accept.
const MAX_SIDE: usize = 8192;
/// The cache files' first bytes, then the source path's hash (u64), width
/// and height (u16), all little-endian. Width and height 0 with no pixels
/// mark a source without a picture, so it isn't opened again each boot.
/// Version 3: progressive JPEGs too big to decode whole get their first
/// pass; version 2 marked them as having no cover.
const MAGIC: &[u8; 4] = b"KCV3";
const HEADER: usize = 16;
const DIR: &str = "/.kinda/covers";
/// The cache is split into this many folders by the hash's first hex digit,
/// so a lookup or a listing on FAT (no index: a linear scan) reads a 16th.
const SHARDS: u64 = 16;
/// The most cache files kept: the sizes indexing makes for every book, plus
/// room for home's big cover, details and lock pictures. A library thumbnail
/// is about 3 KB, a home row cover 8 KB, a tile 25 KB, a big home cover 40
/// KB, a lock picture 420 KB; usually well under 200 MB of the card. When a
/// folder is full, a new file replaces the first one it lists.
const MAX_CACHE_FILES: usize = crate::library::THUMBS.len() * crate::library::MAX_BOOKS + 512;
const MAX_SHARD_FILES: usize = MAX_CACHE_FILES.div_ceil(SHARDS as usize);

/// How a picture fills its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Fit {
    /// Cover the box, cutting what sticks out (the lock screen's default).
    #[default]
    Crop,
    /// Show it whole inside the box; the image is smaller on one side.
    Fit,
}

/// Why there's no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverError {
    Storage(StorageError),
    /// The book has no cover, or isn't an EPUB.
    NoCover,
    /// The image is damaged, too big, or in a format Kinda can't decode.
    Bad,
}

impl From<StorageError> for CoverError {
    fn from(e: StorageError) -> Self {
        CoverError::Storage(e)
    }
}

/// A picture in the panel's grays, ready to draw: two pixels a byte, the
/// first in the high nibble, rows padded to whole bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u16,
    height: u16,
    packed: Vec<u8>,
}

/// A decoded picture, one luma byte per pixel.
struct Luma {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Image {
    pub fn size(&self) -> Size {
        Size::new(u32::from(self.width), u32::from(self.height))
    }

    fn row_bytes(width: u16) -> usize {
        usize::from(width).div_ceil(2)
    }

    /// Draws the image with its top-left corner at `at`.
    pub fn draw<D: DrawTarget<Color = Gray4>>(&self, target: &mut D, at: Point) -> Result<(), D::Error> {
        target.fill_contiguous(&Rectangle::new(at, self.size()), gfx::packed_grays(&self.packed, usize::from(self.width)))
    }

    /// The cache file's bytes for the picture of the source hashed `hash`.
    fn encode(&self, hash: u64) -> Vec<u8> {
        let mut out = header(hash, self.width, self.height);
        out.extend_from_slice(&self.packed);
        out
    }
}

/// A cache file's header; alone, with width and height 0, the no-picture mark.
fn header(hash: u64, width: u16, height: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&hash.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out
}

/// What a cache file holds, if it's whole, for this source and fits the box.
enum Cached {
    Picture(Image),
    NoCover,
}

/// A cache file back: `None` if it's damaged, from another source (a hash
/// clash) or bigger than the box `w` × `h`, so the caller makes it again.
fn decode_cached(mut data: Vec<u8>, hash: u64, w: u16, h: u16) -> Option<Cached> {
    let head: &[u8; HEADER] = data.first_chunk()?;
    let (magic, rest) = head.split_first_chunk::<4>()?;
    let (stored, size) = rest.split_first_chunk::<8>()?;
    let (width, height) = size.split_first_chunk::<2>()?;
    let (width, height) = (u16::from_le_bytes(*width), u16::from_le_bytes(height.first_chunk::<2>().copied()?));
    if magic != MAGIC || u64::from_le_bytes(*stored) != hash {
        return None;
    }
    let pixels = data.len() - HEADER;
    if width == 0 && height == 0 && pixels == 0 {
        return Some(Cached::NoCover);
    }
    let fits = width > 0 && height > 0 && width <= w && height <= h;
    if !fits || pixels != Image::row_bytes(width) * usize::from(height) {
        return None;
    }
    // Moves the pixels down in place: no second buffer.
    data.drain(..HEADER);
    Some(Cached::Picture(Image { width, height, packed: data }))
}

/// The most heap a decode may take, the compressed bytes included: half the
/// PSRAM heap, so a reader page or a font cache can stay loaded beside it.
const DECODE_BUDGET: usize = 8 << 20;
/// The largest cover file read from a book or the card. A cover over this is
/// almost certainly too many pixels anyway.
pub(crate) const MAX_SOURCE_BYTES: u64 = 4 << 20;

/// Decodes a JPEG or PNG to luma. The headers come first: a picture whose
/// decode would pass `DECODE_BUDGET` is refused before any big allocation,
/// and the output buffer is reserved with `try_reserve`, so a damaged file
/// can't abort on a failed allocation. A progressive JPEG too big to decode
/// whole gives its first pass instead (`dc`), an eighth of the size, if that
/// still fills at least half of `largest`, the biggest box it's for.
fn decode(data: &[u8], largest: (u16, u16)) -> Result<Luma, CoverError> {
    if data.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(data, largest)
    } else if data.starts_with(b"\x89PNG") {
        decode_png(data)
    } else {
        Err(CoverError::Bad)
    }
}

fn options() -> DecoderOptions {
    DecoderOptions::default().set_max_width(MAX_SIDE).set_max_height(MAX_SIDE)
}

/// A decoder on the heap: it holds its tables, over 10 KB. Not inlined, so the
/// copy on the stack is gone before the decoder runs.
#[inline(never)]
fn jpeg_decoder(data: &[u8]) -> Box<zune_jpeg::JpegDecoder<ZCursor<&[u8]>>> {
    Box::new(zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options().jpeg_set_out_colorspace(ColorSpace::Luma)))
}

/// As `jpeg_decoder`.
#[inline(never)]
fn png_decoder(data: &[u8]) -> Box<zune_png::PngDecoder<ZCursor<&[u8]>>> {
    let options = options().png_set_strip_to_8bit(true).png_set_add_alpha_channel(false);
    Box::new(zune_png::PngDecoder::new_with_options(ZCursor::new(data), options))
}

/// Not inlined, as `read_source` says.
#[inline(never)]
fn decode_jpeg(data: &[u8], largest: (u16, u16)) -> Result<Luma, CoverError> {
    let mut jpeg = jpeg_decoder(data);
    jpeg.decode_headers().map_err(|_| CoverError::Bad)?;
    let info = jpeg.info().ok_or(CoverError::Bad)?;
    let (width, height) = (usize::from(info.width), usize::from(info.height));
    let out = jpeg.output_buffer_size().ok_or(CoverError::Bad)?;
    let components = usize::from(info.components);
    // A sequential JPEG whose first scan lacks some components is
    // decoded like a progressive one (zune-jpeg 0.5.15 mcu.rs:173-185).
    let whole_frame = info.sof.is_progressive() || first_scan_components(data).is_none_or(|n| n != components);
    if let Err(e) = check_budget(width, height, data.len(), jpeg_work(width, height, components, whole_frame), out) {
        return if info.sof.is_progressive() { first_pass(data, largest) } else { Err(e) };
    }
    let mut pixels = alloc_out(out)?;
    jpeg.decode_into(&mut pixels).map_err(|_| CoverError::Bad)?;
    luma(width, height, pixels, 1)
}

/// Not inlined, as `read_source` says.
#[inline(never)]
fn decode_png(data: &[u8]) -> Result<Luma, CoverError> {
    let mut png = png_decoder(data);
    png.decode_headers().map_err(|_| CoverError::Bad)?;
    let (width, height) = png.dimensions().ok_or(CoverError::Bad)?;
    let channels = png.colorspace().ok_or(CoverError::Bad)?.num_components();
    let sixteen = png.depth() == Some(zune_core::bit_depth::BitDepth::Sixteen);
    let interlaced = png.info().is_some_and(|i| i.interlace_method == zune_png::InterlaceMethod::Adam7);
    let out = png.output_buffer_size().ok_or(CoverError::Bad)?;
    check_budget(width, height, data.len(), png_work(width, height, channels, sixteen, interlaced, data.len()), out)?;
    let mut pixels = alloc_out(out)?;
    png.decode_into(&mut pixels).map_err(|_| CoverError::Bad)?;
    luma(width, height, pixels, channels)
}

/// How many components the first scan of a JPEG holds (the SOS segment's
/// Ns), walking the segments from the start; `None` if it can't be found.
fn first_scan_components(data: &[u8]) -> Option<usize> {
    let mut at = 2;
    loop {
        // Fill bytes (extra 0xFF) may come before a marker.
        while data.get(at) == Some(&0xFF) && data.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let (&0xFF, &marker) = (data.get(at)?, data.get(at + 1)?) else { return None };
        let len = usize::from(u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?]));
        if marker == 0xDA {
            return data.get(at + 4).map(|&n| usize::from(n));
        }
        at = at.checked_add(2 + len)?;
    }
}

/// The first pass of progressive JPEG `data`, if it's big enough for a box
/// of `largest`: upscaling it more than twice would show the blocks (the
/// lock screen gets its fallback instead).
fn first_pass(data: &[u8], (w, h): (u16, u16)) -> Result<Luma, CoverError> {
    let luma = dc::decode(data)?;
    let big_enough = luma.width * 2 >= usize::from(w) && luma.height * 2 >= usize::from(h);
    big_enough.then_some(luma).ok_or(CoverError::Bad)
}

/// What a JPEG decoder holds beside its output, in bytes. One decoding the
/// whole frame (progressive, or sequential with a scan per component) keeps
/// every DCT coefficient (an i16) of every component until the last scan,
/// over the size rounded up to whole 16-pixel blocks; an interleaved
/// baseline one only a band of 16 rows.
fn jpeg_work(width: usize, height: usize, components: usize, whole_frame: bool) -> Option<usize> {
    let rows = if whole_frame { height.checked_next_multiple_of(16)? } else { 16 };
    width.checked_next_multiple_of(16)?.checked_mul(rows)?.checked_mul(components)?.checked_mul(2)
}

/// What a PNG decoder holds beside its output: the joined IDAT data (at most
/// the file) and the inflated rows, one filter byte each, at the file's
/// depth, three times: zune-inflate grows its buffer near the end with
/// `Vec::resize` (zune-inflate 0.2 decoder.rs:760-763), which doubles it,
/// and the old one is copied over. A 16-bit one also decodes into a 16-bit
/// buffer before taking the high bytes; an interlaced one into a second
/// output (zune-png 0.5.2 decoder.rs:772). Palette pictures count as RGB,
/// which overestimates.
fn png_work(width: usize, height: usize, channels: usize, sixteen: bool, interlaced: bool, file: usize) -> Option<usize> {
    let sample = if sixteen { 2 } else { 1 };
    let pixels = width.checked_mul(height)?.checked_mul(channels)?;
    let rows = width.checked_add(1)?.checked_mul(height)?.checked_mul(channels)?.checked_mul(sample)?.checked_mul(3)?;
    let wide = if sixteen { pixels.checked_mul(2)? } else { 0 };
    let second = if interlaced { pixels } else { 0 };
    rows.checked_add(wide)?.checked_add(second)?.checked_add(file)
}

/// Refuses a picture past `MAX_PIXELS`, or one whose decode would pass
/// `DECODE_BUDGET` (the file, the decoder's work and its output together).
fn check_budget(width: usize, height: usize, file: usize, work: Option<usize>, out: usize) -> Result<(), CoverError> {
    match width.checked_mul(height) {
        Some(n) if n > 0 && n <= MAX_PIXELS => {}
        Some(_) | None => return Err(CoverError::Bad),
    }
    match work.and_then(|w| w.checked_add(out)).and_then(|w| w.checked_add(file)) {
        Some(total) if total <= DECODE_BUDGET => Ok(()),
        Some(_) | None => Err(CoverError::Bad),
    }
}

/// A zeroed output buffer, or `Bad` if the heap can't spare it.
fn alloc_out(len: usize) -> Result<Vec<u8>, CoverError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| CoverError::Bad)?;
    out.resize(len, 0);
    Ok(out)
}

/// `pixels` with `channels` bytes each (gray, gray and alpha, RGB or RGBA)
/// to one luma byte each, in place, so the decode's peak doesn't grow.
/// Alpha is ignored: covers are opaque.
fn luma(width: usize, height: usize, mut pixels: Vec<u8>, channels: usize) -> Result<Luma, CoverError> {
    let n = width.checked_mul(height).ok_or(CoverError::Bad)?;
    if !(1..=4).contains(&channels) || pixels.len() != n.checked_mul(channels).ok_or(CoverError::Bad)? {
        return Err(CoverError::Bad);
    }
    // Rec. 601 weights in integers: (77 R + 150 G + 29 B) / 256 fits a byte.
    let rgb = |r: u8, g: u8, b: u8| ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b)) >> 8) as u8;
    if channels > 1 {
        // Pixel i is read from bytes i*c.. before byte i is written, and
        // i <= i*c, so nothing is overwritten before it's read.
        for i in 0..n {
            let at = i * channels;
            let y = match pixels.get(at..at + channels) {
                Some(&[g, _]) => g,
                Some(&[r, g, b] | &[r, g, b, _]) => rgb(r, g, b),
                Some(_) | None => return Err(CoverError::Bad),
            };
            if let Some(out) = pixels.get_mut(i) {
                *out = y;
            }
        }
        pixels.truncate(n);
    }
    Ok(Luma { width, height, pixels })
}

/// Scales `src` into a box of `w` × `h` (fitting or cropping it), averaging
/// the source pixels under each output pixel, then dithers it to 16 grays.
fn scale(src: &Luma, w: u16, h: u16, fit: Fit) -> Image {
    let (bw, bh) = (usize::from(w), usize::from(h));
    let (sw, sh) = (src.width, src.height);
    // The source window that maps onto the output, and the output's size.
    let (win_x, win_y, win_w, win_h, out_w, out_h) = match fit {
        Fit::Crop => {
            // Keep the box's aspect: the widest or tallest window that fits.
            if sw * bh > sh * bw {
                let ww = sh * bw / bh;
                ((sw - ww) / 2, 0, ww, sh, bw, bh)
            } else {
                let wh = sw * bh / bw;
                (0, (sh - wh) / 2, sw, wh, bw, bh)
            }
        }
        Fit::Fit => {
            if sw * bh > sh * bw {
                (0, 0, sw, sh, bw, (sh * bw / sw).max(1))
            } else {
                (0, 0, sw, sh, (sw * bh / sh).max(1), bh)
            }
        }
    };
    // Each output column's source span, worked out once.
    let spans_x: Vec<(usize, usize)> = (0..out_w).map(|x| span(x, out_w, win_x, win_w)).collect();
    let mut levels = Vec::with_capacity(out_w * out_h);
    let mut sums = alloc::vec![0u32; out_w];
    for y in 0..out_h {
        let (y0, y1) = span(y, out_h, win_y, win_h);
        sums.fill(0);
        for row in src.pixels.chunks_exact(sw).skip(y0).take(y1 - y0) {
            for (sum, &(x0, x1)) in sums.iter_mut().zip(&spans_x) {
                *sum += row.get(x0..x1).map_or(0, |px| px.iter().map(|&p| u32::from(p)).sum());
            }
        }
        for (sum, &(x0, x1)) in sums.iter().zip(&spans_x) {
            let n = ((x1 - x0) * (y1 - y0)).max(1) as u32;
            levels.push((sum / n) as u8);
        }
    }
    let packed = dither(&levels, out_w, out_h);
    // Fits: the output is at most the box, whose sides are u16.
    Image { width: out_w as u16, height: out_h as u16, packed }
}

/// The source pixels `[start, end)` under output pixel `i` of `n`, inside a
/// window `len` long from `offset`. Never empty: upscaling repeats pixels.
fn span(i: usize, n: usize, offset: usize, len: usize) -> (usize, usize) {
    let start = offset + i * len / n;
    let end = (offset + (i + 1) * len / n).max(start + 1);
    (start, end)
}

/// Floyd–Steinberg to 16 levels, packed two pixels a byte. The panel maps
/// each level through its measured gray map, so the steps are even here.
fn dither(levels: &[u8], w: usize, h: usize) -> Vec<u8> {
    let row_bytes = w.div_ceil(2);
    let mut packed = alloc::vec![0u8; row_bytes * h];
    let mut out_levels = alloc::vec![0u8; w];
    // Errors carried into this row and the next, in 1/16 luma steps. `next`
    // is offset by one, so the pixel to the lower left is `next[x]`.
    let mut this = alloc::vec![0i32; w];
    let mut next = alloc::vec![0i32; w + 2];
    for (row, out) in levels.chunks_exact(w).zip(packed.chunks_exact_mut(row_bytes)) {
        let (mut right, mut below, mut below_right) = (0, 0, 0);
        let cells = row.iter().zip(&this).zip(next.iter_mut()).zip(out_levels.iter_mut());
        for (((&l, &carried), lower_left), level_out) in cells {
            let want = (i32::from(l) * 16 + carried + right).clamp(0, 255 * 16);
            // The nearest of 16 even steps of 17 luma.
            let level = ((want + 8 * 17) / (17 * 16)).clamp(0, 15);
            let err = want - level * 17 * 16;
            right = err * 7 / 16;
            *lower_left += err * 3 / 16;
            *lower_left += below;
            below = below_right + err * 5 / 16;
            below_right = err / 16;
            // Fits: clamped to 0..=15.
            *level_out = level as u8;
        }
        // The two cells right of the last pixel's lower left.
        if let [.., a, b] = next.as_mut_slice() {
            *a += below;
            *b += below_right;
        }
        for (byte, pair) in out.iter_mut().zip(out_levels.chunks(2)) {
            *byte = pair.first().map_or(0, |hi| hi << 4) | pair.get(1).copied().unwrap_or(0);
        }
        // `next` holds the next row's carries from index 1.
        for (t, n) in this.iter_mut().zip(next.iter().skip(1)) {
            *t = *n;
        }
        next.fill(0);
    }
    packed
}

/// The cache key for `source` of `size` bytes.
fn source_hash(source: &str, size: u64) -> u64 {
    // Spreads the size's bits before mixing (the 64-bit golden ratio).
    fnv(source) ^ size.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// Where the picture of the source hashed `hash` at this size is cached.
fn cache_path(hash: u64, w: u16, h: u16, fit: Fit) -> String {
    let mode = match fit {
        Fit::Crop => 'c',
        Fit::Fit => 'f',
    };
    format!("{DIR}/{:x}/{hash:016x}-{w}x{h}{mode}.bin", hash >> 60 & (SHARDS - 1))
}

/// The picture for `source` in a box of `w` × `h`: a book (its EPUB cover) or
/// an image file. Read from the cache, or made and cached.
pub fn load(storage: &mut impl Storage, source: &str, w: u16, h: u16, fit: Fit) -> Result<Image, CoverError> {
    let hash = key(storage, source)?;
    if let Some(image) = from_cache(storage, hash, w, h, fit)? {
        return Ok(image);
    }
    let mut made = make_boxes(storage, source, hash, &[(w, h, fit)])?;
    made.pop().ok_or(CoverError::Bad)
}

/// The picture for `source` from the cache only: `Ok(None)` if it isn't
/// there. Never decodes, so it's cheap enough for a page turn.
pub fn cached(storage: &mut impl Storage, source: &str, w: u16, h: u16, fit: Fit) -> Result<Option<Image>, CoverError> {
    let hash = key(storage, source)?;
    from_cache(storage, hash, w, h, fit)
}

/// Whether `load` would have to open `source` and decode its picture: it's
/// not in the cache, and `source` is there and of a kind that can have one.
/// Reads at most a cache file's header.
pub fn needs_decode(storage: &mut impl Storage, source: &str, w: u16, h: u16, fit: Fit) -> bool {
    let has_picture = is_image(source) || is_epub(source);
    if !has_picture {
        return false;
    }
    let Ok(size) = storage.size(source) else { return false };
    is_cached(storage, source_hash(source, size), (w, h, fit)).is_ok_and(|cached| !cached)
}

/// Whether the cache has a file for this box. The header is checked, not
/// only the file: one from an older cache format, or a hash clash, must be
/// made again (else the library, finding it unreadable, queues the book
/// forever).
fn is_cached(storage: &mut impl Storage, hash: u64, (w, h, fit): (u16, u16, Fit)) -> Result<bool, CoverError> {
    let mut head = [0u8; HEADER];
    match storage.read_at(&cache_path(hash, w, h, fit), 0, &mut head) {
        Ok(HEADER) => Ok(head.starts_with(MAGIC) && head.get(4..12) == Some(&hash.to_le_bytes()[..])),
        Ok(_) | Err(StorageError::NotFound) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Makes and caches the pictures of `source` for every box not cached yet,
/// decoding the source once for all of them.
pub fn make(storage: &mut impl Storage, source: &str, boxes: &[(u16, u16, Fit)]) -> Result<(), CoverError> {
    let hash = key(storage, source)?;
    let mut missing: Vec<(u16, u16, Fit)> = Vec::with_capacity(boxes.len());
    for &wanted in boxes {
        if !is_cached(storage, hash, wanted)? {
            missing.push(wanted);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    make_boxes(storage, source, hash, &missing).map(|_| ())
}

/// The cache key of `source`. The size too: a picture or book replaced at
/// the same path is made again.
fn key(storage: &mut impl Storage, source: &str) -> Result<u64, CoverError> {
    let size = match storage.size(source) {
        Ok(size) => size,
        Err(StorageError::NotFound) => 0,
        Err(e) => return Err(e.into()),
    };
    Ok(source_hash(source, size))
}

/// The cached picture for this box, `NoCover` if the source has none, or
/// `None` if it isn't cached (or the file is damaged).
fn from_cache(storage: &mut impl Storage, hash: u64, w: u16, h: u16, fit: Fit) -> Result<Option<Image>, CoverError> {
    if w == 0 || h == 0 {
        return Err(CoverError::Bad);
    }
    match storage.read(&cache_path(hash, w, h, fit)) {
        Ok(data) => match decode_cached(data, hash, w, h) {
            Some(Cached::Picture(image)) => Ok(Some(image)),
            Some(Cached::NoCover) => Err(CoverError::NoCover),
            None => Ok(None),
        },
        Err(StorageError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Decodes `source` once, scales it into each box and caches each; returns
/// the pictures in box order. A source without a picture is cached as such.
fn make_boxes(storage: &mut impl Storage, source: &str, hash: u64, boxes: &[(u16, u16, Fit)]) -> Result<Vec<Image>, CoverError> {
    if boxes.iter().any(|&(w, h, _)| w == 0 || h == 0) {
        return Err(CoverError::Bad);
    }
    let largest = boxes.iter().fold((0, 0), |(w, h), &(bw, bh, _)| (w.max(bw), h.max(bh)));
    let decoded = read_source(storage, source).and_then(|bytes| decode(&bytes, largest));
    let luma = match decoded {
        Ok(luma) => luma,
        // A picture refused (damaged, or too big to decode: a large
        // progressive JPEG needs about 6 bytes a pixel) is remembered as
        // none, like a book without one. Else the library, finding no cached
        // cover, would queue the book again forever.
        Err(e @ (CoverError::NoCover | CoverError::Bad)) => {
            for &(w, h, fit) in boxes {
                put(storage, &cache_path(hash, w, h, fit), &header(hash, 0, 0))?;
            }
            return Err(e);
        }
        // A card error may pass: nothing is cached, it's tried again.
        Err(e @ CoverError::Storage(_)) => return Err(e),
    };
    let mut images = Vec::with_capacity(boxes.len());
    let mut written = Ok(());
    for &(w, h, fit) in boxes {
        let image = scale(&luma, w, h, fit);
        // A failed write is an error, so the library tries this book again;
        // `load` still uses the image it made.
        if let Err(e) = put(storage, &cache_path(hash, w, h, fit), &image.encode(hash)) {
            written = Err(e.into());
        }
        images.push(image);
    }
    written.map(|()| images)
}

/// The compressed picture of `source`, refusing one over `MAX_SOURCE_BYTES`.
///
/// Never inlined, nor are `decode_jpeg` and `decode_png`: the compiler merged
/// the unzipper's and both picture decoders' buffers into one 29.6 KB frame in
/// `make_boxes`, under which the PNG decoder needs 36 KB more. The firmware's
/// stack has under 70 KB. `tools/stack_use.py` shows how deep it goes.
#[inline(never)]
fn read_source(storage: &mut impl Storage, source: &str) -> Result<Vec<u8>, CoverError> {
    if is_image(source) {
        if storage.size(source)? > MAX_SOURCE_BYTES {
            return Err(CoverError::Bad);
        }
        return Ok(storage.read(source)?);
    }
    if !is_epub(source) {
        return Err(CoverError::NoCover);
    }
    let (zip, info) = epub::info(storage, source).map_err(|e| match e {
        // A card glitch isn't remembered as "no cover": the next draw tries again.
        crate::reader::OpenError::Storage(e) => CoverError::Storage(e),
        crate::reader::OpenError::Format(_) => CoverError::NoCover,
    })?;
    let cover = info.cover.ok_or(CoverError::NoCover)?;
    match zip.entry(&cover) {
        Some(entry) if u64::from(entry.size) <= MAX_SOURCE_BYTES => zip.read(storage, &cover).map_err(|e| match e {
            // A card error passes; a damaged entry stays bad.
            ZipError::Storage(e) => CoverError::Storage(e),
            ZipError::Corrupt | ZipError::Unsupported | ZipError::NotFound => CoverError::Bad,
        }),
        Some(_) => Err(CoverError::Bad),
        None => Err(CoverError::NoCover),
    }
}

/// Keeps the folder `path` goes in under `MAX_SHARD_FILES`: when it's full,
/// deletes the first file listed. File names start with a hash, so that's
/// any one; the library makes a missing thumbnail again (`Library::requeue`).
fn make_room(storage: &mut impl Storage, path: &str) -> Result<(), StorageError> {
    let Some((dir, _)) = path.rsplit_once('/') else { return Ok(()) };
    let files = storage.files(dir, |p| p.ends_with(".bin"), MAX_SHARD_FILES)?;
    match files.first() {
        Some(oldest) if files.len() >= MAX_SHARD_FILES => storage.remove(oldest),
        Some(_) | None => Ok(()),
    }
}

/// Writes one cache file, making room first. A failed eviction is let pass
/// (the folder grows by one); a failed write is the caller's to report.
fn put(storage: &mut impl Storage, path: &str, data: &[u8]) -> Result<(), StorageError> {
    make_room(storage, path).unwrap_or(());
    storage.write(path, data)
}

/// Whether `path` names a book that can hold a cover, by its extension.
fn is_epub(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("epub"))
}

/// Whether `path` names a picture Kinda decodes, by its extension.
pub fn is_image(path: &str) -> bool {
    let Some((_, ext)) = path.rsplit_once('.') else { return false };
    ["jpg", "jpeg", "png"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

mod dc;

#[cfg(test)]
mod tests;
