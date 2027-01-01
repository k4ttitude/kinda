//! The radio's part in the emulator: networks that don't exist, so the
//! screens can be tried without one.

use std::{error::Error, path::Path};

use embedded_graphics::prelude::Point;
use kinda_ui::{
    Event, Key, Ui,
    net::{DeviceKey, Done, Failure, Job, Lock, Network, Online, Ssid},
    stats::Timestamp,
};

use crate::{framebuffer::Framebuffer, storage::DirStorage};

/// Joining a made-up network works with any password but this one.
const WRONG: &str = "wrong-password";

/// Seals the emulator's card. No secret, so neither are passwords typed here.
pub fn device_key() -> Option<DeviceKey> {
    DeviceKey::from_chip(*b"the emulator's i", [2, 0, 0, 0, 0, 1])
}

/// Does `job` the way the firmware would.
pub fn run(job: &Job, utc: Option<u64>) -> Done {
    match job {
        Job::Look => Done::Found(
            [("cafe-guest", Lock::Open, -58), ("Nhà Lan", Lock::Password, -66), ("TP-LINK_4F21", Lock::Password, -71), ("office", Lock::Unsupported, -80), ("home-5G", Lock::Password, -45)]
                .into_iter()
                .filter_map(|(name, lock, dbm)| Some(Network { ssid: Ssid::new(name.as_bytes())?, lock, dbm }))
                .collect(),
        ),
        Job::Join(access) if access.password.as_ref().is_some_and(|p| p.reveal() == WRONG) => Done::Failed(Failure::Password),
        Job::Join(_) => Done::Joined(Online { address: [192, 168, 1, 23], utc }),
    }
}

/// A picture's name, the taps that lead there, and what becomes of the job
/// its screen announces, if not what `run` makes of it.
type Step<'a> = (&'a str, &'a [(i32, i32)], Option<Done>);

/// Every network screen as a picture in `dir`, by touch where it can.
pub fn shots(dir: &Path, storage: DirStorage) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    // 2027-01-01 12:00 UTC.
    const UTC: u64 = 1_798_804_800;
    let mut ui = Ui::new(storage);
    ui.set_device_key(device_key());
    ui.set_time(Some(Timestamp(UTC - 946_684_800 + 7 * 3600)));
    let mut fb = Framebuffer::new(kinda_ui::SCREEN_SIZE);
    let mut n = 0;
    // Draws, writes the picture, then does the job that screen announced.
    let mut shoot = |ui: &mut Ui<DirStorage>, name: &str, done: Option<Done>| -> Result<(), Box<dyn Error>> {
        let Ok(_) = ui.render(&mut fb);
        std::fs::write(dir.join(format!("{n:02}-{name}.pgm")), fb.pgm())?;
        println!("{n:02}-{name}: {:?}", ui.screen());
        n += 1;
        if let Some(job) = ui.take_net_job() {
            ui.net_done(done.unwrap_or_else(|| run(&job, Some(UTC))));
            if ui.take_clock_request().is_some() {
                ui.clock_written(true);
            }
        }
        Ok(())
    };
    const TOP: i32 = 2 + 48 + 96;
    const FOOT: i32 = 1214 - 32 - 30;
    let steps: [Step; 21] = [
        ("settings", &[(150, 1165)], None),
        ("wifi-start", &[(300, TOP + 4 * 120 + 60)], None),
        ("wifi-looking", &[(300, FOOT)], None),
        ("wifi-found", &[], None),
        // The third nearby network.
        ("password-empty", &[(300, TOP + 64 + 2 * 96 + 48)], None),
        ("password-typed", &[letter(1, 5), letter(0, 8), letter(1, 0), key(SHIFT, 2), letter(1, 1)], None),
        ("password-shown", &[(620, TOP + 32 + 31 + 16 + 30)], None),
        ("password-symbols", &[key(40, 3)], None),
        ("password-more", &[key(SHIFT, 2)], None),
        ("password-too-short", &[key(600, 3)], None),
        ("password-long", &[letter(0, 1); 30], None),
        ("joining", &[key(600, 3)], Some(Done::Failed(Failure::Password))),
        ("password-wrong", &[], None),
        ("joining-again", &[letter(0, 1), letter(0, 2), letter(0, 3), letter(0, 4), letter(0, 5), letter(0, 6), letter(0, 7), letter(0, 8), key(600, 3)], None),
        ("online", &[], None),
        ("wifi-saved", &[(300, FOOT)], None),
        ("saved", &[(300, TOP + 64 + 48)], None),
        ("connecting", &[(300, FOOT - 76)], Some(Done::Failed(Failure::OutOfReach))),
        ("out-of-reach", &[], None),
        ("unsupported", &[(40, 90), (40, 90), (300, TOP + 64 + 96 + 64 + 3 * 96 + 48)], None),
        ("home", &[], None),
    ];
    for (name, taps, done) in steps {
        if name == "home" {
            ui.handle(Event::Key(Key::Home));
        }
        for &(x, y) in taps {
            ui.handle(Event::Tap(Point::new(x, y)));
        }
        shoot(&mut ui, name, done)?;
    }
    Ok(())
}

/// The keyboard's Shift, left of the third row's letters.
const SHIFT: i32 = 60;

/// A point on the keyboard at `x` in row `row`.
const fn key(x: i32, row: i32) -> (i32, i32) {
    (x, 1214 - 410 + 16 + 44 + row * 98)
}

/// Letter `i` of row `row` (0: ten letters, 1: nine).
const fn letter(row: i32, i: i32) -> (i32, i32) {
    key(9 + 31 + i * 67 + row * 33, row)
}
