//! Draw time of the UI's own screens (Home, Settings, Controls), which are
//! mostly baked Inter text: `Ui::render` N times each on a fresh card folder.
//!
//! ```text
//! cargo run -p kinda-ui --release --example screen_bench
//! ```
//!
//! A host number, not the device's `drawn in N ms`, but the same draw code,
//! so it shows what a change to the text drawing costs relatively.

#[path = "../../sim/src/storage.rs"]
mod storage;

use std::{convert::Infallible, time::Instant};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{Event, SCREEN_SIZE, Ui};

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

const RUNS: u32 = 200;

fn main() {
    let card = std::env::temp_dir().join("kinda-screen-bench-sd");
    // A fresh card, so every run starts from the defaults.
    drop(std::fs::remove_dir_all(&card));
    std::fs::create_dir_all(&card).expect("card folder");
    let mut ui = Ui::new(storage::DirStorage::new(card));
    let mut screen = Count(0);
    let Ok(_) = ui.render(&mut screen);
    // Each lap: Home, Settings, Controls and back. A screen only draws when it
    // changed, so a lap forces one draw of each. Taps are the simulator's walk.
    let lap = [
        ("settings", Point::new(150, 1165)),
        ("controls", Point::new(300, 2 + 48 + 96 + 2 * 120 + 60)),
        ("settings", Point::new(40, 90)),
        ("home", Point::new(40, 90)),
    ];
    let mut totals = [0.0f64; 4];
    for _ in 0..RUNS {
        for (i, &(_, tap)) in lap.iter().enumerate() {
            ui.handle(Event::Tap(tap));
            let t = Instant::now();
            let Ok(_) = ui.render(&mut screen);
            totals[i] += t.elapsed().as_secs_f64() * 1e3;
        }
    }
    for (&(name, _), total) in lap.iter().zip(totals) {
        println!("{name}: {:.3} ms a draw", total / f64::from(RUNS));
    }
    println!("ended on {:?}, {} ink", ui.screen(), screen.0);
}
