use alloc::{string::ToString, vec, vec::Vec};

use super::*;
use crate::storage::MemStorage;

const EPUB2: &[u8] = include_bytes!("../reader/testdata/cover2.epub");
const EPUB3: &[u8] = include_bytes!("../reader/testdata/cover3.epub");
const NAMED: &[u8] = include_bytes!("../reader/testdata/cover-named.epub");
const NO_COVER: &[u8] = include_bytes!("../reader/testdata/tiny3.epub");

fn storage() -> MemStorage {
    MemStorage::with(&[("/a.epub", EPUB2), ("/b.epub", EPUB3), ("/c.epub", NAMED), ("/d.epub", NO_COVER), ("/t.txt", b"text")])
}

#[test]
fn finds_the_cover_by_meta_by_property_and_by_name() {
    let mut s = storage();
    assert_eq!(epub::info(&mut s, "/a.epub").unwrap().1.cover.as_deref(), Some("OEBPS/images/front.jpg"));
    assert_eq!(epub::info(&mut s, "/b.epub").unwrap().1.cover.as_deref(), Some("OEBPS/images/front.png"));
    assert_eq!(epub::info(&mut s, "/c.epub").unwrap().1.cover.as_deref(), Some("OEBPS/images/Cover.jpg"));
    let (_, info) = epub::info(&mut s, "/d.epub").unwrap();
    assert_eq!((info.cover, info.title.as_str(), info.author.as_str()), (None, "Tiếng Việt & Friends", "Kinda Tests"));
}

#[test]
fn crop_fills_the_box_and_fit_keeps_the_shape() {
    let mut s = storage();
    // The JPEG is 60 × 90, 2:3.
    let crop = load(&mut s, "/a.epub", 50, 50, Fit::Crop).unwrap();
    assert_eq!(crop.size(), Size::new(50, 50));
    let fit = load(&mut s, "/a.epub", 50, 50, Fit::Fit).unwrap();
    assert_eq!(fit.size(), Size::new(33, 50));
    // A PNG with alpha, upscaled.
    assert_eq!(load(&mut s, "/b.epub", 100, 120, Fit::Crop).unwrap().size(), Size::new(100, 120));
}

#[test]
fn a_left_to_right_ramp_stays_a_ramp() {
    let mut s = storage();
    let image = load(&mut s, "/c.epub", 30, 4, Fit::Crop).unwrap();
    let row: Vec<u8> = image.packed[..15].iter().flat_map(|b| [b >> 4, b & 15]).collect();
    assert!(row.first().copied().unwrap_or(15) <= 1 && row.last().copied().unwrap_or(0) >= 14, "{row:?}");
}

/// The cache key of `path` as the card holds it now.
fn key(s: &mut MemStorage, path: &str) -> u64 {
    source_hash(path, s.size(path).unwrap())
}

/// The book's bytes zeroed, same size: a cache hit can't come from it.
fn blank(s: &mut MemStorage, path: &str) {
    let n = s.files.get(path).unwrap().len();
    s.files.insert(path.into(), vec![0; n]);
}

#[test]
fn a_cached_picture_is_read_back_without_opening_the_book() {
    let mut s = storage();
    let first = load(&mut s, "/a.epub", 40, 60, Fit::Crop).unwrap();
    let k = key(&mut s, "/a.epub");
    blank(&mut s, "/a.epub");
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop).as_ref(), Ok(&first));
    // A damaged cache file is made again, not trusted.
    let path = cache_path(k, 40, 60, Fit::Crop);
    let mut short = header(k, 40, 60);
    short.extend_from_slice(b"short");
    s.files.insert(path.clone(), short);
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop), Err(CoverError::NoCover));
    // So is one bigger than its box, or one made for another source.
    s.files.insert("/a.epub".into(), EPUB2.to_vec());
    let big = Image { width: 50, height: 60, packed: vec![0; 25 * 60] };
    s.files.insert(path.clone(), big.encode(k));
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop).map(|i| i.size()), Ok(Size::new(40, 60)));
    s.files.insert(path, first.encode(k ^ 1));
    blank(&mut s, "/a.epub");
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop), Err(CoverError::NoCover));
}

