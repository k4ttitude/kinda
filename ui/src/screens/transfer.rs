//! File transfer, running (`17-transfer.html`): the address as text and as a
//! QR code, and what arrived.

use alloc::{format, string::String, vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

use super::wifi::buttons;
use crate::{
    gfx::{
        self, INK, Icon, IconSize, PAPER, TINT,
        text::{self, Align},
    },
    nav::{Action, net::{Do, Net}},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, Row},
};

/// The address's box.
const ADDRESS: u32 = 96;
const GAP: u32 = 14;
/// A module of the QR code: 8 px is 0.7 mm, which a phone reads from 20 cm.
const MODULE: u32 = 8;
/// The white a QR code needs around it, in modules.
const QUIET: u32 = 2;
/// Version 4 holds 78 characters at the lowest correction. An address here
/// has 32 at most.
const MAX_VERSION: u8 = 4;

pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    let transfer = net.transfer();
    frame.header(s::FILE_TRANSFER, false);
    buttons(frame, &[(s::TRANSFER_STOP, None, true, Action::Net(Do::Cancel))]);
    let small = &text::REGULAR_26;
    // All sizes here fit: they're parts of the screen.
    let line = small.line_height() as u32;
    let area = frame.take(24 + line + GAP);
    frame.text(small, s::TRANSFER_OPEN, Point::new(LEFT, area.top_left.y + 24), CONTENT_WIDTH, Align::Left, INK);

    let address = Rectangle::new(frame.take(ADDRESS + GAP).top_left, Size::new(CONTENT_WIDTH, ADDRESS));
    let address = Rectangle::new(Point::new(LEFT, address.top_left.y), address.size);
    let big = &text::BOLD_38;
    frame.paint(|t| gfx::fill_rounded(t, address, RADIUS, TINT));
    frame.text(big, transfer.url(), Point::new(LEFT, address.top_left.y + (ADDRESS as i32 - big.line_height()) / 2), CONTENT_WIDTH, Align::Center, text::Paint::on(INK, TINT));

    let code = Code::new(transfer.url());
    let side = code.as_ref().map_or(0, Code::side);
    let area = frame.take(side + GAP);
    if let Some(code) = code {
        let at = Point::new(LEFT, area.top_left.y);
        frame.paint(|t| code.draw(t, at));
        let left = LEFT + side as i32 + 28;
        let width = (LEFT + CONTENT_WIDTH as i32 - left).max(0) as u32;
        let status = if transfer.visited() { s::TRANSFER_VISITED } else { s::TRANSFER_SCAN };
        let lines: Vec<&str> = small.wrap(status, width as i32, 5).collect();
        let mut y = at.y + (side as i32 - lines.len() as i32 * small.line_height()) / 2;
        for line in lines {
            frame.text(small, line, Point::new(left, y), width, Align::Left, INK);
            y += small.line_height();
        }
    }

    if let Some(name) = transfer.coming() {
        frame.group(s::TRANSFER_COMING, None);
        frame.row(&Row { chevron: false, lead: Some(Icon::Transfer), ..Row::link(name, Action::Nothing) }, false);
    }
    if transfer.count() > 0 {
        frame.group(&format!("{} {}", s::TRANSFER_RECEIVED, transfer.count()), None);
        // As many as fit above the button.
        let room = (frame.rest().size.height / 96) as usize;
        for file in transfer.received().iter().take(room) {
            let size = size_text(file.size);
            frame.row(&Row { chevron: false, lead: Some(Icon::Check), ..Row::link(&file.name, Action::Nothing).value(&size) }, false);
        }
    }
}

/// "1.8 MB".
fn size_text(bytes: u64) -> String {
    const KB: u64 = 1 << 10;
    const MB: u64 = 1 << 20;
    if bytes >= MB {
        let tenths = bytes / (MB / 10);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    } else {
        format!("{} KB", bytes.div_ceil(KB))
    }
}

/// A QR code.
struct Code {
    /// Dark modules, row by row.
    dark: Vec<bool>,
    /// Modules a side, without the white around them.
    modules: u32,
}

impl Code {
    /// `None` if `text` is empty or too long for `MAX_VERSION`.
    fn new(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let max = Version::new(MAX_VERSION);
        let (mut scratch, mut out) = (vec![0; max.buffer_len()], vec![0; max.buffer_len()]);
        // The best correction that fits the same size is taken anyway.
        let code = QrCode::encode_text(text, &mut scratch, &mut out, QrCodeEcc::Low, Version::MIN, max, None, true).ok()?;
        let size = code.size();
        let dark = (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).map(|(x, y)| code.get_module(x, y)).collect();
        Some(Self { dark, modules: u32::try_from(size).ok()? })
    }

    /// Its side in pixels, with the white around it.
    fn side(&self) -> u32 {
        (self.modules + 2 * QUIET) * MODULE
    }

    fn draw<D: DrawTarget<Color = Gray4>>(&self, target: &mut D, at: Point) -> Result<(), D::Error> {
        target.fill_solid(&Rectangle::new(at, Size::new_equal(self.side())), PAPER)?;
        // Fits: at most 33 modules of 8 px.
        let px = |module: usize| ((module as u32 + QUIET) * MODULE) as i32;
        for (y, row) in self.dark.chunks(self.modules.max(1) as usize).enumerate() {
            let mut x = 0;
            // A run of dark modules is one rectangle.
            for run in row.chunk_by(|a, b| a == b) {
                if run.first() == Some(&true) {
                    target.fill_solid(&Rectangle::new(at + Point::new(px(x), px(y)), Size::new(run.len() as u32 * MODULE, MODULE)), INK)?;
                }
                x += run.len();
            }
        }
        Ok(())
    }
}

const _: () = assert!(IconSize::M as u32 <= 96, "a row holds its icon");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_well() {
        for (bytes, text) in [(0, "0 KB"), (1, "1 KB"), (98_304, "96 KB"), (1_048_576, "1.0 MB"), (1_887_437, "1.8 MB"), (52_428_800, "50.0 MB")] {
            assert_eq!(size_text(bytes), text);
        }
    }

    #[test]
    fn the_longest_address_has_a_code_and_fits() {
        let longest = "http://192.168.100.200/9999";
        assert!(text::BOLD_38.width(longest) <= CONTENT_WIDTH as i32);
        let code = Code::new(longest).unwrap();
        // The corner every QR code has: a dark ring around white.
        let n = code.modules as usize;
        assert!(code.dark[..7].iter().all(|&d| d) && code.dark[n] && !code.dark[n + 1]);
        assert!(code.side() < CONTENT_WIDTH / 2);
        assert!(Code::new("").is_none() && Code::new(&"x".repeat(200)).is_none());
    }
}
