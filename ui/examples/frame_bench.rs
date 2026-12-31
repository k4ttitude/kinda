//! The panel's per-phase frame build for real page turns, on the PC: book
//! pages drawn through `Reader` into the panel's `Gray`, then the rows
//! `Epd::scan_rewriting` rebuilds for each phase of the trimmed GC16.
//!
//! ```text
//! cargo run -p kinda-ui --release --example frame_bench -- BOOK.epub [--toc I] [--size PX] [--line-height PCT] [--margins T B L R] [--pages N] [--aa on|off] [--hinting off|light|full] [--weight 16THS] [--darkness PCT] [--font FILE] [--dump DIR]
//! ```
//!
//! On the device `schedule::phase_period` sets a phase's length from the
//! first frame's row times, built on both cores. The build costs about the
//! same per driven chunk on every page, so the number to watch is the driven
//! chunks a turn has. "device period" estimates the device's `of N us` for
//! each turn from a fit of the 2026-12-12 device logs (`DEVICE_ROW_US`,
//! `DEVICE_DRIVEN_US`): on one core, as before step 3 (the first frame plus
//! `phase_period`'s old margin), and on two. "phase mean" is the cost of one
//! rebuild, over every phase of the table (the device skips a rebuild when a
//! phase repeats). Times are the fastest of 20 warm runs: good for comparing
//! commits and pages, not as device times, where the first frame reads cold
//! PSRAM. Last, the phases and table builds a turn takes through the trimmed
//! GC16, through `ALIGNED`, and through `EVEN_BLACK`, which the firmware
//! drives with, then the net push black pixels hold after each turn. `--dump` writes each page's `Gray` bytes, so
//! another commit's frame code can time the same pages.

use std::{error::Error, rc::Rc, time::Instant};

use kinda_panel::{
    FrameRow, GATE_ROWS, ROW_WORDS,
    drive::PAGE_LEAD_PHASES,
    image::{Active, CHUNKS, Gray, PairTable, Skip, driven_phases},
    schedule, waveform,
};
use kinda_ui::{
    fonts::{Family, Source},
    reader::{
        Reader,
        engine::{FontEngine, Hinting, Render},
        layout::{Margins, Settings},
    },
    storage::{Storage, StorageError},
};

/// Files in memory, so the disk isn't measured.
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
        let rest = usize::try_from(offset).ok().and_then(|o| file.get(o..)).unwrap_or(&[]);
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.0.insert(String::from(path), data.to_vec());
        Ok(())
    }
}

/// Repeats of each turn's build, for a steady time.
const REPEATS: u32 = 20;

/// `--hinting`'s value.
fn hinting(name: &str) -> Result<Hinting, String> {
    match name {
        "off" => Ok(Hinting::Off),
        "light" => Ok(Hinting::Light),
        "full" => Ok(Hinting::Full),
        other => Err(format!("--hinting takes off, light or full, not {other:?}")),
    }
}

