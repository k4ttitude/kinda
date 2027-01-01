//! Letter spacing 0 draws exactly what the reader drew before there was a
//! letter spacing (v0.7.3): the same lines, pages and pixels.
//!
//! `no_letter_spacing.txt` was recorded from that version: for each size,
//! alignment, hinting and anti-aliasing, a hash of the layout and one of every
//! page's pixels. A change that alters the reader's text on purpose records it
//! again, and says so in its commit:
//!
//! ```text
//! env KINDA_RECORD=1 cargo test -p kinda-ui --test no_letter_spacing
//! ```

use std::{convert::Infallible, fmt::Write as _};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{
    SCREEN_SIZE,
    reader::{
        doc::{Block, BlockKind, Doc, DocBuilder, Face, TextAlign},
        engine::{FontEngine, Hinting, Render},
        layout::{self, Settings},
    },
};

/// FNV-1a, 64 bits.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    }
}

struct Screen(Vec<u8>);

impl OriginDimensions for Screen {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for Screen {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        for Pixel(p, c) in pixels {
            if self.bounding_box().contains(p) {
                self.0[p.y as usize * SCREEN_SIZE.width as usize + p.x as usize] = c.luma();
            }
        }
        Ok(())
    }
}

/// English with pattern and soft hyphens, ligatures and kerning, Vietnamese
/// composed and not, four faces that change inside a word too, headings,
/// a centered and a right-aligned paragraph, a rule, and words too long for
/// a line.
fn sample() -> Doc {
    let mut b = DocBuilder::new();
    let heading = |level| Block { kind: BlockKind::Heading(level), ..Block::default() };
    b.start_block(heading(1));
    b.push_text("The Official Affidavit of AVA Wolffe: Notwithstanding Counterrevolutionary Telecommunications");
    b.start_block(Block::default());
    b.push_text("Notwithstanding the extraordinarily uncharacteristic circumstances, the representatives of the international ");
    b.set_face(Face::Italic);
    b.push_text("telecommunications consortium");
    b.set_face(Face::Regular);
    b.push_text(" acknowledged their responsibilities—including the in");
    b.set_face(Face::Bold);
    b.push_text("stitution");
    b.set_face(Face::BoldItalic);
    b.push_text("alization");
    b.set_face(Face::Regular);
    b.push_text(" of misunderstandings, and the chief officer’s first fjord offered sufficient waffles; AV To We “Ty.” 1984/85.");
    b.start_block(heading(2));
    b.push_text("Chương một: Tiếng Việt");
    b.start_block(Block::default());
    b.push_text("Uông Diểu nhìn ra cửa sổ, thấy những con số đếm ngược hiện lên trong võng mạc của mình, rồi lại biến mất khi anh nhắm mắt lại. ");
    b.set_face(Face::Italic);
    b.push_text("Anh không biết phải nói gì với vợ, ệ ẫ ở ựa. ");
    b.set_face(Face::Bold);
    b.push_text("Nguyễn Thị Thuyết");
    b.set_face(Face::Regular);
    b.push_text(" viết y\u{303}\u{323} rồi e\u{302}\u{323} bằng dấu rời, a\u{200B}b.");
    b.start_block(Block::default());
    b.push_text(&"extra\u{AD}ordi\u{AD}narily of\u{AD}fice well-known ".repeat(6));
    b.push_text("Supercalifragilisticexpialidocious");
    b.push_text(&"x".repeat(70));
    b.line_break();
    b.push_text("♥ שלום after a line break.");
    b.push_empty(BlockKind::Rule, 16);
    b.start_block(Block { align: Some(TextAlign::Center), ..Block::default() });
    b.push_text("A centered epigraph, on two lines at every size there is, or nearly so.");
    b.start_block(Block { align: Some(TextAlign::Right), ..Block::default() });
    b.push_text("Right-aligned, signed by the office.");
    b.start_block(Block { kind: BlockKind::ListItem, margin_left: 24, ..Block::default() });
    b.push_text("A list item that runs over its first line, with an affable, effortless finish to it.");
    let mut doc = b.finish();
    doc.english = true;
    doc
}

/// Every size on its own thread: together they draw some 300 pages.
fn record() -> String {
    std::thread::scope(|threads| {
        let sizes = [24, 27, 32, 42, 48, 64].map(|size| threads.spawn(move || record_size(size)));
        sizes.map(|size| size.join().expect("drawn")).concat()
    })
}

fn record_size(size: u32) -> String {
    let doc = sample();
    let mut out = String::new();
    for justify in [true, false] {
        let settings = Settings { size, justify, ..Settings::default() };
        let area = settings.area(SCREEN_SIZE);
        let engine = FontEngine::builtin();
        let laid = layout::layout(&doc, &engine, &settings, area.size);
        let mut lines = Hash::new();
        lines.add(format!("{:?} {:?}", laid.lines, laid.pages).as_bytes());
        writeln!(out, "{size} px, justify {justify}: {} lines {:016x}", laid.lines.len(), lines.0).expect("a String");
        for hinting in [Hinting::Off, Hinting::Light, Hinting::Full] {
            for antialias in [true, false] {
                engine.set_render(Render { hinting, antialias, ..Render::default() });
                let mut pixels = Hash::new();
                for page in 0..laid.page_count() {
                    let mut screen = Screen(vec![15; (SCREEN_SIZE.width * SCREEN_SIZE.height) as usize]);
                    let Ok(()) = layout::draw_page(&doc, &laid, page, &engine, &settings, area, &mut screen);
                    pixels.add(&screen.0);
                }
                writeln!(out, "  {hinting:?}, anti-aliasing {antialias}: {:016x}", pixels.0).expect("a String");
            }
        }
    }
    out
}

#[test]
fn without_letter_spacing_nothing_moves() {
    let now = record();
    if std::env::var_os("KINDA_RECORD").is_some() {
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no_letter_spacing.txt"), &now).expect("written");
        return;
    }
    for (now, before) in now.lines().zip(include_str!("no_letter_spacing.txt").lines()) {
        assert_eq!(now, before);
    }
    assert_eq!(now.lines().count(), include_str!("no_letter_spacing.txt").lines().count());
}
