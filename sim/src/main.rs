//! Kinda's desktop emulator: the reader's UI in an SDL2 window, with the
//! keyboard for the keys and the mouse for touch. It shows the final image; it
//! does not imitate e-paper refresh or ghosting. Press D to see the image as
//! the black-and-white panel shows it today (grays dithered).
//!
//! The window opens at the panel's real size (58.5 mm wide), from the
//! monitor's DPI; `--ppi N` overrides a DPI the system gets wrong. Press Z to
//! switch to one screen pixel per monitor pixel and back.
//!
//! The SD card is a folder: `--sd DIR`, by default
//! `~/.local/share/kinda-sim/sd`. Put `.epub` and `.txt` books in it; Kinda
//! keeps its data in `DIR/.kinda/` as on the card.
//!
//! The host clock stands in for the RTC. Setting the time in Kinda moves only
//! the sim's clock, until it quits.
//!
//! `kinda-sim [--sd DIR] --shots OUT` runs without a window and writes a PGM
//! image of each screen in a fixed walk to OUT, for checking layouts. The
//! walk runs on a copy of the card without Kinda's saved state, so every run
//! starts from the defaults and the card itself isn't changed.
//!
//! Every update logs the panel drive the firmware would pick and the least
//! time it takes, e.g. `update: Tap, phases 16..36 (20) >= 240 ms (lower
//! bound)`: phases times the 12 ms phase floor (`panel.rs`). The device takes
//! longer when a frame isn't built in time. `--panel-time` holds each new
//! frame back for that time before showing it, and drops taps that queue up
//! meanwhile once an earlier one changes the screen, as the device does.
//! Input queued during the hold is replayed at once, so a press held through
//! an update arrives as a tap, where the device would see a long press.

mod framebuffer;
mod keymap;
mod net;
mod panel;
mod storage;

