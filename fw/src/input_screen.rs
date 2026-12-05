//! The step-1 test screen: a box per key that turns black while the key is
//! down, and a dot where the screen is touched.

use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Circle, PrimitiveStyle, Rectangle},
    text::{Alignment, Baseline, Text, TextStyleBuilder},
};

use crate::{
    board::{self, Bezel, Contact},
    image::{self, Mono},
};

/// Everything the screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// Pressed expander keys, as `board::KEYS` bits.
    pub keys: u16,
    pub boot: bool,
    pub touch: Option<Contact>,
}

impl Inputs {
    fn bezel(&self) -> Option<Bezel> {
        self.touch.and_then(Contact::bezel)
    }

    /// The touch on the panel itself, not on a bezel key.
    fn panel_touch(&self) -> Option<Contact> {
        self.touch.filter(|c| c.bezel().is_none())
    }
}

const BOX_SIZE: Size = Size::new(150, 90);
const BOX_GAP: i32 = 12;
const MARGIN: i32 = 24;
const DOT_DIAMETER: u32 = 30;

/// Draws the whole screen for `inputs` into `img`.
pub fn draw(img: &mut Mono, inputs: &Inputs) {
    img.clear();
    let black = BinaryColor::On;
    let text = MonoTextStyle::new(&FONT_10X20, black);

    let Ok(()) = Rectangle::new(Point::new(8, 8), Size::new(image::WIDTH - 16, image::HEIGHT - 16))
        .into_styled(PrimitiveStyle::with_stroke(black, 4))
        .draw(img);
    let Ok(_) = Text::new("Kinda input test", Point::new(MARGIN, 60), text).draw(img);

    let keys = [
        ("VOL+", inputs.keys & board::VOLUME_UP != 0),
        ("VOL-", inputs.keys & board::VOLUME_DOWN != 0),
        ("POWER", inputs.keys & board::POWER_KEY != 0),
        ("BOOT", inputs.boot),
        ("HOME", inputs.bezel() == Some(Bezel::Home)),
        ("PREV", inputs.bezel() == Some(Bezel::Prev)),
        ("NEXT", inputs.bezel() == Some(Bezel::Next)),
    ];
    for (i, (label, pressed)) in keys.into_iter().enumerate() {
        // Four boxes in the first row, three in the second.
        let (col, row) = (i % 4, i / 4);
        let top_left = Point::new(
            MARGIN + col as i32 * (BOX_SIZE.width as i32 + BOX_GAP),
            100 + row as i32 * (BOX_SIZE.height as i32 + BOX_GAP),
        );
        draw_key(img, label, Rectangle::new(top_left, BOX_SIZE), pressed);
    }

    let Ok(_) = Text::new("Touch anywhere below", Point::new(MARGIN, 340), text).draw(img);
    if let Some(c) = inputs.panel_touch() {
        // Raw touch coordinates are portrait pixels already.
        let center = Point::new(i32::from(c.x), i32::from(c.y));
        let Ok(()) = Circle::with_center(center, DOT_DIAMETER)
            .into_styled(PrimitiveStyle::with_fill(black))
            .draw(img);
    }
}

/// A key box: black with white text while pressed, outlined otherwise.
fn draw_key(img: &mut Mono, label: &str, area: Rectangle, pressed: bool) {
    let (fill, ink) = if pressed {
        (PrimitiveStyle::with_fill(BinaryColor::On), BinaryColor::Off)
    } else {
        (PrimitiveStyle::with_stroke(BinaryColor::On, 3), BinaryColor::On)
    };
    let Ok(()) = area.into_styled(fill).draw(img);
    let centered = TextStyleBuilder::new().alignment(Alignment::Center).baseline(Baseline::Middle).build();
    let Ok(_) = Text::with_text_style(label, area.center(), MonoTextStyle::new(&FONT_10X20, ink), centered).draw(img);
}