#[test]
fn a_replaced_or_missing_source_is_not_served_from_the_cache() {
    let mut s = storage();
    load(&mut s, "/a.epub", 40, 60, Fit::Crop).unwrap();
    // Another edition at the same path: its own cover (here, none).
    s.files.insert("/a.epub".into(), NO_COVER.to_vec());
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop), Err(CoverError::NoCover));
    // Gone: a card error, and nothing cached for it.
    s.files.remove("/a.epub");
    let before = s.files.len();
    assert_eq!(load(&mut s, "/a.epub", 40, 60, Fit::Crop), Err(CoverError::Storage(StorageError::NotFound)));
    assert_eq!(s.files.len(), before);
}

#[test]
fn a_book_without_a_cover_is_remembered() {
    let mut s = storage();
    assert_eq!(load(&mut s, "/d.epub", 40, 60, Fit::Crop), Err(CoverError::NoCover));
    let k = key(&mut s, "/d.epub");
    let mark = s.files.get(&cache_path(k, 40, 60, Fit::Crop)).cloned();
    assert_eq!(mark.map(|m| m.len()), Some(HEADER));
}

#[test]
fn the_cache_stays_under_its_file_limit() {
    let mut s = storage();
    let k = key(&mut s, "/a.epub");
    let path = cache_path(k, 40, 60, Fit::Crop);
    let dir = path.rsplit_once('/').unwrap().0.to_string();
    for i in 0..MAX_SHARD_FILES {
        s.files.insert(alloc::format!("{dir}/{i:016x}-1x1c.bin"), vec![]);
    }
    load(&mut s, "/a.epub", 40, 60, Fit::Crop).unwrap();
    let in_dir = |s: &MemStorage| s.files.keys().filter(|p| p.starts_with(&alloc::format!("{dir}/"))).count();
    assert_eq!(in_dir(&s), MAX_SHARD_FILES);
    assert!(s.files.contains_key(&path));
    // The cap covers two sizes for every book the library lists.
    const { assert!(MAX_CACHE_FILES >= 2 * crate::library::MAX_BOOKS) };
}

#[test]
fn a_zero_box_or_an_oversized_file_is_refused() {
    let mut s = storage();
    assert_eq!(load(&mut s, "/a.epub", 0, 60, Fit::Crop), Err(CoverError::Bad));
    let mut big = vec![0xFF, 0xD8];
    big.resize(usize::try_from(MAX_SOURCE_BYTES).unwrap() + 1, 0);
    s.files.insert("/big.jpg".into(), big);
    assert_eq!(load(&mut s, "/big.jpg", 40, 60, Fit::Crop), Err(CoverError::Bad));
}

#[test]
fn the_decode_budget_counts_what_the_decoders_hold() {
    let png = |w, h, c, sixteen| check_budget(w, h, 0, png_work(w, h, c, sixteen, false, 0), w.saturating_mul(h).saturating_mul(c));
    let jpeg = |w, h, c, progressive| check_budget(w, h, 0, jpeg_work(w, h, c, progressive), w * h);
    // Inflating takes up to three times the rows (the growing buffer).
    assert_eq!(png(1000, 1500, 3, false), Err(CoverError::Bad));
    assert_eq!(png(800, 1200, 1, false), Ok(()));
    assert_eq!(png(1900, 1900, 1, false), Err(CoverError::Bad));
    assert_eq!(png(800, 1200, 1, true), Err(CoverError::Bad));
    // Interlaced: a second output.
    let gray = |w: usize, h: usize, interlaced| check_budget(w, h, 0, png_work(w, h, 1, false, interlaced, 0), w * h);
    assert_eq!(gray(1200, 1500, false), Ok(()));
    assert_eq!(gray(1200, 1500, true), Err(CoverError::Bad));
    // A baseline JPEG decodes in bands; a progressive one keeps every
    // coefficient of every component.
    assert_eq!(jpeg(1600, 2400, 3, false), Ok(()));
    assert_eq!(jpeg(1600, 2400, 3, true), Err(CoverError::Bad));
    // The first scan's component count tells a scan-per-component JPEG.
    let header = |ns: u8| {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0];
        j.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8, 0x09, 0x60, 0x06, 0x40, 3]);
        j.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        j.extend_from_slice(&[0xFF, 0xFF, 0xDA, 0, 8, ns, 1, 0]);
        j
    };
    assert_eq!(first_scan_components(&header(3)), Some(3));
    assert_eq!(first_scan_components(&header(1)), Some(1));
    assert_eq!(first_scan_components(&header(1)[..20]), None, "truncated");
    assert_eq!(first_scan_components(&[0xFF, 0xD8, 0xFF, 0xC0, 0xFF, 0xFF]), None, "garbage length");
    assert_eq!(jpeg(1000, 1500, 1, true), Ok(()));
    // Sizes that overflow are refused, not wrapped.
    assert_eq!(png(usize::MAX, 2, 3, false), Err(CoverError::Bad));
}