use std::{
    error::Error,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use embedded_graphics::prelude::Point;
use kinda_ui::{Event, Gestures, Inputs, Key, Refresh, SCREEN_SIZE, Ui, nav::{Came, Drive, Screen}, power::Battery, stats::Timestamp};
use sdl2::{
    event::{Event as SdlEvent, WindowEvent},
    keyboard::Keycode,
    mouse::MouseButton,
    pixels::PixelFormatEnum,
    video::{Window, WindowPos},
};

use framebuffer::Framebuffer;
use kinda_panel::drive::Update;
use panel::Panel;
use storage::DirStorage;

/// The panel's active area is 58.5 mm wide (hardware note).
const PANEL_WIDTH_MM: f32 = 58.5;
/// Share of the usable screen height the window may take.
const MAX_HEIGHT_SHARE: f32 = 0.9;
/// How often to sample inputs while a key or the mouse is down, as the
/// firmware polls its hardware.
const POLL_MS: u32 = 20;

#[expect(clippy::too_many_lines, reason = "the SDL event loop; splitting it is a change of its own")]
fn main() -> Result<(), Box<dyn Error>> {
    let mut sd = default_sd();
    let mut shots_dir = None;
    let mut net_shots_dir = None;
    let mut ppi_override = None;
    let mut panel_time = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--sd" => sd = PathBuf::from(args.next().ok_or("--sd needs a folder")?),
            "--shots" => shots_dir = Some(PathBuf::from(args.next().ok_or("--shots needs a folder")?)),
            "--net-shots" => net_shots_dir = Some(PathBuf::from(args.next().ok_or("--net-shots needs a folder")?)),
            "--ppi" => ppi_override = Some(args.next().and_then(|v| v.parse::<f32>().ok()).ok_or("--ppi needs a number")?),
            "--panel-time" => panel_time = true,
            other => return Err(format!("unknown argument {other:?}; use --sd DIR, --ppi N, --panel-time, --shots OUT and --net-shots OUT").into()),
        }
    }
    std::fs::create_dir_all(&sd)?;
    println!("SD card folder: {}", sd.display());
    if let Some(dir) = shots_dir {
        let card = std::env::temp_dir().join("kinda-sim-shots-sd");
        if card.exists() {
            std::fs::remove_dir_all(&card)?;
        }
        copy_card(&sd, &card)?;
        return shots(&dir, DirStorage::new(card));
    }

    if let Some(dir) = net_shots_dir {
        let card = std::env::temp_dir().join("kinda-sim-net-shots-sd");
        if card.exists() {
            std::fs::remove_dir_all(&card)?;
        }
        copy_card(&sd, &card)?;
        return net::shots(&dir, DirStorage::new(card));
    }

    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    // Smooth scaling, for screens where the window can't show one pixel per pixel.
    sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "linear");

    let mut window = video
        .window("Kinda", SCREEN_SIZE.width, SCREEN_SIZE.height)
        .allow_highdpi()
        .hidden()
        .build()?;
    let usable_height = video.display_usable_bounds(0)?.height();
    // The monitor's pixels per inch, if the system knows them. SDL answers
    // 96 when it doesn't (Wayland), so ask Hyprland for the physical size then.
    let sdl_ppi = video.display_dpi(0).ok().map(|(_, h, _)| h).filter(|&p| p > 40.0 && p != 96.0);
    let ppi = ppi_override.or(sdl_ppi).or_else(hyprland_ppi);
    match ppi {
        Some(p) => println!("monitor: {p:.0} ppi; window at the panel's real size (Z: pixel for pixel)"),
        None => println!("monitor DPI unknown; window pixel for pixel (pass --ppi N for real size)"),
    }
    let mut real_size = ppi.is_some();
    let mut scale = fit_window(&mut window, usable_height, real_size.then_some(ppi).flatten())?;
    window.show();

    let mut canvas = window.into_canvas().present_vsync().build()?;
    let texture_creator = canvas.texture_creator();
    let mut texture =
        texture_creator.create_texture_streaming(PixelFormatEnum::RGB24, SCREEN_SIZE.width, SCREEN_SIZE.height)?;
    let mut framebuffer = Framebuffer::new(SCREEN_SIZE);
    // The next page drawn ahead of its turn, as the firmware does (`Ui::prerender`).
    let mut ahead = Framebuffer::new(SCREEN_SIZE);
    let mut rgb = Vec::new();
    let mut events = sdl.event_pump()?;

    println!("{}", keymap::HELP);
    let started = Instant::now();
    let mut ui = Ui::new(DirStorage::new(sd.clone()));
    ui.set_version(env!("CARGO_PKG_VERSION"));
    net::introduce(&mut ui);
    let mut asleep = false;
    let mut rtc = Rtc::new(utc_offset_seconds());
    let mut gestures = Gestures::new();
    let mut inputs = Inputs::default();
    let mut panel = false;
    // What the device's panel would show, for each update's drive and time.
    let mut model = Panel::new();
    // Whether the modeled panel has shown the lock screen since sleep.
    let mut lock_shown = false;
    let mut upload = false;
    // A made-up battery: B steps it down, C plugs and unplugs USB.
    let mut battery = Battery { percent: 82, charging: false };
    ui.set_battery(Some(battery));
    loop {
        let now_ms = started.elapsed().as_millis() as u64;
        ui.tick(now_ms);
        // The host clock as the RTC: the status bar's minute turns on time.
        ui.set_time(rtc.now());
        gestures.set_holds(ui.hold_keys());
        gestures.set_updating(false);
        gestures.update(inputs, now_ms, |event| {
            println!("{event:?}");
            ui.set_time(rtc.now());
            ui.handle(event);
        });
        // The time the user set, before the next draw, as on the device.
        if let Some(at) = ui.take_clock_request() {
            let written = rtc.set(at);
            println!("clock set to {at:?}: {written}");
            ui.clock_written(written);
        }
        if let Some(job) = ui.take_net_job() {
            if let kinda_ui::net::Job::Serve { .. } = job {
                net::serve(&mut ui);
            } else if let kinda_ui::net::Job::Fonts { offer, missing, utc, .. } = &job {
                let done = net::fonts(&mut ui, *offer, missing, *utc);
                ui.net_done(done);
            } else {
                ui.net_done(net::run(&job, host_seconds().and_then(|s| u64::try_from(s + 946_684_800).ok())));
            }
        }
        if ui.net_stopping() {
            ui.net_done(kinda_ui::net::Done::Stopped);
        }
        // POWER, or the sleep time: the lock screen, then "off" until a key.
        if ui.wants_sleep() && !asleep {
            println!("sleep: lock screen");
            ui.lock();
            asleep = true;
        }
        // The USB drive: the U key plays the PC. The device restarts when
        // it's over, or once the error on screen is read.
        if ui.wants_drive() {
            ui.lend_card();
            println!("USB drive: the card is lent; U connects a PC, then ejects");
        }
        if ui.left_drive() && !asleep {
            println!("USB drive: over, restarting");
            ui = restarted(&sd, battery);
            model = Panel::new();
        }
        // Background work when due, drawn before the next input (as on the
        // device). A job waits until its popup was drawn, a lap later.
        let before = ui.seen();
        if ui.deadline().is_some_and(|d| d <= now_ms) {
            ui.work();
        }
        // The screen changed by itself: touches while it's drawn aim at what
        // was there before.
        let by_itself = !before.same_screen(&ui.seen());
        let refresh = if let Some(refresh) = ui.take_prerendered() {
            std::mem::swap(&mut framebuffer, &mut ahead);
            println!("drawn ahead");
            Some(refresh)
        } else {
            let Ok(refresh) = ui.render(&mut framebuffer);
            refresh
        };
        // Taps that queue up behind a held frame aim at what it shows, if
        // the user asked for it.
        let mut behind_update = None;
        if let Some(refresh) = refresh {
            let modeled = if asleep {
                // The device drives the lock screen once, then powers off:
                // later redraws (B, C) never reach its panel.
                (!lock_shown).then(|| {
                    lock_shown = true;
                    model.update_with(&framebuffer, &Update::lock_screen())
                })
            } else {
                model.update(&framebuffer, refresh, |since| ui.display().full_due(since))
            };
            println!("refresh: {refresh:?}{}", panel::suffix(modeled.as_ref()));
            if panel_time && let Some(m) = &modeled {
                std::thread::sleep(Duration::from_micros(m.min_us));
                behind_update = Some(if by_itself { before } else { ui.seen() });
                // A POWER press down since before the update is dropped.
                gestures.set_updating(true);
            }
            upload = true;
        }
        if upload {
            framebuffer.rgb(panel, &mut rgb);
            texture.update(None, &rgb, framebuffer.pitch())?;
            upload = false;
            ui.persist();
        }
        if !ui.wants_sleep() {
            let Ok(_) = ui.prerender(&mut ahead);
        }
        canvas.copy(&texture, None, None)?;
        canvas.present();

        // Sleep until something happens; while anything is held, wake every
        // POLL_MS so holds and long presses fire on time.
        let held = inputs != Inputs::default();
        // Wake for the UI's deadline too (a toast going).
        let until_deadline = ui.deadline().map(|d| d.saturating_sub(started.elapsed().as_millis() as u64).max(1) as u32);
        let wait = if held { Some(POLL_MS) } else { None };
        // Input that arrived while the frame was held: the device queues it
        // during the update and handles it after.
        let queued: Vec<SdlEvent> = if behind_update.is_some() { events.poll_iter().collect() } else { Vec::new() };
        let queued_len = queued.len();
        let first = match wait.into_iter().chain(until_deadline).min() {
            _ if queued_len > 0 => None,
            Some(ms) => events.wait_event_timeout(ms),
            None => Some(events.wait_event()),
        };
        for (i, event) in queued.into_iter().chain(first).chain(events.poll_iter()).enumerate() {
            let during_update = behind_update.filter(|_| i < queued_len);
            let before = inputs;
            #[expect(clippy::wildcard_enum_match_arm, reason = "SDL's event enum: every other event is ignored")]
            match event {
                SdlEvent::Quit { .. } | SdlEvent::KeyDown { keycode: Some(Keycode::ESCAPE), .. } => {
                    // Quitting the sim is the device going to sleep.
                    ui.set_time(rtc.now());
                    ui.sleep();
                    return Ok(());
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::Z), repeat: false, .. } if ppi.is_some() => {
                    real_size = !real_size;
                    scale = fit_window(canvas.window_mut(), usable_height, real_size.then_some(ppi).flatten())?;
                    println!("window: {}", if real_size { "real size" } else { "pixel for pixel" });
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::D), repeat: false, .. } => {
                    panel = !panel;
                    upload = true;
                    println!("panel preview: {}", if panel { "on" } else { "off" });
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::B), repeat: false, .. } => {
                    battery.percent = match battery.percent {
                        p if p > 20 => 20,
                        p if p > 5 => 5,
                        p if p > 2 => 2,
                        _ => 82,
                    };
                    println!("battery: {}%", battery.percent);
                    ui.tick(started.elapsed().as_millis() as u64);
                    ui.set_battery(Some(battery));
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::C), repeat: false, .. } => {
                    battery.charging = !battery.charging;
                    println!("USB {}", if battery.charging { "in" } else { "out" });
                    ui.tick(started.elapsed().as_millis() as u64);
                    ui.set_battery(Some(battery));
                }
                // Waking is a cold boot on the device: a new UI.
                SdlEvent::KeyDown { repeat: false, .. } if asleep => {
                    ui.sleep();
                    ui = restarted(&sd, battery);
                    model = Panel::new();
                    lock_shown = false;
                    asleep = false;
                    println!("woke: cold boot");
                    continue;
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::K), repeat: false, .. } if !matches!(ui.screen(), Screen::UsbDrive(_)) => {
                    let out = !ui.storage_mut().out;
                    println!("card {}", if out { "out" } else { "in" });
                    ui.tick(started.elapsed().as_millis() as u64);
                    if out {
                        ui.storage_mut().out = true;
                        ui.card_gone();
                    } else {
                        println!("card read: {}", ui.card_came(DirStorage::new(sd.clone()), Came::Same));
                    }
                }
                SdlEvent::KeyDown { keycode: Some(Keycode::U), repeat: false, .. } => match ui.screen() {
                    Screen::UsbDrive(Drive::Waiting) => ui.set_drive(Drive::Connected),
                    // The device shows this while it restarts; here the next U does that.
                    Screen::UsbDrive(Drive::Connected) => ui.set_drive(Drive::Ejected),
                    Screen::UsbDrive(Drive::Ejected) => {
                        ui = restarted(&sd, battery);
                        model = Panel::new();
                        println!("USB drive: over, restarted");
                    }
                    _ => println!("U: open the USB drive first"),
                },
                SdlEvent::KeyDown { keycode: Some(code), repeat: false, .. } => set_key(&mut inputs, code, true),
                SdlEvent::KeyUp { keycode: Some(code), .. } => set_key(&mut inputs, code, false),
                SdlEvent::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                    inputs.touch = Some(to_screen(x, y, scale));
                }
                SdlEvent::MouseMotion { mousestate, x, y, .. } if mousestate.left() => {
                    inputs.touch = Some(to_screen(x, y, scale));
                }
                SdlEvent::MouseButtonUp { mouse_btn: MouseButton::Left, .. } => inputs.touch = None,
                // Keys released while another window has focus never send KeyUp.
                SdlEvent::Window { win_event: WindowEvent::FocusLost, .. } => inputs = Inputs::default(),
                _ => {}
            }
            // Sample after every change, so a press and release that arrive
            // in one batch (a touchpad tap) still make a tap.
            if inputs != before {
                gestures.set_holds(ui.hold_keys());
                gestures.set_updating(during_update.is_some());
                gestures.update(inputs, started.elapsed().as_millis() as u64, |event| {
                    println!("{event:?}");
                    // As the firmware's UI loop: once the screen has changed,
                    // taps queued during the update would hit a screen never shown.
                    if let Some(why) = during_update.and_then(|shown| shown.drops(&ui.seen(), event)) {
                        println!("dropped {event:?}: {why}");
                        return;
                    }
                    // Stamp each event when it happens, not at the last render.
                    ui.set_time(rtc.now());
                    ui.handle(event);
                });
            }
        }
    }
}

