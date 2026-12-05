//! Kinda's desktop emulator: the reader's UI in an SDL2 window, with the
//! keyboard for the keys and the mouse for touch. It shows the final image; it
//! does not imitate e-paper refresh or ghosting.

mod framebuffer;
mod keymap;

use std::error::Error;

use embedded_graphics::prelude::Point;
use kinda_ui::{Inputs, SCREEN_SIZE, test_screen};
use sdl2::{
    event::{Event, WindowEvent},
    keyboard::Keycode,
    mouse::MouseButton,
    pixels::PixelFormatEnum,
    video::{Window, WindowPos},
};

use framebuffer::Framebuffer;

/// Share of the usable screen height the window may take.
const MAX_HEIGHT_SHARE: f32 = 0.9;

fn main() -> Result<(), Box<dyn Error>> {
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
    let mut events = sdl.event_pump()?;

    println!("{}", keymap::HELP);
    let mut inputs = Inputs::default();
    let mut redraw = true;
    loop {
        if redraw {
            let Ok(()) = test_screen::draw(&mut framebuffer, &inputs);
            texture.update(None, framebuffer.bytes(), framebuffer.pitch())?;
            redraw = false;
        }
        canvas.copy(&texture, None, None)?;
        canvas.present();

        // Sleep until something happens, then take everything that is queued.
        let first = events.wait_event();
        for event in std::iter::once(first).chain(events.poll_iter()) {
            let before = inputs;
            match event {
                Event::Quit { .. } | Event::KeyDown { keycode: Some(Keycode::ESCAPE), .. } => return Ok(()),
                Event::KeyDown { keycode: Some(code), repeat: false, .. } => set_key(&mut inputs, code, true),
                Event::KeyUp { keycode: Some(code), .. } => set_key(&mut inputs, code, false),
                Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                    inputs.touch = Some(to_screen(x, y, scale));
                }
                Event::MouseMotion { mousestate, x, y, .. } if mousestate.left() => {
                    inputs.touch = Some(to_screen(x, y, scale));
                }
                Event::MouseButtonUp { mouse_btn: MouseButton::Left, .. } => inputs.touch = None,
                // Keys released while another window has focus never send KeyUp.
                Event::Window { win_event: WindowEvent::FocusLost, .. } => inputs = Inputs::default(),
                _ => {}
            }
            if inputs != before {
                println!("{inputs:?}");
                redraw = true;
            }
        }
    }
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
    use kinda_ui::Key;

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
