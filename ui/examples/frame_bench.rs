//! The panel's per-phase frame build for real page turns, on the PC: book
//! pages drawn through `Reader` into the panel's `Gray`, then the rows
//! `Epd::scan_rewriting` rebuilds for each phase of the trimmed GC16.
//!
//! ```text
//! cargo run -p kinda-ui --release --example frame_bench -- BOOK.epub [--toc I] [--size PX] [--line-height PCT] [--margins T B L R] [--pages N] [--aa on|off] [--dump DIR]
//! ```
//!
//! On the device `image::phase_period` sets a phase's length from the first
//! frame's build: once that build runs past the 13.3 ms scan floor, as at
//! 15 to 18 ms, a slower build is a longer phase. The build costs about the
//! same per driven chunk on every page, so the number to watch is the driven
//! chunks a turn has. "phase mean" is the cost of one rebuild, over every
//! phase of the table (the device skips a rebuild when a phase repeats).
//! Times are the fastest of 20 warm runs: good for comparing commits and
//! pages, not as device times, where the first frame reads cold PSRAM.
//!
//! The sweep columns time the same turns through the ripple of
//! clear-then-draw (`kinda_panel::ripple`, `waveform::CLEAR_DRAW`): "busiest"
//! is the frame the device times for the period (the tick that builds the
//! most tables), "tick mean" a rebuild over every
//! tick, and "tables" the `PairTable` builds a whole sweep makes. `--dump` writes each
//! page's `Gray` bytes, so another commit's frame code can time the same
//! pages.

use std::{error::Error, rc::Rc, time::Instant};

use kinda_panel::{
    FrameRow, GATE_ROWS, ROW_WORDS,
    image::{Active, CHUNKS, Gray, PairTable, Skip, driven_phases},
    ripple::{Ripple, Sweep},
    waveform::{self, AlignedCut, AlignedScope},
};
use kinda_ui::{
    fonts::Family,
    reader::{
        Reader,
        engine::{FontEngine, Render},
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

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let book = args.next().ok_or("give an EPUB or TXT path")?;
    let (mut toc, mut size, mut pages, mut antialias, mut dump) = (None, 32, 14, true, None);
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
                antialias = match value()?.as_str() {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("--aa takes on or off, not {other:?}").into()),
                }
            }
            "--dump" => dump = Some(value()?),
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let ext = book.rsplit_once('.').map_or("epub", |(_, e)| e);
    let path = format!("/book.{ext}");
    let mut storage = Mem([(path.clone(), std::fs::read(&book)?)].into_iter().collect());
    // The device's defaults: built-in font, `Settings` and `Render` as shipped.
    let settings = Settings { size, ..settings };
    let engine = FontEngine::load(&mut storage, &Family::builtin()).map_err(|e| format!("{e:?}"))?;
    engine.set_render(Render { antialias, ..Render::default() });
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
    println!("turn  driven  white   first frame  rebuild mean ns/driven   sweep busiest  tick mean  tables");
    let (mut sum_driven, mut sum_phase, mut turns) = (0usize, 0.0, 0u32);
    let (mut sum_busiest, mut sum_tick, mut sum_tables) = (0.0, 0.0, 0u32);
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
        let (busiest_us, tick_us, tables) = time_sweep(old, new, &mut pairs, &active, &mut frame);
        println!(
            "{i:>4}  {driven:>6}  {white:>5}   {first_us:>8.1} us  {phases_us:>8.1} us  {:>8.2}   {busiest_us:>8.1} us  {tick_us:>6.1} us  {tables:>6}",
            phases_us * 1e3 / driven.max(1) as f64
        );
        sum_driven += driven;
        sum_phase += phases_us;
        turns += 1;
        (sum_busiest, sum_tick, sum_tables) = (sum_busiest + busiest_us, sum_tick + tick_us, sum_tables + tables);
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
        "sweep: {} ticks a turn, busiest frame {:.1} us, {:.1} us a tick, {:.0} tables a turn",
        Ripple::new(&waveform::CLEAR_DRAW, Skip::Nothing).ticks(),
        sum_busiest / turns_f,
        sum_tick / turns_f,
        f64::from(sum_tables) / turns_f
    );
    print_phase_counts(&images);
    Ok(())
}