/// The UI as the device starts it: everything read from the card again.
fn restarted(sd: &Path, battery: Battery) -> Ui<DirStorage> {
    let mut ui = Ui::new(DirStorage::new(sd.to_path_buf()));
    ui.set_version(env!("CARGO_PKG_VERSION"));
    net::introduce(&mut ui);
    ui.set_battery(Some(battery));
    ui
}

fn default_sd() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    home.join(".local/share/kinda-sim/sd")
}

/// Walks the screens without a window and writes each as a PGM image. The
/// reader steps open the most recent book, or the library's first.
/// Copies the card folder `from` to `to`, leaving out Kinda's saved state
/// (`.kinda/` except its fonts).
fn copy_card(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (name, path) = (entry.file_name(), entry.path());
        let target = to.join(&name);
        if name == ".kinda" {
            let fonts = path.join("fonts");
            if fonts.is_dir() {
                copy_card(&fonts, &target.join("fonts"))?;
            }
        } else if entry.file_type()?.is_dir() {
            copy_card(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// The middle of home's "Library" header on a card where no book has been
/// opened yet: under the strip (48 px) and the "Pick a book" area (560 px).
const HOME_LIBRARY_NO_BOOK_Y: i32 = 48 + 560 + 32;

/// The middle of row `row` on a Typography tab: under the strip, the header
/// and the 252 px the preview takes.
const fn panel_y(row: i32) -> i32 {
    2 + 48 + 96 + 252 + row * 96 + 48
}

/// A tap on a Typography tab's row `row`.
const fn panel(x: i32, row: i32) -> Event {
    Event::Tap(Point::new(x, panel_y(row)))
}

/// The - and the + of a chosen Typography row.
const MINUS_X: i32 = 422;
const PLUS_X: i32 = 630;

/// A tap on tab `i` of `count`, at the bottom of a settings screen.
const fn tab(i: i32, count: i32) -> Event {
    Event::Tap(Point::new(34 + (2 * i + 1) * 616 / (2 * count), 1166))
}

#[expect(clippy::too_many_lines, reason = "a flat script of screenshots, one after another")]
fn shots(dir: &Path, storage: DirStorage) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let steps = [
        ("home", None),
        ("files", Some(tap(640, 1165))),
        // The "<" where home's "..." was; the header's back works too.
        ("home-again", Some(tap(640, 1165))),
        ("settings", Some(tap(150, 1165))),
        ("about", Some(tap(300, 2 + 48 + 96 + 7 * 120 + 60))),
        ("settings-again", Some(tap(40, 90))),
        ("reader-defaults", Some(tap(300, 2 + 48 + 96 + 120 + 60))),
        ("statusbar", Some(tap(300, 2 + 48 + 96 + 96 + 48))),
        ("statusbar-2", Some(Event::Key(Key::Next))),
        ("home-from-statusbar", Some(Event::Key(Key::Home))),
        // Home's "Library" header. It sits here until a book has been opened;
        // after that Continue reading and the heatmap push it down to y 820.
        ("library-indexing", Some(tap(300, HOME_LIBRARY_NO_BOOK_Y))),
        ("library", None),
        ("library-next", Some(Event::Key(Key::Next))),
        ("library-back", Some(Event::Key(Key::Prev))),
        ("reader", Some(tap(300, 2 + 48 + 96 + 96 + 3 * 108 + 54))),
        ("reader-next", Some(Event::Key(Key::Next))),
        ("reader-next-2", Some(tap(600, 600))),
        ("reader-prev", Some(tap(60, 600))),
        ("home-after-reading", Some(Event::Key(Key::Home))),
        // The heatmap, which home shows once a book is current.
        ("stats", Some(tap(300, 600))),
        ("home-from-stats", Some(Event::Key(Key::Home))),
        ("library-again", Some(tap(300, 820))),
        ("reader-eighth-book", Some(tap(300, 2 + 48 + 96 + 96 + 7 * 108 + 54))),
        ("reader-eighth-next", Some(Event::Key(Key::Next))),
        ("home-for-epub", Some(Event::Key(Key::Home))),
        ("library-for-epub", Some(tap(300, 820))),
        ("epub-dune", Some(tap(300, 2 + 48 + 96 + 96 + 2 * 108 + 54))),
        ("epub-dune-2", Some(Event::Key(Key::Next))),
        ("epub-dune-3", Some(Event::Key(Key::Next))),
        ("epub-dune-4", Some(Event::Key(Key::Next))),
        ("epub-dune-5", Some(Event::Key(Key::Next))),
        ("epub-dune-6", Some(Event::Key(Key::Next))),
        ("menu", Some(tap(342, 600))),
        ("go-to", Some(tap(342, 1160))),
        ("go-to-plus-1", Some(tap(500, 760))),
        ("go-to-percent", Some(tap(530, 640))),
        ("go-to-cancel", Some(tap(200, 952))),
        ("menu-closed", Some(tap(342, 600))),
        ("menu-again", Some(tap(342, 600))),
        ("toc", Some(tap(70, 1160))),
        ("toc-entry", Some(tap(300, 2 + 48 + 96 + 5 * 96 + 48))),
        ("home-for-viet", Some(Event::Key(Key::Home))),
        ("library-for-viet", Some(tap(300, 820))),
        ("library-page-2", Some(Event::Key(Key::Next))),
        ("epub-tam-the", Some(tap(300, 2 + 48 + 96 + 96 + 54))),
        ("epub-tam-the-2", Some(Event::Key(Key::Next))),
        ("epub-tam-the-3", Some(Event::Key(Key::Next))),
        ("home-for-typography", Some(Event::Key(Key::Home))),
        ("settings-for-typography", Some(tap(150, 1165))),
        ("reader-defaults-2", Some(tap(300, 2 + 48 + 96 + 120 + 60))),
        ("typography", Some(tap(300, 2 + 48 + 96 + 48))),
        ("typography-2", Some(Event::Key(Key::Next))),
        ("typography-1", Some(tab(0, 3))),
        ("fonts", Some(panel(300, 0))),
        ("fonts-picked", Some(tap(300, 2 + 48 + 96 + 4 * 120 + 60))),
        ("size-plus", Some(panel(PLUS_X, 1))),
        // A finger held on +, then lifted.
        ("size-held", Some(Event::LongPress(Point::new(PLUS_X, panel_y(1))))),
        ("size-lifted", Some(Event::LongPressEnd)),
        ("size-minus", Some(panel(MINUS_X, 1))),
        ("line-spacing", Some(panel(200, 2))),
        ("line-spacing-plus", Some(panel(PLUS_X, 2))),
        ("darkness", Some(panel(200, 6))),
        ("darkness-plus", Some(panel(PLUS_X, 6))),
        ("anti-aliasing-off", Some(panel(200, 5))),
        ("anti-aliasing-on", Some(panel(200, 5))),
        ("typography-2-again", Some(tab(1, 3))),
        ("left-margin", Some(panel(200, 5))),
        ("left-margin-plus", Some(panel(PLUS_X, 5))),
        ("typography-3", Some(tab(2, 3))),
        ("hinting-light", Some(panel(466, 4))),
        ("hinting-full", Some(panel(600, 4))),
        ("home-after-typography", Some(Event::Key(Key::Home))),
        ("library-restyled", Some(tap(300, 820))),
        ("library-restyled-2", Some(Event::Key(Key::Next))),
        ("epub-tam-the-restyled", Some(tap(300, 2 + 48 + 96 + 96 + 54))),
        ("frontlight", Some(Event::PullDown)),
        ("frontlight-on", Some(tap(342, 64))),
        ("frontlight-warm", Some(Event::Key(Key::VolumeUp))),
        ("frontlight-closed", Some(tap(342, 900))),
    ];
    let mut ui = Ui::new(storage);
    ui.set_version(env!("CARGO_PKG_VERSION"));
    ui.set_battery(Some(Battery { percent: 82, charging: false }));
    // A fixed time, so the reader's status bar shows a clock and two runs
    // give the same shots: 2026-12-22 14:05:30.
    ui.set_time(Some(Timestamp(851_263_530)));
    let mut fb = Framebuffer::new(SCREEN_SIZE);
    let mut model = Panel::new();
    let steps_len = steps.len();
    // The clock for `tick`: the library indexes and makes covers between
    // inputs, as on the device.
    let mut ms = 0;
    for (i, (name, event)) in steps.into_iter().enumerate() {
        if let Some(event) = event {
            ui.handle(event);
        }
        let (refresh, modeled) = if name == "library-indexing" {
            // The first step only puts the popup up: shoot it, finish later.
            let Ok(refresh) = ui.render(&mut fb);
            let first = show(&mut model, &fb, &ui, refresh);
            ui.work();
            let Ok(refresh) = ui.render(&mut fb);
            (refresh, show(&mut model, &fb, &ui, refresh).or(first))
        } else {
            settle(&mut ui, &mut fb, &mut model, &mut ms)
        };
        ui.persist();
        let path = dir.join(format!("{i:02}-{name}.pgm"));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    // The battery states over the last screen: low, then charging.
    let n = steps_len;
    for (i, (name, battery)) in [("low-battery", (5, false)), ("battery-ok", (5, false)), ("charging", (6, true))].into_iter().enumerate() {
        match name {
            "battery-ok" => ui.handle(Event::Key(Key::Boot)),
            _ => ui.set_battery(Some(Battery { percent: battery.0, charging: battery.1 })),
        }
        let Ok(refresh) = ui.render(&mut fb);
        let modeled = show(&mut model, &fb, &ui, refresh);
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.overlay(), panel::suffix(modeled.as_ref()));
    }
    // Display settings, the refresh picker, the pull-down from Display (after
    // picking every 10 pages); Controls in both layouts, its tabs, two keys
    // and two pickers; power settings, then the lock screen for the book last read, then the
    // lock screen with the art (Power: Lock screen shows Art).
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let n = n + 3;
    // Controls, Touch: the diagram (12 + 300 + 12 px) sits above the rows.
    let controls_rows = 146 + 324;
    let key_row = |row: i32| tap(300, 146 + row * 120 + 60);
    let lock_steps: [(&str, &[Event]); 17] = [
        ("display", &[Event::Key(Key::Home), tap(150, 1165), tap(300, 146 + 60)]),
        ("refresh-every", &[tap(300, 146 + 48)]),
        ("display-pull-down", &[tap(300, 146 + 3 * 96 + 48), tap(300, 146 + 2 * 96 + 48)]),
        ("controls", &[Event::Key(Key::Home), tap(150, 1165), tap(300, 146 + 2 * 120 + 60)]),
        ("controls-layout", &[tap(300, controls_rows + 48)]),
        ("controls-two-areas", &[tap(300, 146 + 96 + 48)]),
        ("controls-keys", &[tab(1, 2)]),
        ("controls-next", &[key_row(1)]),
        ("controls-next-hold", &[tap(300, 146 + 96 + 48)]),
        ("controls-next-set", &[tap(300, 146 + 3 * 96 + 48)]),
        // Volume down: no press, and the reader menu as its hold.
        ("controls-keys-set", &[tap(40, 90), key_row(3), tap(300, 146 + 48), tap(300, 146 + 4 * 96 + 48), tap(300, 146 + 96 + 48), tap(300, 146 + 6 * 96 + 48), tap(40, 90)]),
        ("controls-home-key", &[key_row(5)]),
        ("controls-power-key", &[tap(40, 90), key_row(6)]),
        ("controls-power-press", &[tap(300, 146 + 48)]),
        ("power", &[Event::Key(Key::Home), tap(150, 1165), tap(300, 146 + 3 * 120 + 60)]),
        ("lock-book", &[]),
        ("lock-art", &[Event::Key(Key::Next), tap(600, 146 + 96 + 48)]),
    ];
    for (i, (name, events)) in lock_steps.into_iter().enumerate() {
        // The step's last update, if its final draw has none of its own.
        let mut step_update = None;
        for &event in events {
            ui.handle(event);
            step_update = settle(&mut ui, &mut fb, &mut model, &mut ms).1.or(step_update);
        }
        let lock = name.starts_with("lock");
        if lock {
            ui.lock();
        }
        let Ok(refresh) = ui.render(&mut fb);
        // The firmware shows the lock screen with a clear and the full GC16.
        let modeled = if lock { Some(model.update_with(&fb, &Update::lock_screen())) } else { show(&mut model, &fb, &ui, refresh).or(step_update) };
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    // The library (the walk indexed it earlier): the list, the grid, the sort picker, a book's details and the delete confirm.
    let n = n + 17;
    let filters_y = 2 + 48 + 96 + 48;
    let library_steps: [(&str, &[Event]); 6] = [
        ("library-list", &[Event::Key(Key::Home), Event::Key(Key::Home), tap(300, 820)]),
        ("library-grid", &[tap(640, 2 + 48 + 48)]),
        ("library-sort", &[tap(640, 2 + 48 + 48), tap(300, filters_y)]),
        ("library-folders", &[tap(600, 1100), tap(80, filters_y)]),
        ("book-details", &[tap(600, 1100), Event::LongPress(Point::new(300, filters_y + 48 + 54))]),
        ("book-delete", &[tap(342, 1150)]),
    ];
    for (i, (name, events)) in library_steps.into_iter().enumerate() {
        let (mut refresh, mut modeled) = (None, None);
        for &event in events {
            ui.handle(event);
            let (r, m) = settle(&mut ui, &mut fb, &mut model, &mut ms);
            (refresh, modeled) = (r.or(refresh), m.or(modeled));
        }
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    let n = typography_shots(dir, n + 6)?;
    let n = status_bar_shots(dir, n)?;
    let n = ruled_shots(dir, n)?;
    let n = stats_shots(dir, n)?;
    let n = clock_shots(dir, n)?;
    let n = usb_shots(dir, n)?;
    let n = card_shots(dir, n)?;
    let n = dictionary_shots(dir, n)?;
    let n = letter_spacing_shots(dir, n)?;
    loading_shots(dir, n)
}

/// The opening of Pride and Prejudice, and some Vietnamese.
const DICTIONARY_PAGE: &str = "It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife.

However little known the feelings or views of such a man may be on his first entering a neighbourhood, this truth is so well fixed in the minds of the surrounding families, that he is considered the rightful property of some one or other of their daughters.

“My dear Mr. Bennet,” said his lady to him one day, “have you heard that Netherfield Park is let at last?”

Mr. Bennet replied that he had not.

Tiếng Việt có dấu: ệ, ẫ, ở, ựa. Sáng hôm ấy trời se lạnh, sương còn đọng trên tán bàng trước hiên. Cô ngồi bên cửa sổ, mở cuốn sách cũ và đọc tiếp từ trang đã gấp mép, nghe tiếng rao quà sớm vọng lại từ đầu ngõ.

“But it is,” returned she; “for Mrs. Long has just been here, and she told me all about it.”

Mr. Bennet made no answer.
";

/// Writes a dictionary's files to `card`, each an extension and its data.
fn install(card: &Path, name: &str, stem: &str, files: &[(&str, &[u8])]) -> std::io::Result<()> {
    let folder = card.join("dictionaries").join(name);
    std::fs::create_dir_all(&folder)?;
    files.iter().try_for_each(|(ext, data)| std::fs::write(folder.join(format!("{stem}.{ext}")), data))
}

/// The dictionaries of the UI's tests.
fn install_test_dictionaries(card: &Path) -> std::io::Result<()> {
    install(card, "English", "english", &[
        ("ifo", include_bytes!("../../ui/src/dict/testdata/english/english.ifo")),
        ("idx", include_bytes!("../../ui/src/dict/testdata/english/english.idx")),
        ("syn", include_bytes!("../../ui/src/dict/testdata/english/english.syn")),
        ("dict.dz", include_bytes!("../../ui/src/dict/testdata/english/english.dict.dz")),
    ])?;
    install(card, "Tiếng Việt", "viet", &[
        ("ifo", include_bytes!("../../ui/src/dict/testdata/viet/viet.ifo")),
        ("idx", include_bytes!("../../ui/src/dict/testdata/viet/viet.idx")),
        ("dict", include_bytes!("../../ui/src/dict/testdata/viet/viet.dict")),
    ])
}

/// Every state of the dictionary, on a card of its own: words held on a page,
/// and the settings.
fn dictionary_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let card = std::env::temp_dir().join("kinda-sim-dictionary-sd");
    if card.exists() {
        std::fs::remove_dir_all(&card)?;
    }
    std::fs::create_dir_all(&card)?;
    std::fs::write(card.join("Pride and Prejudice.txt"), DICTIONARY_PAGE)?;
    let (mut fb, mut model, mut ms) = (Framebuffer::new(SCREEN_SIZE), Panel::new(), 0);
    let mut ui = restarted(&card, Battery { percent: 82, charging: false });
    settle(&mut ui, &mut fb, &mut model, &mut ms);
    let [library, book, ..] = OPEN_FIRST_BOOK;
    for event in [library, book] {
        ui.handle(event);
        settle(&mut ui, &mut fb, &mut model, &mut ms);
    }
    // Where a word is on the page.
    let find = |ui: &Ui<DirStorage>, word: &str| {
        let reader = ui.reader()?;
        let mut points = (0..152).flat_map(|y| (0..86).map(move |x| Point::new(x * 8, y * 8)));
        points.find_map(|p| reader.word_at(p).filter(|h| reader.text(&h.part) == word)).and_then(|h| Some(reader.marks(&h.part).boxes.first()?.center()))
    };
    let mut i = n;
    let mut shot = |ui: &Ui<DirStorage>, fb: &Framebuffer, name: &str, modeled: Option<&panel::Modeled>| -> Result<(), Box<dyn Error>> {
        let path = dir.join(format!("{i:02}-dictionary-{name}.pgm"));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?}{}", path.display(), ui.screen(), panel::suffix(modeled));
        i += 1;
        Ok(())
    };
    let steps: [(&str, Option<&str>); 9] = [
        ("none", Some("acknowledged")),
        ("building", Some("acknowledged")),
        ("found", Some("acknowledged")),
        ("middle", Some("other")),
        ("middle-2", None),
        ("not-found", Some("Bennet")),
        ("above", Some("replied")),
        ("vietnamese", Some("trời")),
        ("card-out", Some("truth")),
    ];
    for (name, word) in steps {
        match name {
            "building" => {
                // Big enough to be read in steps.
                let idx: Vec<u8> = (0..60_000).flat_map(|i| format!("a{i:06}\0--------").into_bytes()).collect();
                install(&card, "English", "big", &[("idx", &idx), ("dict", b"")])?;
            }
            "found" => {
                std::fs::remove_dir_all(card.join("dictionaries/English"))?;
                install_test_dictionaries(&card)?;
            }
            "card-out" => ui.storage_mut().out = true,
            _ => {}
        }
        if word.is_some() && let Some(rows) = ui.lookup().map(|l| l.rows.clone()) {
            // The panel may hide the word: its X first.
            ui.handle(Event::Tap(Point::new(640, rows.start + 50)));
            settle(&mut ui, &mut fb, &mut model, &mut ms);
        }
        match word {
            Some(word) => ui.handle(Event::LongPress(find(&ui, word).ok_or("the word isn't on the page")?)),
            None => ui.handle(Event::Key(Key::Next)),
        }
        if name == "building" {
            let Ok(refresh) = ui.render(&mut fb);
            let _ = show(&mut model, &fb, &ui, refresh);
            for _ in 0..8 {
                ms += 200;
                ui.tick(ms);
                ui.work();
            }
            let Ok(refresh) = ui.render(&mut fb);
            shot(&ui, &fb, name, show(&mut model, &fb, &ui, refresh).as_ref())?;
        }
        let (_, modeled) = settle(&mut ui, &mut fb, &mut model, &mut ms);
        if name != "building" {
            shot(&ui, &fb, name, modeled.as_ref())?;
        }
        if name == "vietnamese" {
            // Picked in the settings first.
            let home = Event::Key(Key::Home);
            let row = |y: i32| Event::Tap(Point::new(300, 2 + 48 + 96 + y));
            for event in [home, Event::Tap(Point::new(150, 1165)), row(120 + 60), row(2 * 96 + 48), row(120 + 60)] {
                ui.handle(event);
                settle(&mut ui, &mut fb, &mut model, &mut ms);
            }
            shot(&ui, &fb, "settings", None)?;
            // Home's cover of the book being read.
            for event in [home, Event::Tap(Point::new(140, 300))] {
                ui.handle(event);
                settle(&mut ui, &mut fb, &mut model, &mut ms);
            }
            ui.handle(Event::LongPress(find(&ui, "trời").ok_or("the word isn't on the page")?));
            settle(&mut ui, &mut fb, &mut model, &mut ms);
            shot(&ui, &fb, "vietnamese-found", None)?;
        }
    }
    Ok(i)
}

/// The card is taken out while a book is open, then Home without it, then
/// the card is back.
fn card_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let card = std::env::temp_dir().join("kinda-sim-card-sd");
    if card.exists() {
        std::fs::remove_dir_all(&card)?;
    }
    std::fs::create_dir_all(&card)?;
    std::fs::write(card.join("fonts.epub"), include_bytes!("../../ui/src/reader/testdata/fonts.epub"))?;
    let mut ui = restarted(&card, Battery { percent: 82, charging: false });
    let (mut fb, mut model, mut ms) = (Framebuffer::new(SCREEN_SIZE), Panel::new(), 0);
    for event in OPEN_FIRST_BOOK {
        settle(&mut ui, &mut fb, &mut model, &mut ms);
        ui.handle(event);
    }
    settle(&mut ui, &mut fb, &mut model, &mut ms);
    let names = ["card-out-reader", "card-out-home", "card-back-home"];
    for (i, name) in names.into_iter().enumerate() {
        match i {
            0 => {
                ui.storage_mut().out = true;
                ui.card_gone();
            }
            1 => ui.handle(Event::Key(Key::Home)),
            _ => assert!(ui.card_came(DirStorage::new(card.clone()), Came::Same), "the folder can be read"),
        }
        let (refresh, modeled) = settle(&mut ui, &mut fb, &mut model, &mut ms);
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    Ok(n + names.len())
}

/// Files, then every state of the USB drive. The states with the card lent
/// come after those without.
fn usb_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let card = std::env::temp_dir().join("kinda-sim-usb-sd");
    std::fs::create_dir_all(&card)?;
    let mut ui = restarted(&card, Battery { percent: 82, charging: false });
    let (mut fb, mut model, mut ms) = (Framebuffer::new(SCREEN_SIZE), Panel::new(), 0);
    let tap = |x, y| Event::Tap(Point::new(x, y));
    settle(&mut ui, &mut fb, &mut model, &mut ms);
    let steps = [
        ("usb-files", None),
        ("usb-no-card", Some(Drive::NoCard)),
        ("usb-waiting", Some(Drive::Waiting)),
        ("usb-connected", Some(Drive::Connected)),
        ("usb-ejected", Some(Drive::Ejected)),
        ("usb-closing", Some(Drive::Closing)),
        ("usb-failed", Some(Drive::Failed)),
    ];
    for (i, (name, drive)) in steps.into_iter().enumerate() {
        match drive {
            None => ui.handle(tap(640, 1165)),
            Some(drive) => {
                if ui.screen() == Screen::Files {
                    ui.handle(tap(300, 2 + 48 + 96 + 120 + 60));
                }
                ui.set_drive(drive);
            }
        }
        let (refresh, modeled) = settle(&mut ui, &mut fb, &mut model, &mut ms);
        if ui.wants_drive() {
            ui.lend_card();
        }
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}{}", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    Ok(n + steps.len())
}

/// Draws `ui`, and runs what's due between inputs on the device (jobs behind
/// the "Loading" popup, indexing, covers), drawing after each step, until
/// nothing is left. Returns the last update.
fn settle(ui: &mut Ui<DirStorage>, fb: &mut Framebuffer, model: &mut Panel, ms: &mut u64) -> (Option<Refresh>, Option<panel::Modeled>) {
    let (mut last, mut modeled) = (None, None);
    loop {
        let Ok(refresh) = ui.render(fb);
        last = refresh.or(last);
        modeled = show(model, fb, ui, refresh).or(modeled);
        if ui.deadline().is_none_or(|d| d > *ms) {
            return (last, modeled);
        }
        ui.tick(*ms);
        ui.work();
        *ms += 20;
    }
}

/// The "Loading" popup over each place it comes up, on a card of its own:
/// each step's last input asks for slow work, and the shot is taken before
/// that runs.
fn loading_shots(dir: &Path, n: usize) -> Result<(), Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let home = Event::Key(Key::Home);
    // The menu's Typography tool, then the font list (its first row).
    let fonts = [tap(342, 600), tap(206, 1160), panel(300, 0)];
    let steps: [(&str, &[Event]); 7] = [
        ("loading-library", &OPEN_FIRST_BOOK),
        // The first book is read by then; home's row holds the other.
        ("loading-home", &[home, tap(100, 960)]),
        ("loading-details", &[home, tap(300, 820), Event::LongPress(Point::new(300, 2 + 48 + 96 + 96 + 2 * 108 + 54))]),
        // The big book, second of the recent ones by then: from its short
        // first chapter into its big one.
        ("loading-reader", &[home, tap(300, 820), tap(300, 2 + 48 + 96 + 96 + 108 + 54), Event::Key(Key::Next)]),
        ("loading-font", &[fonts[0], fonts[1], fonts[2], tap(300, 2 + 48 + 96 + 120 + 60)]),
        ("loading-typography", &[tap(40, 90)]),
        ("loading-done", &[]),
    ];
    let card = std::env::temp_dir().join("kinda-sim-loading-sd");
    if card.exists() {
        std::fs::remove_dir_all(&card)?;
    }
    std::fs::create_dir_all(card.join(".kinda/fonts"))?;
    std::fs::write(card.join("big.epub"), include_bytes!("../../ui/src/reader/testdata/big.epub"))?;
    std::fs::write(card.join("cover.epub"), include_bytes!("../../ui/src/reader/testdata/cover2.epub"))?;
    std::fs::write(card.join("fonts.epub"), include_bytes!("../../ui/src/reader/testdata/fonts.epub"))?;
    std::fs::write(card.join(".kinda/fonts/Inter.ttf"), include_bytes!("../../ui/fonts/Inter-Regular.ttf"))?;
    let mut ui = Ui::new(DirStorage::new(card));
    ui.set_battery(Some(Battery { percent: 82, charging: false }));
    let (mut fb, mut model, mut ms) = (Framebuffer::new(SCREEN_SIZE), Panel::new(), 0);
    for (i, (name, events)) in steps.into_iter().enumerate() {
        for &event in events {
            settle(&mut ui, &mut fb, &mut model, &mut ms);
            ui.handle(event);
        }
        let (refresh, modeled) = if events.is_empty() {
            settle(&mut ui, &mut fb, &mut model, &mut ms)
        } else {
            let Ok(refresh) = ui.render(&mut fb);
            (refresh, show(&mut model, &fb, &ui, refresh))
        };
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {:?} {refresh:?}{}", path.display(), ui.screen(), ui.loading(), panel::suffix(modeled.as_ref()));
    }
    Ok(())
}

