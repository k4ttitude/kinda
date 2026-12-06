//! Kinda's desktop emulator: the reader's UI in an SDL2 window, with the
//! keyboard for the keys and the mouse for touch. It shows the final image; it
//! does not imitate e-paper refresh or ghosting. Press D to see the image as
//! the black-and-white panel shows it today (grays dithered).
//!
//! `kinda-sim --shots DIR` runs without a window and writes a PGM image of
//! each M1 screen to DIR, for checking layouts.

mod framebuffer;
mod keymap;

use std::{error::Error, path::Path, time::Instant};

use embedded_graphics::prelude::Point;
use kinda_ui::{Event, Gestures, Inputs, Key, SCREEN_SIZE, Ui};
use sdl2::{
    event::{Event as SdlEvent, WindowEvent},
    keyboard::Keycode,
    mouse::MouseButton,
    pixels::PixelFormatEnum,
    video::{Window, WindowPos},
};

use framebuffer::Framebuffer;

/// Share of the usable screen height the window may take.
const MAX_HEIGHT_SHARE: f32 = 0.9;
/// How often to sample inputs while a key or the mouse is down, as the
/// firmware polls its hardware.
const POLL_MS: u32 = 20;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, dir] = args.as_slice()
        && flag == "--shots"
    {
        return shots(Path::new(dir));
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
    let scale = fit_window(&mut window, usable_height)?;
    window.show();

    let mut canvas = window.into_canvas().present_vsync().build()?;
    let texture_creator = canvas.texture_creator();
    let mut texture =
        texture_creator.create_texture_streaming(PixelFormatEnum::RGB24, SCREEN_SIZE.width, SCREEN_SIZE.height)?;
    let mut framebuffer = Framebuffer::new(SCREEN_SIZE);
    let mut rgb = Vec::new();
    let mut events = sdl.event_pump()?;

    println!("{}", keymap::HELP);
    let started = Instant::now();
    let mut ui = Ui::new();
    let mut gestures = Gestures::new();
    let mut inputs = Inputs::default();
    let mut panel = false;
    let mut upload = false;
    loop {
        let now_ms = started.elapsed().as_millis() as u64;
        gestures.update(inputs, now_ms, |event| {
            println!("{event:?}");
            ui.handle(event);
        });
        let Ok(refresh) = ui.render(&mut framebuffer);
        if let Some(refresh) = refresh {
            println!("refresh: {refresh:?}");
            upload = true;
        }
        if upload {
            framebuffer.rgb(panel, &mut rgb);
            texture.update(None, &rgb, framebuffer.pitch())?;
            upload = false;
        }
        canvas.copy(&texture, None, None)?;
        canvas.present();

        // Sleep until something happens; while anything is held, wake every
        // POLL_MS so holds and long presses fire on time.
        let held = inputs != Inputs::default();
        let first = if held { events.wait_event_timeout(POLL_MS) } else { Some(events.wait_event()) };
        for event in first.into_iter().chain(events.poll_iter()) {
            let before = inputs;
            match event {
                SdlEvent::Quit { .. } | SdlEvent::KeyDown { keycode: Some(Keycode::ESCAPE), .. } => return Ok(()),
                SdlEvent::KeyDown { keycode: Some(Keycode::D), repeat: false, .. } => {
                    panel = !panel;
                    upload = true;
                    println!("panel preview: {}", if panel { "on" } else { "off" });
                }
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
                gestures.update(inputs, started.elapsed().as_millis() as u64, |event| {
                    println!("{event:?}");
                    ui.handle(event);
                });
            }
        }
    }
}

/// Walks the M1 screens without a window and writes each as a PGM image.
fn shots(dir: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    let tap = |x, y| Event::Tap(Point::new(x, y));
    let steps = [
        ("home", None),
        ("home-more", Some(Event::Key(Key::Next))),
        ("home-again", Some(Event::Key(Key::Prev))),
        ("settings", Some(tap(150, 1165))),
        ("reader-defaults", Some(tap(300, 2 + 48 + 96 + 120 + 60))),
        ("statusbar", Some(tap(300, 2 + 48 + 96 + 96 + 48))),
        ("statusbar-2", Some(Event::Key(Key::Next))),
        ("stub-option", Some(tap(300, 2 + 48 + 96 + 274 + 48))),
        ("home-from-stub", Some(Event::Key(Key::Home))),
        ("stub-stats", Some(tap(300, 600))),
    ];
    let mut ui = Ui::new();
    let mut fb = Framebuffer::new(SCREEN_SIZE);
    for (i, (name, event)) in steps.into_iter().enumerate() {
        if let Some(event) = event {
            ui.handle(event);
        }
        let Ok(refresh) = ui.render(&mut fb);
        let path = dir.join(format!("{i:02}-{name}.pgm"));
        std::fs::write(&path, fb.pgm())?;
        println!("{}: {:?} {refresh:?}", path.display(), ui.screen());
    }
    Ok(())
}

/// Sizes the window to show one screen pixel per display pixel when it fits,
/// and smaller when it doesn't. Returns the window's points per screen pixel.
fn fit_window(window: &mut Window, usable_height: u32) -> Result<f32, Box<dyn Error>> {
    // On a Retina display one point is two pixels.
    let pixels_per_point = window.drawable_size().1 as f32 / window.size().1 as f32;
    let one_to_one = 1.0 / pixels_per_point;
    let fits = usable_height as f32 * MAX_HEIGHT_SHARE / SCREEN_SIZE.height as f32;
    let scale = one_to_one.min(fits);

    let width = (SCREEN_SIZE.width as f32 * scale).round() as u32;
    let height = (SCREEN_SIZE.height as f32 * scale).round() as u32;
    window.set_size(width, height)?;
    window.set_position(WindowPos::Centered, WindowPos::Centered);
    Ok(scale)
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

    #[test]
    fn half_scale_window_maps_to_full_screen_pixels() {
        assert_eq!(to_screen(342, 608, 0.5), Point::new(684, 1216));
        assert_eq!(to_screen(0, 0, 0.5), Point::zero());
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