/// The font in `file` as a family of one face, or the built-in one.
fn family(file: Option<&str>, storage: &mut Mem) -> Result<Family, Box<dyn Error>> {
    let Some(file) = file else { return Ok(Family::builtin()) };
    storage.0.insert(String::from("/font"), std::fs::read(file)?);
    Ok(Family { name: String::from("bench"), faces: [Some(Source::Card(String::from("/font"))), None, None, None] })
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let book = args.next().ok_or("give an EPUB or TXT path")?;
    let (mut toc, mut size, mut pages, mut dump) = (None, 32, 14, None);
    let mut render = Render::default();
    let mut font: Option<String> = None;
    let mut settings = Settings::default();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--toc" => toc = Some(value()?.parse()?),
            "--size" => size = value()?.parse()?,
            "--line-height" => settings.line_height = value()?.parse()?,
            "--margins" => {
                let (top, bottom, left, right) = (value()?.parse()?, value()?.parse()?, value()?.parse()?, value()?.parse()?);
                settings.margins = Margins { top, bottom, left, right };
            }
            "--pages" => pages = value()?.parse()?,
            "--aa" => {
                render.antialias = match value()?.as_str() {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("--aa takes on or off, not {other:?}").into()),
                }
            }
            "--hinting" => render.hinting = hinting(&value()?)?,
            "--darkness" => render.darkness = value()?.parse()?,
            "--font" => font = Some(value()?),
            "--weight" => render.weight16 = value()?.parse()?,
            "--dump" => dump = Some(value()?),
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let ext = book.rsplit_once('.').map_or("epub", |(_, e)| e);
    let path = format!("/book.{ext}");
    let mut storage = Mem([(path.clone(), std::fs::read(&book)?)].into_iter().collect());
    // The device's defaults: built-in font, `Settings` and `Render` as shipped.
    let settings = Settings { size, ..settings };
    let family = family(font.as_deref(), &mut storage)?;
    let engine = FontEngine::load(&mut storage, &family).map_err(|e| format!("{e:?}"))?;
    engine.set_render(render);
    let mut reader = Reader::open(&mut storage, &path, settings, Rc::new(engine)).map_err(|e| format!("{e:?}"))?;
    if let Some(i) = toc {
        reader.go_to_toc(&mut storage, i).map_err(|e| format!("{e:?}"))?;
    }
    let mut images = Vec::new();
    for _ in 0..pages {
        let mut gray = Gray::new();
        let Ok(()) = reader.draw(&mut gray);
        images.push(gray);
        if !reader.turn(&mut storage, true).map_err(|e| format!("{e:?}"))? {
            break;
        }
    }
    if let Some(dir) = &dump {
        std::fs::create_dir_all(dir)?;
        for (i, g) in images.iter().enumerate() {
            std::fs::write(format!("{dir}/page{i:02}.gray"), g.as_bytes())?;
        }
    }
    let mut pairs = pair_table();
    let mut frame = vec![[0u32; ROW_WORDS]; GATE_ROWS];
    println!("turn  driven  white   first frame  rebuild mean ns/driven   device period: one core, two cores");
    let (mut sum_driven, mut sum_phase, mut turns) = (0usize, 0.0, 0u32);
    let (mut sum_one, mut sum_two) = (0u64, 0u64);
    for (i, w) in images.windows(2).enumerate() {
        let [old, new] = w else { continue };
        let active = old.active(new, 0..GATE_ROWS, 0..CHUNKS, Skip::Nothing);
        let (driven, white) = (active.driven_chunks() as usize, active.white_chunks());
        let first_us = time_us(|| build(old, new, &mut pairs, &active, &mut frame, &waveform::GC16_FAST[0]));
        let phases_us = time_us(|| {
            for phase in &waveform::GC16_FAST {
                build(old, new, &mut pairs, &active, &mut frame, phase);
            }
        }) / waveform::GC16_FAST.len() as f64;
        let (one, two) = device_periods(&active);
        println!(
            "{i:>4}  {driven:>6}  {white:>5}   {first_us:>8.1} us  {phases_us:>8.1} us  {:>8.2}   {one:>6} us {two:>6} us",
            phases_us * 1e3 / driven.max(1) as f64
        );
        sum_one += u64::from(one);
        sum_two += u64::from(two);
        sum_driven += driven;
        sum_phase += phases_us;
        turns += 1;
    }
    let turns_f = f64::from(turns.max(1));
    println!(
        "mean of {turns} turns: {:.0} driven chunks of {} ({:.1}%), {:.1} us a phase",
        sum_driven as f64 / turns_f,
        GATE_ROWS * CHUNKS,
        sum_driven as f64 / turns_f * 100.0 / (GATE_ROWS * CHUNKS) as f64,
        sum_phase / turns_f
    );
    println!(
        "device period estimate: {} us a phase on one core, {} us on two",
        sum_one / u64::from(turns.max(1)),
        sum_two / u64::from(turns.max(1))
    );
    print_phase_counts(&images);
    print_net_push(&images);
    Ok(())
}

/// A gate row's rebuild on the device: a fixed part (the row's masks and
/// its white chunks) and a part per driven chunk, µs. A least-squares fit
/// of first frame less table against driven chunks over 9 page turns in the
/// 2026-12-12 device logs (21,457 to 32,240 chunks; worst error 245 µs).
const DEVICE_ROW_US: f64 = 8.35;
const DEVICE_DRIVEN_US: f64 = 0.3325;
/// A `PairTable` build on the device (log: `table 1084 us`).
const DEVICE_TABLE_US: u32 = 1_084;
/// The firmware's `POLL_US` and `TIMING` (`fw/src/main.rs`).
const DEVICE_POLL_US: u32 = 460;
const DEVICE_TIMING: schedule::Timing = schedule::Timing { row_us: 16.9, lead_us: 40, jitter_us: 100 };

/// The device's phase period for this turn, estimated from its driven
/// chunks per row: on one core as before step 3 (the whole first frame,
/// then its margin of 1/16 and 300 µs, at least 13.3 ms), and on two cores
/// through `schedule::phase_period`.
fn device_periods(active: &Active) -> (u32, u32) {
    let costs: Vec<u32> = active.row_driven_chunks().map(|d| (DEVICE_ROW_US + DEVICE_DRIVEN_US * f64::from(d)).round() as u32).collect();
    let first = DEVICE_TABLE_US + costs.iter().sum::<u32>();
    let one = (first + first / 16 + 300).max(13_300);
    let two = schedule::phase_period(costs, 0, DEVICE_TABLE_US, DEVICE_POLL_US, schedule::Cores::Two, &DEVICE_TIMING);
    (one, two)
}