/// Book fonts and hyphenation on a card of its own holding only the test
/// book that embeds fonts (`ui/src/reader/testdata/fonts.py`): its first
/// page in the reader's font, the Features page, the same page in the
/// book's fonts, then its long words hyphenated and with Hyphenation off.
fn typography_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let features = [tap(342, 600), tap(206, 1160), tab(2, 3)];
    // Back from Typography goes straight to the page.
    let hyphens_off = [features.as_slice(), &[panel(300, 0), tap(40, 90)]].concat();
    book_shots(dir, n, "kinda-sim-fonts-sd", &[
        ("fonts-reader", &OPEN_FIRST_BOOK),
        ("fonts-features", &features),
        ("fonts-book-on", &[panel(300, 1)]),
        ("fonts-book", &[tap(40, 90)]),
        ("fonts-book-2", &[Event::Key(Key::Next)]),
        ("hyphens-on", &[Event::Key(Key::Next), Event::Key(Key::Next)]),
        ("hyphens-off", &hyphens_off),
    ])
}

/// A page in English and Vietnamese with its letters 0, 1, 2, 3 and 6 px
/// apart, a word held at 6, and the row that sets it.
fn letter_spacing_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let row = [tap(342, 600), tap(206, 1160), panel(200, 3)];
    // From the page, `by` more, and straight back to the page.
    let wider = |by: usize| [row.as_slice(), &vec![panel(PLUS_X, 3); by], &[tap(40, 90)]].concat();
    seeded_shots(dir, n, "kinda-sim-spacing-sd", &[("A page.txt", DICTIONARY_PAGE)], None, &[
        ("spacing-0", &OPEN_FIRST_BOOK),
        ("spacing-1", &wider(1)),
        ("spacing-2", &wider(1)),
        ("spacing-3", &wider(1)),
        ("spacing-6", &wider(3)),
        ("spacing-6-word", &[Event::LongPress(Point::new(300, 400))]),
        ("spacing-6-row", &[&[tap(640, 966)], row.as_slice()].concat()),
    ])
}