#[test]
fn extreme_shapes_scale_without_empty_spans() {
    let mut s = MemStorage::with(&[("/wide.png", include_bytes!("../reader/testdata/wide.png")), ("/tall.png", include_bytes!("../reader/testdata/tall.png"))]);
    for fit in [Fit::Crop, Fit::Fit] {
        for path in ["/wide.png", "/tall.png"] {
            let image = load(&mut s, path, 40, 60, fit).unwrap();
            assert!(image.width > 0 && image.height > 0 && image.width <= 40 && image.height <= 60, "{path} {fit:?}");
        }
    }
}

#[test]
fn books_without_a_cover_and_bad_images_are_errors() {
    let mut s = storage();
    assert_eq!(load(&mut s, "/d.epub", 40, 60, Fit::Crop), Err(CoverError::NoCover));
    assert_eq!(load(&mut s, "/t.txt", 40, 60, Fit::Crop), Err(CoverError::NoCover));
    assert_eq!(load(&mut s, "/missing.png", 40, 60, Fit::Crop), Err(CoverError::Storage(StorageError::NotFound)));
    s.files.insert("/garbage.jpg".into(), vec![0xFF, 0xD8, 1, 2, 3]);
    assert_eq!(load(&mut s, "/garbage.jpg", 40, 60, Fit::Crop), Err(CoverError::Bad));
    s.files.insert("/text.png".into(), b"hello".to_vec());
    assert_eq!(load(&mut s, "/text.png", 40, 60, Fit::Crop), Err(CoverError::Bad));
    // Truncated: the zip's JPEG cut in half.
    let (zip, info) = epub::info(&mut s, "/a.epub").unwrap();
    let jpeg = zip.read(&mut s, &info.cover.unwrap()).unwrap();
    s.files.insert("/half.jpg".into(), jpeg[..jpeg.len() / 2].to_vec());
    assert!(matches!(load(&mut s, "/half.jpg", 40, 60, Fit::Crop), Ok(_) | Err(CoverError::Bad)));
}

#[test]
fn a_picture_too_big_to_decode_is_refused_before_allocating() {
    // A PNG header claiming 60000 × 60000 pixels, and nothing after.
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&60000u32.to_be_bytes());
    png.extend_from_slice(&60000u32.to_be_bytes());
    png.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut s = MemStorage::with(&[("/huge.png", &png)]);
    assert_eq!(load(&mut s, "/huge.png", 40, 60, Fit::Crop), Err(CoverError::Bad));
}

#[test]
fn draws_each_pixel_once_in_place() {
    struct Count(usize, Rectangle);
    impl OriginDimensions for Count {
        fn size(&self) -> Size {
            Size::new(200, 200)
        }
    }
    impl DrawTarget for Count {
        type Color = Gray4;
        type Error = core::convert::Infallible;
        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            for Pixel(p, _) in pixels {
                assert!(self.1.contains(p));
                self.0 += 1;
            }
            Ok(())
        }
    }
    let mut s = storage();
    let image = load(&mut s, "/a.epub", 33, 50, Fit::Crop).unwrap();
    let mut t = Count(0, Rectangle::new(Point::new(10, 20), Size::new(33, 50)));
    image.draw(&mut t, Point::new(10, 20)).unwrap();
    assert_eq!(t.0, 33 * 50);
}

