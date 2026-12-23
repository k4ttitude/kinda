//! Page turns through the whole UI, as the firmware runs them: `Ui::render`
//! after each Next key, on a copy of a card folder (its `/.kinda/` state,
//! fonts and the book home shows first).
//!
//! ```text
//! cargo run -p kinda-ui --release --example ui_bench -- CARD_DIR [--pages N] [--ahead]
//! ```
//!
//! With `--ahead`, each turn runs as the firmware runs it with the page
//! drawn ahead: `Ui::prerender` while idle, then `Ui::take_prerendered`
//! (or `render` when the turn leaves the chapter) after the key.
//!
//! The firmware's log line `drawn in N ms` times the same `render` call.
//! `reader_bench` and `glyph_bench` draw through `Reader` or the engine
//! alone and miss anything the UI adds around a page.

#[path = "../../sim/src/storage.rs"]
mod storage;

use std::{convert::Infallible, error::Error, path::Path, time::Instant};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{Event, Key, SCREEN_SIZE, Ui};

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

/// Copies the card's `.kinda` folder and the book `state.json` names first,
/// so the run never writes to the card itself.
fn copy_card(card: &Path, to: &Path) -> Result<(), Box<dyn Error>> {
    fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() { copy_dir(&entry.path(), &target)? } else { std::fs::copy(entry.path(), target).map(drop)? }
        }
        Ok(())
    }
    copy_dir(&card.join(".kinda"), &to.join(".kinda"))?;
    let state: serde_json::Value = serde_json::from_slice(&std::fs::read(card.join(".kinda/state.json"))?)?;
    let book = state["recent"][0].as_str().ok_or("state.json names no recent book")?;
    if book.split('/').any(|part| part == "..") {
        return Err("the recent book's path leaves the card".into());
    }
    let target = to.join(book.trim_start_matches('/'));
    std::fs::create_dir_all(target.parent().ok_or("book path")?)?;
    std::fs::copy(card.join(book.trim_start_matches('/')), target)?;
    println!("book: {book}");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let card = std::path::PathBuf::from(args.next().ok_or("give a card folder")?);
    let mut pages = 30;
    let mut ahead = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pages" => pages = args.next().ok_or("--pages needs a number")?.parse()?,
            "--ahead" => ahead = true,
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let copy = std::env::temp_dir().join("kinda-ui-bench-sd");
    if copy.exists() {
        std::fs::remove_dir_all(&copy)?;
    }
    copy_card(&card, &copy)?;
    let mut ui = Ui::new(storage::DirStorage::new(copy));
    let mut screen = Count(0);
    let Ok(_) = ui.render(&mut screen);
    // Home's "Continue reading" card opens the book.
    ui.handle(Event::Tap(Point::new(100, 250)));
    let t = Instant::now();
    // The "Loading" popup, the job behind it, then the page.
    let Ok(_) = ui.render(&mut screen);
    ui.work();
    let Ok(_) = ui.render(&mut screen);
    println!("open and first page: {:.1} ms, screen {:?}", t.elapsed().as_secs_f64() * 1e3, ui.screen());
    let mut times = Vec::new();
    let mut spare = Count(0);
    let (mut idle, mut drawn_ahead) = (Vec::new(), 0);
    for _ in 0..pages {
        if ahead {
            let t = Instant::now();
            let Ok(_) = ui.prerender(&mut spare);
            idle.push(t.elapsed().as_secs_f64() * 1e3);
        }
        ui.handle(Event::Key(Key::Next));
        let t = Instant::now();
        if ahead && ui.take_prerendered().is_some() {
            drawn_ahead += 1;
            std::mem::swap(&mut screen, &mut spare);
        } else {
            let Ok(_) = ui.render(&mut screen);
        }
        times.push(t.elapsed().as_secs_f64() * 1e3);
        ui.persist();
    }
    if ahead {
        let mean = idle.iter().sum::<f64>() / idle.len().max(1) as f64;
        println!("drawn ahead: {drawn_ahead} of {} turns, idle prerender mean {mean:.2} ms", times.len());
    }
    if times.is_empty() {
        return Ok(());
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    println!(
        "{} page turns: render mean {mean:.2} ms, median {:.2}, max {:.2} ({} ink)",
        times.len(),
        times[times.len() / 2],
        times[times.len() - 1],
        screen.0
    );
    Ok(())
}
