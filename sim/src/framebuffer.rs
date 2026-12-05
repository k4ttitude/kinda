//! The emulated screen: RGB24 bytes, ready to upload into an SDL texture.

use core::convert::Infallible;

use embedded_graphics::{pixelcolor::BinaryColor, prelude::*};

const BYTES_PER_PIXEL: usize = 3;
const PAPER: u8 = 0xFF;
const INK: u8 = 0x00;

pub struct Framebuffer {
    size: Size,
    rgb: Vec<u8>,
}

impl Framebuffer {
    /// A white screen of `size`.
    pub fn new(size: Size) -> Self {
        let pixels = size.width as usize * size.height as usize;
        Self { size, rgb: vec![PAPER; pixels * BYTES_PER_PIXEL] }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.rgb
    }

    /// Bytes per row, as SDL's texture upload wants it.
    pub fn pitch(&self) -> usize {
        self.size.width as usize * BYTES_PER_PIXEL
    }
}

impl OriginDimensions for Framebuffer {
    fn size(&self) -> Size {
        self.size
    }
}

impl DrawTarget for Framebuffer {
    type Color = BinaryColor;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        let width = self.size.width as usize;
        for Pixel(point, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(point.x), usize::try_from(point.y)) else { continue };
            if x >= width || y >= self.size.height as usize {
                continue;
            }
            let value = if color.is_on() { INK } else { PAPER };
            let start = (y * width + x) * BYTES_PER_PIXEL;
            self.rgb[start..start + BYTES_PER_PIXEL].fill(value);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_black_on_white_and_ignores_pixels_off_screen() {
        let mut fb = Framebuffer::new(Size::new(2, 2));
        let Ok(()) = fb.draw_iter([
            Pixel(Point::new(1, 0), BinaryColor::On),
            Pixel(Point::new(5, 5), BinaryColor::On),
            Pixel(Point::new(-1, 0), BinaryColor::On),
        ]);
        assert_eq!(fb.bytes(), [PAPER, PAPER, PAPER, INK, INK, INK, PAPER, PAPER, PAPER, PAPER, PAPER, PAPER]);
        assert_eq!(fb.pitch(), 6);
    }
}
