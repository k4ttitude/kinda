//! The step-1 test screen: a box per key that turns black while the key is
//! down, and a dot where the screen is touched.

use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Circle, PrimitiveStyle, Rectangle},
    text::{Alignment, Baseline, Text, TextStyleBuilder},
};

use crate::{Inputs, Key, SCREEN_SIZE};

const MARGIN: i32 = 24;
const BOX_SIZE: Size = Size::new(150, 90);
const BOX_GAP: i32 = 12;
const BOXES_PER_ROW: usize = 4;
const BOXES_TOP: i32 = 100;
const DOT_DIAMETER: u32 = 30;

/// Draws the whole screen for `inputs`. `BinaryColor::On` is black.
pub fn draw<D>(target: &mut D, inputs: &Inputs) -> Result<(), D::Error>
where
    D: DrawTarget<Color = BinaryColor>,
{
    target.clear(BinaryColor::Off)?;
    let text = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);

    Rectangle::new(Point::new(8, 8), SCREEN_SIZE - Size::new(16, 16))
        .into_styled(PrimitiveStyle::with_stroke(BinaryColor::On, 4))
        .draw(target)?;
    Text::new("Kinda input test", Point::new(MARGIN, 60), text).draw(target)?;

    for (i, key) in Key::ALL.into_iter().enumerate() {
        draw_key(target, key.label(), key_area(i), inputs.is_pressed(key))?;
    }

    Text::new("Touch anywhere below", Point::new(MARGIN, 340), text).draw(target)?;
    if let Some(point) = inputs.touch {
        Circle::with_center(point, DOT_DIAMETER)
            .into_styled(PrimitiveStyle::with_fill(BinaryColor::On))
            .draw(target)?;
    }
    Ok(())
}

/// The box of the `index`-th key: rows of `BOXES_PER_ROW`, left to right.
fn key_area(index: usize) -> Rectangle {
    let (col, row) = ((index % BOXES_PER_ROW) as i32, (index / BOXES_PER_ROW) as i32);
    let step = Size::new(BOX_SIZE.width + BOX_GAP as u32, BOX_SIZE.height + BOX_GAP as u32);
    let top_left = Point::new(MARGIN + col * step.width as i32, BOXES_TOP + row * step.height as i32);
    Rectangle::new(top_left, BOX_SIZE)
}

/// A key box: black with white text while pressed, outlined otherwise.
fn draw_key<D>(target: &mut D, label: &str, area: Rectangle, pressed: bool) -> Result<(), D::Error>
where
    D: DrawTarget<Color = BinaryColor>,
{
    let (style, ink) = if pressed {
        (PrimitiveStyle::with_fill(BinaryColor::On), BinaryColor::Off)
    } else {
        (PrimitiveStyle::with_stroke(BinaryColor::On, 3), BinaryColor::On)
    };
    area.into_styled(style).draw(target)?;
    let centered = TextStyleBuilder::new().alignment(Alignment::Center).baseline(Baseline::Middle).build();
    Text::with_text_style(label, area.center(), MonoTextStyle::new(&FONT_10X20, ink), centered).draw(target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_boxes_fit_on_screen_and_do_not_overlap() {
        let screen = Rectangle::new(Point::zero(), SCREEN_SIZE);
        let areas: [Rectangle; Key::ALL.len()] = core::array::from_fn(key_area);
        for (i, a) in areas.iter().enumerate() {
            assert!(screen.contains(a.top_left) && screen.contains(a.bottom_right().unwrap()), "{a:?}");
            for b in &areas[i + 1..] {
                assert!(a.intersection(b).is_zero_sized(), "{a:?} overlaps {b:?}");
            }
        }
    }
}