const PROG_RGB: &[u8] = include_bytes!("../reader/testdata/prog-rgb.jpg");
const PROG_GRAY: &[u8] = include_bytes!("../reader/testdata/prog-gray.jpg");
const PROG_RST: &[u8] = include_bytes!("../reader/testdata/prog-rst.jpg");

/// Luma at (x, y) of a first-pass picture.
fn at(luma: &Luma, x: usize, y: usize) -> i32 {
    i32::from(luma.pixels[y * luma.width + x])
}

#[test]
fn the_first_pass_of_a_big_progressive_jpeg_is_an_eighth_of_it() {
    // 1600 × 2400: a left-to-right ramp, black in the top-left quarter.
    for (name, data) in [("rgb", PROG_RGB), ("gray", PROG_GRAY), ("restarts", PROG_RST)] {
        let luma = dc::decode(data).unwrap();
        assert_eq!((luma.width, luma.height), (200, 300), "{name}");
        assert!(at(&luma, 10, 10) < 12, "{name}: black corner");
        // Under the black quarter, the ramp: about x / 1600 × 255.
        for x in [10, 60, 100, 150, 190] {
            let want = (x * 8 + 4) as i32 * 255 / 1599;
            assert!((at(&luma, x, 250) - want).abs() <= 12, "{name} at {x}: {} vs {want}", at(&luma, x, 250));
        }
    }
}

#[test]
fn a_big_progressive_cover_comes_from_its_first_pass() {
    // Whole, it's over the decode budget (6 bytes a pixel); its first pass
    // fills the library and home boxes, not the lock screen's.
    let mut s = MemStorage::with(&[("/p.jpg", PROG_RGB)]);
    assert_eq!(load(&mut s, "/p.jpg", 184, 276, Fit::Crop).map(|i| i.size()), Ok(Size::new(184, 276)));
    assert_eq!(load(&mut s, "/p.jpg", 230, 345, Fit::Crop).map(|i| i.size()), Ok(Size::new(230, 345)));
    assert_eq!(load(&mut s, "/p.jpg", 684, 1216, Fit::Crop), Err(CoverError::Bad));
}

/// An error, or a picture whose pixels match its size and that is no
/// bigger than the most a header can claim.
fn sane(result: Result<Luma, CoverError>) -> bool {
    result.map_or(true, |l| l.pixels.len() == l.width * l.height && l.width * l.height <= 1 << 20)
}

#[test]
fn a_damaged_progressive_jpeg_is_an_error_not_a_panic() {
    // Cut short anywhere.
    for cut in (2..PROG_RST.len()).step_by(997) {
        assert!(sane(dc::decode(&PROG_RST[..cut])), "cut at {cut}");
    }
    // Cut inside the first pass: its data stops early.
    let sos = PROG_RST.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    assert_eq!(dc::decode(&PROG_RST[..sos + 300]).map(|l| l.width), Err(CoverError::Bad));
    // Bytes changed one at a time across the headers and the first scan.
    let mut data = PROG_RST.to_vec();
    for i in (2..4000.min(data.len())).step_by(7) {
        let old = data[i];
        for new in [0x00, 0xFF, old ^ 0x5A] {
            data[i] = new;
            assert!(sane(dc::decode(&data)), "byte {i} as {new:#x}");
        }
        data[i] = old;
    }
    // Not a progressive JPEG.
    assert_eq!(dc::decode(include_bytes!("../reader/testdata/cover-named.epub")).map(|l| l.width), Err(CoverError::Bad));
    assert_eq!(dc::decode(&[0xFF, 0xD8, 0xFF, 0xD9]).map(|l| l.width), Err(CoverError::Bad));
}