/// The status bar settings from the reader menu, on a card of their own so
/// the other walks keep the default bars: a slot gets a progress bar, which
/// is restyled and moved, then the reader page shows it all.
fn status_bar_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    // The bars these taps were written for, so the walk doesn't depend on the default.
    const BARS: &str = "top: left=book_title right=clock\nbottom: left=chapter_title center=page_in_chapter right=book_percent,battery\n";
    let tap = |x, y| Event::Tap(Point::new(x, y));
    // Rows under the preview box.
    let row = |row: i32| tap(300, 2 + 48 + 96 + 274 + row * 96 + 48);
    let bar_row = row;
    let pick = |row: i32| tap(300, 2 + 48 + 96 + row * 96 + 48);
    let back = tap(40, 90);
    seeded_shots(dir, n, "kinda-sim-statusbar-sd", &[(".kinda/statusbar.conf", BARS)], None, &[
        ("bars-reader", &OPEN_FIRST_BOOK),
        // The menu's Status tool is its last.
        ("bars-top", &[tap(342, 600), tap(614, 1160)]),
        // Clock, the date and the battery icon beside it, 3 items.
        ("bars-top-right", &[bar_row(5)]),
        ("bars-add", &[row(1)]),
        ("bars-top-right-3", &[pick(0), row(2), pick(1)]),
        ("bars-bottom-right", &[back, Event::Key(Key::Next), bar_row(5)]),
        // The progress bar is the last of the 12 items left, on page 2.
        ("bars-add-2", &[row(2), Event::Key(Key::Next)]),
        ("bars-progress", &[pick(1), row(2)]),
        ("bars-progress-thick", &[tap(600, 2 + 48 + 96 + 274 + 48), row(1)]),
        ("bars-progress-width", &[row(2)]),
        ("bars-progress-60", &[pick(1)]),
        ("bars-progress-first", &[row(3), row(3)]),
        ("bars-bottom-summary", &[back, back]),
        ("bars-bottom-large", &[tap(600, 2 + 48 + 96 + 274 + 96 + 48), bar_row(2)]),
        // A bar alone in its slot, where the max width shows: the chapter
        // title goes, the bar is the last of the 14 items offered.
        ("bars-left-alone", &[bar_row(3), row(0), row(0), row(0), Event::Key(Key::Next), pick(3), row(0)]),
        ("bars-left-60", &[row(2), pick(1)]),
        ("bars-top-hidden", &[back, back, Event::Key(Key::Prev), bar_row(0)]),
        ("bars-reader-changed", &[bar_row(0), back, tap(342, 600)]),
    ])
}

