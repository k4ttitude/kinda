//! Page draws through `Reader`, as the device draws them: an EPUB, a font
//! family from files, and typography settings, on the PC.
//!
//! ```text
//! cargo run -p kinda-ui --release --example reader_bench -- BOOK.epub [--font REGULAR ITALIC BOLD BOLDITALIC] [--size PX] [--pages N] [--at FRACTION] [--hinting off|light|full] [--letter-spacing PX]
//! ```
//!
//! `glyph_bench` draws a TXT chapter from a bare engine; this one goes
//! through `Reader::open` and `Reader::draw`, so it covers what a book adds:
//! EPUB runs in several faces, headings, and the reader's own state. It
//! prints the open time and the draw time a page, and the engine's shaping
//! calls and rasterized glyphs.

use std::{convert::Infallible, error::Error, rc::Rc, time::Instant};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{
    SCREEN_SIZE,
    fonts::{Family, Source},
    reader::{
        Reader,
        engine::{FontEngine, Hinting, Render},
        layout::{Margins, Settings},
    },
    storage::{Storage, StorageError},
};

/// Files in memory, so the card's speed isn't measured.
struct Mem(std::collections::BTreeMap<String, Vec<u8>>);

impl Storage for Mem {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        Ok(Vec::new())
    }
    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        Ok(Vec::new())
    }
    fn files(&mut self, _: &str, _: fn(&str) -> bool, _: usize) -> Result<Vec<String>, StorageError> {
        Ok(Vec::new())
    }
    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.0.remove(path);
        Ok(())
    }
    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        self.0.get(path).map(|f| f.len() as u64).ok_or(StorageError::NotFound)
    }
    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        let file = self.0.get(path).ok_or(StorageError::NotFound)?;
        let rest = file.get(offset as usize..).unwrap_or(&[]);
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.0.insert(String::from(path), data.to_vec());
        Ok(())
    }
}

/// The device's heap: esp-alloc's first-fit free list
/// (`linked_list_allocator`), over a 64 MB arena here. Each allocation walks
/// the free blocks from the start, so its cost grows with the holes that
/// earlier allocations left; the PC's own allocator hides that. Also counts
/// allocations.
struct FirstFit {
    // A spin lock: on macOS a `std` mutex allocates when first locked, which
    // would call back into this allocator and hang.
    heap: linked_list_allocator::LockedHeap,
    ready: std::sync::Once,
}

const ARENA_BYTES: usize = 64 << 20;

static ALLOCS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// SAFETY: `ready` gives the heap its arena once, before the first allocation;
// the lock serializes the rest.
unsafe impl std::alloc::GlobalAlloc for FirstFit {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        self.ready.call_once(|| {
            // SAFETY: 64 MB at 16-byte alignment is a valid layout.
            let arena_layout = unsafe { std::alloc::Layout::from_size_align_unchecked(ARENA_BYTES, 16) };
            // SAFETY: a non-zero size.
            let arena = unsafe { std::alloc::System.alloc(arena_layout) };
            if arena.is_null() {
                std::alloc::handle_alloc_error(arena_layout);
            }
            // SAFETY: the system allocator's own block, never freed, handed
            // to this heap alone.
            unsafe { self.heap.lock().init(arena, ARENA_BYTES) }
        });
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut heap = self.heap.lock();
        heap.allocate_first_fit(layout).map_or(std::ptr::null_mut(), |p| p.as_ptr())
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        let mut heap = self.heap.lock();
        // SAFETY: `ptr` came from `alloc` with `layout` (the caller's contract).
        unsafe { heap.deallocate(std::ptr::NonNull::new_unchecked(ptr), layout) }
    }
}

#[global_allocator]
static GLOBAL: FirstFit = FirstFit { heap: linked_list_allocator::LockedHeap::empty(), ready: std::sync::Once::new() };

/// Counts the pixels drawn, so nothing is optimized away.
struct Count(u64);

impl OriginDimensions for Count {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for Count {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        for Pixel(_, c) in pixels {
            self.0 += u64::from(c.luma() < 15);
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let book = args.next().ok_or("give an EPUB or TXT path")?;
    // The device's default hinting.
    let (mut font, mut size, mut pages, mut hinting, mut at, mut letter_spacing) = (None, 42, 20, Hinting::default(), 0.0, 0);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--font" => font = Some([value()?, value()?, value()?, value()?]),
            "--size" => size = value()?.parse()?,
            "--pages" => pages = value()?.parse()?,
            "--letter-spacing" => letter_spacing = value()?.parse()?,
            "--at" => at = value()?.parse()?,
            "--hinting" => {
                hinting = match value()?.as_str() {
                    "off" => Hinting::Off,
                    "light" => Hinting::Light,
                    "full" => Hinting::Full,
                    other => return Err(format!("unknown hinting {other}").into()),
                }
            }
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let ext = book.rsplit_once('.').map_or("epub", |(_, e)| e);
    let path = format!("/book.{ext}");
    let mut files: Vec<(String, Vec<u8>)> = vec![(path.clone(), std::fs::read(&book)?)];
    let family = match &font {
        Some(faces) => {
            let mut sources = [None, None, None, None];
            for (i, f) in faces.iter().enumerate() {
                let card = format!("/.kinda/fonts/{i}.otf");
                files.push((card.clone(), std::fs::read(f)?));
                sources[i] = Some(Source::Card(card));
            }
            Family { name: String::from("bench"), faces: sources }
        }
        None => Family::builtin(),
    };
    let mut storage = Mem(files.into_iter().collect());
    // The sim card's typography (state.json): line height 2, margins 52/56/56/40.
    let settings = Settings {
        size,
        line_height: 200,
        letter_spacing,
        margins: Margins { top: 52, bottom: 56, left: 56, right: 40 },
        ..Settings::default()
    };
    let engine = FontEngine::load(&mut storage, &family).map_err(|e| format!("{e:?}"))?;
    engine.set_render(Render { darkness: 100, hinting, ..engine.render() });
    let engine = Rc::new(engine);
    let t = Instant::now();
    let mut reader = Reader::open(&mut storage, &path, settings, engine.clone()).map_err(|e| format!("{e:?}"))?;
    if at > 0.0 {
        reader.go_to_progress(&mut storage, at).map_err(|e| format!("{e:?}"))?;
    }
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    let (shaped, rasterized) = (engine.shaped(), engine.rasterized());
    let mut ink = Count(0);
    let mut drawn: u32 = 0;
    let mut draw_s = 0.0;
    let mut allocs = 0;
    for _ in 0..pages {
        let a = ALLOCS.load(std::sync::atomic::Ordering::Relaxed);
        let t = Instant::now();
        let Ok(()) = reader.draw(&mut ink);
        draw_s += t.elapsed().as_secs_f64();
        allocs += ALLOCS.load(std::sync::atomic::Ordering::Relaxed) - a;
        drawn += 1;
        if !reader.turn(&mut storage, true).map_err(|e| format!("{e:?}"))? {
            break;
        }
    }
    println!(
        "open {open_ms:.1} ms; {drawn} pages, draw {:.3} ms a page, {} allocations a page; {} shaping calls, {} glyphs rasterized ({} ink)",
        draw_s * 1e3 / f64::from(drawn.max(1)),
        allocs / u64::from(drawn.max(1)),
        engine.shaped() - shaped,
        engine.rasterized() - rasterized,
        ink.0
    );
    Ok(())
}