/// For the trimmed GC16 (`GC16_FAST`), `ALIGNED` and `EVEN_BLACK` (page turns,
/// new screens and taps), on every phase at once: the phases each turn
/// drives (`driven_phases` with the firmware's lead phases) and the tables it
/// builds (one per phase that differs from the one before), as means over the
/// turns.
fn print_phase_counts(images: &[Gray]) {
    print_table_counts("gc16_fast", &waveform::GC16_FAST, images);
    print_table_counts("aligned", &waveform::ALIGNED, images);
    print_table_counts("even_black", &waveform::EVEN_BLACK, images);
}

/// The push black pixels hold after each turn, per table: darken minus
/// lighten frames, summed per pixel over the turns so far (0 on the first
/// page), as a mean over the pixels that are black on the new page, and the
/// most any pixel of the page holds (over-darkened, whatever it shows now). A
/// count of frames, not a model of the ink.
fn print_net_push(images: &[Gray]) {
    println!("net push after each turn: mean of the black pixels / most of any pixel");
    let tables: [(&str, &[waveform::Phase]); 4] =
        [("gc16", &waveform::GC16), ("gc16_fast", &waveform::GC16_FAST), ("aligned", &waveform::ALIGNED), ("even_black", &waveform::EVEN_BLACK)];
    for (name, table) in tables {
        let net: Vec<i32> = (0..256).map(|pair| (0..table.len()).map(|p| net_frame(table, pair >> 4, pair & 15, p)).sum()).collect();
        let mut push = vec![0i32; images.first().map_or(0, |g| g.as_bytes().len() * 2)];
        print!("{name:>13}");
        for w in images.windows(2) {
            let [old, new] = w else { continue };
            let levels = |g: &Gray| g.as_bytes().iter().flat_map(|b| [b >> 4, b & 15]).map(usize::from).collect::<Vec<_>>();
            let (mut sum, mut black) = (0i64, 0i64);
            for ((push, from), to) in push.iter_mut().zip(levels(old)).zip(levels(new)) {
                *push += net[from << 4 | to];
                if to == 0 {
                    sum += i64::from(*push);
                    black += 1;
                }
            }
            print!(" {:>6.1}/{:<3}", sum as f64 / black.max(1) as f64, push.iter().max().unwrap_or(&0));
        }
        println!();
    }
}

/// What phase `p` of `table` adds to a pixel's push: 1 darkens, -1 lightens, 0 leaves it.
fn net_frame(table: &[waveform::Phase], from: usize, to: usize, p: usize) -> i32 {
    match waveform::code_of(table, from, to, p) {
        0b01 => 1,
        0b10 => -1,
        _ => 0,
    }
}

/// One line of `print_phase_counts`.
fn print_table_counts(name: &str, table: &[waveform::Phase], images: &[Gray]) {
    let (mut phases, mut tables, mut turns, mut first) = (0usize, 0usize, 0usize, usize::MAX);
    for w in images.windows(2) {
        let [old, new] = w else { continue };
        let driven = driven_phases(table, old, new, 0..GATE_ROWS, 0..CHUNKS, PAGE_LEAD_PHASES);
        first = first.min(driven.start);
        let run = table.get(driven).unwrap_or(&[]);
        phases += run.len();
        tables += run.iter().enumerate().filter(|&(i, p)| i == 0 || run.get(i - 1) != Some(p)).count();
        turns += 1;
    }
    let turns = turns.max(1) as f64;
    println!("{name}: {:.1} phases a turn from phase {first}, {:.1} tables", phases as f64 / turns, tables as f64 / turns);
}

/// One phase's rows, as `scan_rewriting` rebuilds them: the table, then
/// every gate row.
fn build(old: &Gray, new: &Gray, pairs: &mut PairTable, active: &Active, frame: &mut [FrameRow], phase: &waveform::Phase) {
    pairs.build(phase, Skip::Nothing);
    for (row, words) in frame.iter_mut().enumerate() {
        old.phase_row(new, pairs, active, 0, row, words);
    }
    std::hint::black_box(&frame);
}

/// The 64 KB lookup table, on the heap as the device keeps it off the stack.
#[expect(clippy::large_stack_arrays, reason = "a host tool on an 8 MB main stack: the table passes through it once")]
fn pair_table() -> Box<PairTable> {
    Box::new(PairTable([0; 65536]))
}

/// The fastest of `REPEATS` runs of `f`, in µs.
fn time_us(mut f: impl FnMut()) -> f64 {
    (0..REPEATS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e6
        })
        .fold(f64::INFINITY, f64::min)
}