/// Ruled Lines from the reader menu, on a card of their own so the other
/// walks keep plain pages: each style and gray in the sample and on a page.
fn ruled_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let row = |x: i32, row: i32| tap(x, 2 + 48 + 96 + 274 + row * 96 + 48);
    // Back to the menu, then a tap on the page closes it; and back again.
    let page = [tap(40, 90), tap(342, 600)];
    // The menu's Lines tool is its fourth.
    let settings = [tap(342, 600), tap(478, 1160)];
    let with = |tap: Event| [settings.as_slice(), &[tap]].concat();
    book_shots(dir, n, "kinda-sim-ruled-sd", &[
        ("ruled-reader-off", &OPEN_FIRST_BOOK),
        ("ruled-settings-off", &settings),
        ("ruled-settings-on", &[row(100, 0)]),
        ("ruled-dashed", &page),
        ("ruled-menu", &[tap(342, 600)]),
        ("ruled-next", &[tap(342, 600), Event::Key(Key::Next)]),
        ("ruled-settings-dotted", &with(row(600, 1))),
        ("ruled-dotted", &page),
        ("ruled-settings-light", &[settings.as_slice(), &[row(310, 1), row(600, 2), row(600, 3)]].concat()),
        ("ruled-solid-light", &page),
        ("ruled-settings-dark", &with(row(466, 3))),
        ("ruled-solid-dark", &page),
    ])
}

