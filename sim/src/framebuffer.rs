//! The emulated screen: one gray level per pixel, shown as RGB24 for SDL or
//! written as a PGM image.

use core::convert::Infallible;

use embedded_graphics::{
    pixelcolor::{Gray4, GrayColor},
    prelude::*,
    primitives::Rectangle,
};
use kinda_panel::image::Gray;
use kinda_ui::gfx::dither_ink;

const BYTES_PER_PIXEL: usize = 3;

pub struct Framebuffer {
    size: Size,
    /// Luma 0 (black) to 15 (white), row by row.
    gray: Vec<u8>,
}

impl Framebuffer {
    /// A white screen of `size`.
    pub fn new(size: Size) -> Self {
        Self { size, gray: vec![15; size.width as usize * size.height as usize] }
    }

    /// The screen as RGB24 bytes. `panel`: dither grays to black and white,
    /// the look of a black-and-white-only drive. The device shows grays
    /// since M3's waveforms, so this now only checks screens meant for
    /// black-and-white updates.
    pub fn rgb(&self, panel: bool, out: &mut Vec<u8>) {
        out.clear();
        let width = self.size.width as usize;
        out.extend(self.gray.iter().enumerate().flat_map(|(i, &luma)| {
            let shown = if panel {
                if dither_ink(Gray4::new(luma), (i % width) as i32, (i / width) as i32) { 0 } else { 255 }
            } else {
                luma * 17
            };
            [shown; BYTES_PER_PIXEL]
        }));
    }

    /// Bytes per RGB row, as SDL's texture upload wants it.
    pub fn pitch(&self) -> usize {
        self.size.width as usize * BYTES_PER_PIXEL
    }

    /// Draws the screen into `panel` through its own `DrawTarget`, as the
    /// firmware's UI draws: the same gray levels (`image::LEVEL`) and the
    /// same rotation into gate rows.
    pub fn draw_panel(&self, panel: &mut Gray) {
        let width = self.size.width as usize;
        let Ok(()) = panel.draw_iter(self.gray.chunks_exact(width).zip(0..).flat_map(|(row, y)| {
            row.iter().zip(0..).map(move |(&luma, x)| Pixel(Point::new(x, y), Gray4::new(luma)))
        }));
    }

    /// The screen as a binary PGM image (8-bit gray).
    pub fn pgm(&self) -> Vec<u8> {
        let mut out = format!("P5\n{} {}\n255\n", self.size.width, self.size.height).into_bytes();
        out.extend(self.gray.iter().map(|&l| l * 17));
        out
    }
}

impl OriginDimensions for Framebuffer {
    fn size(&self) -> Size {
        self.size
    }
}

impl DrawTarget for Framebuffer {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        let (width, height) = (self.size.width as usize, self.size.height as usize);
        for Pixel(point, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(point.x), usize::try_from(point.y)) else { continue };
            if x < width && y < height {
                self.gray[y * width + x] = color.luma();
            }
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Infallible> {
        let area = area.intersection(&self.bounding_box());
        let Some(bottom_right) = area.bottom_right() else { return Ok(()) };
        let width = self.size.width as usize;
        for y in area.top_left.y as usize..=bottom_right.y as usize {
            self.gray[y * width + area.top_left.x as usize..=y * width + bottom_right.x as usize].fill(color.luma());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_grays_and_ignores_pixels_off_screen() {
        let mut fb = Framebuffer::new(Size::new(2, 2));
        let Ok(()) = fb.draw_iter([
            Pixel(Point::new(1, 0), Gray4::BLACK),
            Pixel(Point::new(0, 1), Gray4::new(11)),
            Pixel(Point::new(5, 5), Gray4::BLACK),
            Pixel(Point::new(-1, 0), Gray4::BLACK),
        ]);
        let mut rgb = Vec::new();
        fb.rgb(false, &mut rgb);
        assert_eq!(rgb, [255, 255, 255, 0, 0, 0, 187, 187, 187, 255, 255, 255]);
        assert_eq!(fb.pitch(), 6);
    }

    /// The panel image built from the screen is the one the firmware's UI
    /// would draw straight into it.
    #[test]
    fn the_panel_image_matches_drawing_on_the_panel() {
        let size = Size::new(kinda_panel::image::WIDTH, kinda_panel::image::HEIGHT);
        let (mut fb, mut direct, mut built) = (Framebuffer::new(size), Gray::new(), Gray::new());
        for (i, luma) in (0..16u8).enumerate() {
            let area = Rectangle::new(Point::new(3 * i as i32, 7 + 5 * i as i32), Size::new(3, 40));
            let Ok(()) = fb.fill_solid(&area, Gray4::new(luma));
            let Ok(()) = direct.fill_solid(&area, Gray4::new(luma));
        }
        fb.draw_panel(&mut built);
        assert_eq!(built.as_bytes(), direct.as_bytes());
    }

    #[test]
    fn fill_solid_clips_to_the_screen() {
        let mut fb = Framebuffer::new(Size::new(3, 2));
        let Ok(()) = fb.fill_solid(&Rectangle::new(Point::new(1, -1), Size::new(5, 2)), Gray4::BLACK);
        assert_eq!(fb.gray, [15, 0, 0, 15, 15, 15]);
    }
}