/// A hand-built progressive JPEG, 8 px high and `blocks` × 8 wide, gray, with
/// a 16-bit quantizer of `q` and one DC code (`0`) meaning category `s`,
/// every block's difference all ones (the largest of its category).
fn crafted(blocks: usize, q: u16, s: u8, precision: u8) -> Vec<u8> {
    let mut j = vec![0xFF, 0xD8];
    // DQT: one 16-bit table, its DC step `q`.
    j.extend_from_slice(&[0xFF, 0xDB, 0, 131, 0x10]);
    j.extend_from_slice(&q.to_be_bytes());
    j.extend_from_slice(&[1; 126]);
    // SOF2: precision, height 8, width, one component (id 1, 1×1, table 0).
    let width = u16::try_from(blocks * 8).unwrap().to_be_bytes();
    j.extend_from_slice(&[0xFF, 0xC2, 0, 11, precision, 0, 8, width[0], width[1], 1, 1, 0x11, 0]);
    // DHT: DC table 0, one code of length 1 for category `s`.
    j.extend_from_slice(&[0xFF, 0xC4, 0, 20, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, s]);
    // SOS: component 1, table 0, the first DC pass.
    j.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0x00, 0, 0, 0]);
    // Each block: the code `0`, then `s` ones; padded with ones, stuffed.
    let mut bits: Vec<bool> = Vec::new();
    for _ in 0..blocks {
        bits.push(false);
        bits.extend(core::iter::repeat_n(true, usize::from(s)));
    }
    for byte in bits.chunks(8) {
        let b = byte.iter().chain(core::iter::repeat(&true)).take(8).fold(0u8, |acc, &bit| acc << 1 | u8::from(bit));
        j.push(b);
        if b == 0xFF {
            j.push(0);
        }
    }
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

#[test]
fn huge_dc_values_from_a_crafted_file_clamp_and_dont_overflow() {
    // 300 blocks of +2047 with a quantizer of 65535: far past i32.
    let luma = dc::decode(&crafted(300, 65535, 11, 8)).unwrap();
    assert_eq!((luma.width, luma.height), (300, 1));
    assert!(luma.pixels.iter().all(|&p| p == 255));
    // A category past 11 can't be in an 8-bit JPEG (T.81 table F.1).
    assert_eq!(dc::decode(&crafted(2, 65535, 15, 8)).map(|l| l.width), Err(CoverError::Bad));
    // Only 8-bit precision: 12-bit levels center on 2048, not 128.
    assert_eq!(dc::decode(&crafted(2, 1, 1, 12)).map(|l| l.width), Err(CoverError::Bad));
}

#[test]
fn a_progressive_header_claiming_a_huge_picture_is_refused_before_allocating() {
    let mut data = PROG_GRAY.to_vec();
    let sof = data.windows(2).position(|w| w == [0xFF, 0xC2]).unwrap();
    // Height and width: 65535 × 65535, 67 M blocks.
    data[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(dc::decode(&data).map(|l| l.width), Err(CoverError::Bad));
}

#[test]
fn a_cache_file_of_an_older_format_is_made_again() {
    let mut s = storage();
    let k = key(&mut s, "/a.epub");
    let path = cache_path(k, 40, 60, Fit::Crop);
    // A file in place, but from an older format.
    let mut old = first_bytes_kcv2(k);
    old.extend_from_slice(&[0; 20 * 60]);
    s.files.insert(path, old);
    make(&mut s, "/a.epub", &[(40, 60, Fit::Crop)]).unwrap();
    assert!(cached(&mut s, "/a.epub", 40, 60, Fit::Crop).unwrap().is_some());
}

/// A version 2 header: same layout, older magic.
fn first_bytes_kcv2(hash: u64) -> Vec<u8> {
    let mut h = b"KCV2".to_vec();
    h.extend_from_slice(&hash.to_le_bytes());
    h.extend_from_slice(&40u16.to_le_bytes());
    h.extend_from_slice(&60u16.to_le_bytes());
    h
}