/// Reading stats on a card with a made-up history: home's heatmap, the
/// summary, the goal, the books, then the same without a clock.
fn stats_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    // Tuesday 2026-12-22, 14:32.
    const TODAY: u64 = 9852;
    let now = Timestamp(TODAY * Timestamp::DAY + 14 * Timestamp::HOUR + 32 * Timestamp::MINUTE);
    // The last 6 days all have reading; before that, some do.
    let week = [24, 51, 20, 35, 18, 42, 0];
    let days: Vec<String> = (0..130u64)
        .rev()
        .map(|ago| {
            let minutes = usize::try_from(ago).ok().and_then(|i| week.get(i).copied()).unwrap_or(ago * 37 % 11 * 8);
            format!("[{},{minutes},{}]", TODAY - ago, minutes * 31 / 24)
        })
        .collect();
    let book = |path: &str, minutes: u32, sessions: u32, pages: u32, left: u32, finished: bool, last: u32| {
        format!(r#"{{"path":"{path}","minutes":{minutes},"sessions":{sessions},"pages":{pages},"timed_pages":{pages},"pages_left":{left},"finished":{finished},"last_session":{last}}}"#)
    };
    let books = [
        book("/Austen/Pride and Prejudice.epub", 340, 14, 351, 198, false, 45),
        book("/Truyện Kiều.txt", 245, 11, 196, 72, false, 44),
        book("/Moby-Dick.epub", 70, 3, 64, 495, false, 43),
        book("/Frankenstein.epub", 380, 17, 367, 0, true, 42),
        book("/A Very Long Title That Has to Be Cut Before the Edge of the Screen.epub", 3, 1, 4, 300, false, 41),
    ];
    let history = format!(r#"{{"last_session":45,"minutes":5790,"goal_min":30,"days":[{}],"books":[{}]}}"#, days.join(","), books.join(","));
    let files = [(".kinda/stats/history.json", history.as_str())];
    let home = [OPEN_FIRST_BOOK.as_slice(), &[Event::Key(Key::Home)]].concat();
    let n = seeded_shots(dir, n, "kinda-sim-stats-sd", &files, Some(now), &[
        ("stats-reader", &OPEN_FIRST_BOOK),
        ("stats-home", &[Event::Key(Key::Home)]),
        ("stats-summary", &[tap(300, 700)]),
        ("stats-goal", &[tap(300, 320)]),
        ("stats-goal-off", &[tap(300, 2 + 48 + 96 + 48)]),
        ("stats-books", &[Event::Key(Key::Next)]),
    ])?;
    let home_stats = [home.as_slice(), &[tap(300, 700)]].concat();
    let n = seeded_shots(dir, n, "kinda-sim-stats-sd", &files, None, &[("stats-no-clock", &home_stats)])?;
    seeded_shots(dir, n, "kinda-sim-stats-sd", &[], Some(now), &[("stats-empty", &home_stats)])
}

/// Date and time from a clock that was never set: the empty strip, the
/// start date, a few steps, then the time in the strip and in the reader.
fn clock_shots(dir: &Path, n: usize) -> Result<usize, Box<dyn Error>> {
    let tap = |x, y| Event::Tap(Point::new(x, y));
    // Under the strip, the header and the date: five rows, then Set.
    let row = |x: i32, row: i32| tap(x, 2 + 48 + 96 + 103 + row * 96 + 48);
    let set = tap(342, 2 + 48 + 96 + 103 + 5 * 96 + 32 + 48);
    book_shots(dir, n, "kinda-sim-clock-sd", &[
        ("clock-unset", &[tap(150, 1165), tap(300, 2 + 48 + 96 + 60)]),
        ("clock-start", &[tap(300, 2 + 48 + 96 + 3 * 96 + 48)]),
        ("clock-stepped", &[row(602, 2), row(310, 2), row(506, 3), row(506, 3), row(214, 4), row(310, 4)]),
        ("clock-set", &[set]),
        ("clock-reader", &[Event::Key(Key::Home), OPEN_FIRST_BOOK[0], OPEN_FIRST_BOOK[1]]),
    ])
}

/// From home on a fresh card, the library, then its first book.
const OPEN_FIRST_BOOK: [Event; 2] =
    [Event::Tap(Point::new(300, HOME_LIBRARY_NO_BOOK_Y)), Event::Tap(Point::new(300, 2 + 48 + 96 + 96 + 54))];

/// Runs `steps` on a fresh card `card_name` holding only the fonts test
/// book, and shoots the screen after each. Returns the next shot's number.
fn book_shots(dir: &Path, n: usize, card_name: &str, steps: &[(&str, &[Event])]) -> Result<usize, Box<dyn Error>> {
    seeded_shots(dir, n, card_name, &[], None, steps)
}

/// `book_shots` with more `files` on the card, and the clock at `now`.
fn seeded_shots(dir: &Path, n: usize, card_name: &str, files: &[(&str, &str)], now: Option<Timestamp>, steps: &[(&str, &[Event])]) -> Result<usize, Box<dyn Error>> {
    let card = std::env::temp_dir().join(card_name);
    if card.exists() {
        std::fs::remove_dir_all(&card)?;
    }
    std::fs::create_dir_all(&card)?;
    std::fs::write(card.join("fonts.epub"), include_bytes!("../../ui/src/reader/testdata/fonts.epub"))?;
    for (path, data) in files {
        let path = card.join(path);
        std::fs::create_dir_all(path.parent().ok_or("a file in a folder")?)?;
        std::fs::write(path, data)?;
    }
    let mut ui = Ui::new(DirStorage::new(card));
    ui.set_version(env!("CARGO_PKG_VERSION"));
    ui.set_battery(Some(Battery { percent: 82, charging: false }));
    ui.set_time(now);
    let mut fb = Framebuffer::new(SCREEN_SIZE);
    let mut model = Panel::new();
    let mut ms = 0;
    for (i, (name, events)) in steps.iter().enumerate() {
        // The step's last update, if its final draw has none of its own.
        let mut step_update = None;
        for &event in *events {
            ui.handle(event);
            // The RTC takes every time: the UI's own clock runs on from it.
            if ui.take_clock_request().is_some() {
                ui.clock_written(true);
            }
            step_update = settle(&mut ui, &mut fb, &mut model, &mut ms).1.or(step_update);
        }
        let Ok(refresh) = ui.render(&mut fb);
        let modeled = show(&mut model, &fb, &ui, refresh).or(step_update);
        ui.persist();
        let path = dir.join(format!("{:02}-{name}.pgm", n + i));
        std::fs::write(&path, fb.pgm())?;
        let fonts = ui.reader().map_or(0, kinda_ui::reader::Reader::font_bytes);
        println!("{}: {:?} {refresh:?}{}, book fonts {fonts} bytes", path.display(), ui.screen(), panel::suffix(modeled.as_ref()));
    }
    Ok(n + steps.len())
}

/// Shows `fb` on the modeled panel, if the UI drew something.
fn show(model: &mut Panel, fb: &Framebuffer, ui: &Ui<DirStorage>, refresh: Option<Refresh>) -> Option<panel::Modeled> {
    model.update(fb, refresh?, |since| ui.display().full_due(since))
}

/// Sizes the window: at the panel's real size on a monitor of `ppi` pixels
/// per inch, or else one screen pixel per monitor pixel; smaller when that
/// doesn't fit. Returns the window's points per screen pixel.
fn fit_window(window: &mut Window, usable_height: u32, ppi: Option<f32>) -> Result<f32, Box<dyn Error>> {
    // On a Retina display one point is two pixels.
    let pixels_per_point = window.drawable_size().1 as f32 / window.size().1 as f32;
    let wanted = match ppi {
        // Monitor pixels per screen pixel for the real width.
        Some(ppi) => real_size_pixels(ppi) / pixels_per_point,
        None => 1.0 / pixels_per_point,
    };
    let fits = usable_height as f32 * MAX_HEIGHT_SHARE / SCREEN_SIZE.height as f32;
    let scale = wanted.min(fits);

    let width = (SCREEN_SIZE.width as f32 * scale).round() as u32;
    let height = (SCREEN_SIZE.height as f32 * scale).round() as u32;
    window.set_size(width, height)?;
    window.set_position(WindowPos::Centered, WindowPos::Centered);
    Ok(scale)
}

/// The first monitor's pixels per inch from `hyprctl monitors -j`, under
/// Hyprland.
fn hyprland_ppi() -> Option<f32> {
    let out = std::process::Command::new("hyprctl").args(["monitors", "-j"]).output().ok()?;
    let monitors: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let m = monitors.as_array()?.first()?;
    // Device pixels; `fit_window` turns them into points for a scaled output.
    let (px, mm) = (m["width"].as_f64()?, m["physicalWidth"].as_f64()?);
    (mm > 0.0).then(|| (px / (mm / 25.4)) as f32)
}

/// The host's offset from UTC in seconds, from `date +%z` ("+0700").
fn utc_offset_seconds() -> i64 {
    let out = std::process::Command::new("date").arg("+%z").output().ok();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    parse_utc_offset(&text).unwrap_or(0)
}

fn parse_utc_offset(s: &str) -> Option<i64> {
    let (sign, digits) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    let (h, m) = (digits.get(..2)?.parse::<i64>().ok()?, digits.get(2..4)?.parse::<i64>().ok()?);
    Some(sign * (h * 3600 + m * 60))
}

/// The device's RTC, played by the host clock and a shift of the sim's own.
struct Rtc {
    /// The host's offset from UTC in seconds, plus what "Set" added.
    offset_s: i64,
}

impl Rtc {
    const fn new(utc_offset_s: i64) -> Self {
        Self { offset_s: utc_offset_s }
    }

    /// Local seconds since 2000-01-01.
    fn now(&self) -> Option<Timestamp> {
        self.at(host_seconds()?)
    }

    /// The time when the host's clock says `host_s` seconds since 2000, UTC.
    fn at(&self, host_s: i64) -> Option<Timestamp> {
        u64::try_from(host_s.checked_add(self.offset_s)?).ok().map(Timestamp)
    }

    /// Makes it `at` now, by moving the shift: the host's clock stays.
    /// Returns whether that worked.
    fn set(&mut self, at: Timestamp) -> bool {
        host_seconds().is_some_and(|host_s| self.set_at(at, host_s))
    }

    fn set_at(&mut self, at: Timestamp, host_s: i64) -> bool {
        let shift = i64::try_from(at.0).ok().and_then(|at| at.checked_sub(host_s));
        if let Some(offset_s) = shift {
            self.offset_s = offset_s;
        }
        shift.is_some()
    }
}

/// The host clock: seconds since 2000-01-01, UTC.
fn host_seconds() -> Option<i64> {
    const UNIX_2000: i64 = 946_684_800;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(unix).ok()?.checked_sub(UNIX_2000)
}

/// Monitor pixels per screen pixel that show the panel at its real size.
fn real_size_pixels(ppi: f32) -> f32 {
    ppi / 25.4 * PANEL_WIDTH_MM / SCREEN_SIZE.width as f32
}

/// A window position in points to a screen pixel.
fn to_screen(x: i32, y: i32, scale: f32) -> Point {
    Point::new((x as f32 / scale) as i32, (y as f32 / scale) as i32)
}

fn set_key(inputs: &mut Inputs, keycode: Keycode, pressed: bool) {
    if let Some(key) = keymap::key_for(keycode) {
        inputs.set_pressed(key, pressed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Ui` on a card of its own holding only the fonts test book, never
    /// opened: home has no current book.
    fn ui_on_a_fresh_card(name: &str) -> Ui<DirStorage> {
        let card = std::env::temp_dir().join(format!("kinda-sim-test-{name}-{}", std::process::id()));
        if card.exists() {
            std::fs::remove_dir_all(&card).unwrap();
        }
        std::fs::create_dir_all(&card).unwrap();
        std::fs::write(card.join("fonts.epub"), include_bytes!("../../ui/src/reader/testdata/fonts.epub")).unwrap();
        Ui::new(DirStorage::new(card))
    }

    #[test]
    fn the_walk_finds_the_library_on_a_home_without_a_current_book() {
        let mut ui = ui_on_a_fresh_card("library");
        assert_eq!(ui.screen(), Screen::Home);
        ui.handle(Event::Tap(Point::new(300, HOME_LIBRARY_NO_BOOK_Y)));
        assert_eq!(ui.screen(), Screen::Library { page: 0 });
        // Where the header sits once a book is current is the library row
        // here: a tap there opens no library.
        let mut ui = ui_on_a_fresh_card("row");
        ui.handle(Event::Tap(Point::new(300, 820)));
        assert_ne!(ui.screen(), Screen::Library { page: 0 });
    }

    #[test]
    fn half_scale_window_maps_to_full_screen_pixels() {
        assert_eq!(to_screen(342, 608, 0.5), Point::new(684, 1216));
        assert_eq!(to_screen(0, 0, 0.5), Point::zero());
    }

    #[test]
    fn setting_the_time_moves_only_the_sims_clock() {
        // The host at 1000 s, in UTC+7.
        let mut rtc = Rtc::new(7 * 3600);
        assert_eq!(rtc.at(1000), Some(Timestamp(26_200)));
        assert!(rtc.set_at(Timestamp(500), 1000));
        assert_eq!((rtc.at(1000), rtc.at(1060)), (Some(Timestamp(500)), Some(Timestamp(560))));
        assert!(!rtc.set_at(Timestamp(u64::MAX), 1000));
        assert_eq!(rtc.at(1000), Some(Timestamp(500)), "a time that doesn't fit changes nothing");
        assert_eq!(rtc.at(0), None, "before 2000");
    }

    #[test]
    fn utc_offsets_parse() {
        assert_eq!(parse_utc_offset("+0700"), Some(7 * 3600));
        assert_eq!(parse_utc_offset("-0130"), Some(-5400));
        assert_eq!(parse_utc_offset("UTC"), None);
    }

    #[test]
    fn real_size_matches_the_panel() {
        // The panel itself is about 297 ppi: one pixel per pixel.
        assert!((real_size_pixels(297.0) - 1.0).abs() < 0.01);
        // A 110 ppi monitor shows it at about 0.37.
        let s = real_size_pixels(110.0);
        assert!((SCREEN_SIZE.width as f32 * s / 110.0 * 25.4 - PANEL_WIDTH_MM).abs() < 0.1, "{s}");
    }

    #[test]
    fn set_key_ignores_unmapped_keys() {
        let mut inputs = Inputs::default();
        set_key(&mut inputs, Keycode::A, true);
        assert_eq!(inputs, Inputs::default());
        set_key(&mut inputs, Keycode::H, true);
        assert!(inputs.is_pressed(Key::Home));
    }
}