/// The firmware's `FAST_LEAD_PHASES` (`fw/src/main.rs`): no-op phases a
/// page turn scans before the first driven one. Keep the two the same.
const FAST_LEAD_PHASES: usize = 1;

/// For Fade (`GC16_FAST`, also other screens) and Aligned at each of its
/// tuning choices (`waveform::aligned_into`), on every phase at once: the
/// phases each turn drives (`driven_phases` with the firmware's lead
/// phases) and the tables it builds (one per phase that differs from the one
/// before), as means over the turns.
fn print_phase_counts(images: &[Gray]) {
    print_table_counts("fade", &waveform::GC16_FAST, images);
    for scope in [AlignedScope::Edges, AlignedScope::All] {
        for from_phase in waveform::ALIGNED_CUT_PHASES {
            let mut table = waveform::GC16_FAST;
            let cut = AlignedCut { from_phase, scope };
            waveform::aligned_into(&mut table, cut);
            print_table_counts(&format!("aligned({cut:?})"), &table, images);
        }
    }
}

/// One line of `print_phase_counts`.
fn print_table_counts(name: &str, table: &[waveform::Phase], images: &[Gray]) {
    let (mut phases, mut tables, mut turns, mut first) = (0usize, 0usize, 0usize, usize::MAX);
    for w in images.windows(2) {
        let [old, new] = w else { continue };
        let driven = driven_phases(table, old, new, 0..GATE_ROWS, 0..CHUNKS, FAST_LEAD_PHASES);
        first = first.min(driven.start);
        let run = table.get(driven).unwrap_or(&[]);
        phases += run.len();
        tables += run.iter().enumerate().filter(|&(i, p)| i == 0 || run.get(i - 1) != Some(p)).count();
        turns += 1;
    }
    let turns = turns.max(1) as f64;
    println!("{name}: {:.1} phases a turn from phase {first}, {:.1} tables", phases as f64 / turns, tables as f64 / turns);
}

/// A forward sweep of clear-then-draw from `old` to `new`: the busiest
/// frame's build and the mean tick's, in µs, and the tables it builds.
fn time_sweep(old: &Gray, new: &Gray, pairs: &mut PairTable, active: &Active, frame: &mut [FrameRow]) -> (f64, f64, u32) {
    let sweep = Ripple::new(&waveform::CLEAR_DRAW, Skip::Nothing);
    let busiest_us = time_us(|| ripple_frame(old, new, pairs, active, frame, &mut Ripple::new(&waveform::CLEAR_DRAW, Skip::Nothing), sweep.costliest_tick()));
    let mut tables = 0;
    let tick_us = time_us(|| {
        let mut ripple = Ripple::new(&waveform::CLEAR_DRAW, Skip::Nothing);
        for tick in 0..sweep.ticks() {
            ripple_frame(old, new, pairs, active, frame, &mut ripple, tick);
        }
        tables = ripple.builds();
    }) / sweep.ticks() as f64;
    (busiest_us, tick_us, tables)
}

/// One tick's rows of a forward sweep, in scan order as `scan_rewriting`
/// rebuilds them.
fn ripple_frame(old: &Gray, new: &Gray, pairs: &mut PairTable, active: &Active, frame: &mut [FrameRow], ripple: &mut Ripple<'_>, tick: usize) {
    let plan = ripple.plan(tick, Sweep::Forward);
    for (row, words) in frame.iter_mut().enumerate() {
        ripple.row(&plan, old, new, pairs, active, 0, row, words);
    }
    std::hint::black_box(&frame);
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
