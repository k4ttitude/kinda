//! The glyph cache benchmark (exercise 4), on the PC:
//!
//! ```text
//! cargo run -p kinda-ui --release --example glyph_bench -- [--font FILE] [--book-font FILE] [--english] [--no-hyphens] [--text FILE.txt] [--size PX] [--pages N] [--hinting off|light|full] [--no-anti-aliasing]
//! ```
//!
//! Lays out a book with the runtime font engine and draws its first pages
//! twice: once from a fresh engine (cold) and once again (warm). Without the
//! cache every draw rasterizes every glyph; with it (`IMPLEMENTED = true` in
//! `ui/src/glyphcache/mod.rs`) the warm pass should rasterize nothing and
//! the cold pass each distinct glyph once. Defaults: built-in Literata, a
//! built-in English and Vietnamese sample, 32 px, 10 pages. `--book-font`
//! draws the text as a book's embedded family (Book fonts on), in that font.
//! `--english` hyphenates by the English patterns; `--no-hyphens` turns
//! Hyphenation off. `--no-anti-aliasing` draws black and white, as the
//! Anti-aliasing setting's Off does.

use std::{convert::Infallible, error::Error, time::Instant};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};
use kinda_ui::{
    SCREEN_SIZE,
    fonts::{Family, Font, FontData, Source},
    glyphcache,
    reader::{
        doc::Face,
        engine::{AntiAlias, BookFace, FontEngine, Hinting, Render},
        layout::{self, Settings},
        txt::Txt,
    },
    storage::NoCard,
};

/// Counts the pixels drawn, so nothing is optimized away.
struct Count(u64);

impl OriginDimensions for Count {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for Count {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        for Pixel(_, c) in pixels {
            self.0 += u64::from(c.luma() < 15);
        }
        Ok(())
    }
}

const SAMPLE: &str = "It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife. \
However little known the feelings or views of such a man may be on his first entering a neighbourhood, this truth is so well fixed in the minds \
of the surrounding families, that he is considered as the rightful property of some one or other of their daughters.\n\
Tiếng Việt có dấu: ệ, ẫ, ở, ựa. Uông Diểu nhìn ra cửa sổ, thấy những con số đếm ngược hiện lên trong võng mạc của mình, \
rồi lại biến mất khi anh nhắm mắt lại. Anh không biết phải nói gì với vợ.\n";

fn main() -> Result<(), Box<dyn Error>> {
    let mut font = None;
    let mut book_font = None;
    let (mut english, mut hyphenate) = (false, true);
    let mut text = None;
    let mut size = 32;
    let mut pages = 10;
    let mut hinting = Hinting::default();
    let mut antialias = Render::default().antialias;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--font" => font = Some(value()?),
            "--book-font" => book_font = Some(value()?),
            "--english" => english = true,
            "--no-hyphens" => hyphenate = false,
            "--no-anti-aliasing" => antialias = AntiAlias::Off,
            "--text" => text = Some(value()?),
            "--size" => size = value()?.parse()?,
            "--pages" => pages = value()?.parse()?,
            "--hinting" => {
                hinting = match value()?.as_str() {
                    "off" => Hinting::Off,
                    "light" => Hinting::Light,
                    "full" => Hinting::Full,
                    other => return Err(format!("unknown hinting {other}").into()),
                }
            }
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }

    let family = match &font {
        // Regular only: the bench draws body text.
        Some(path) => {
            let bytes: &'static [u8] = Box::leak(std::fs::read(path)?.into_boxed_slice());
            Family { name: path.clone(), faces: [Some(Source::Builtin(bytes)), None, None, None] }
        }
        None => Family::builtin(),
    };
    let bytes = match &text {
        Some(path) => std::fs::read(path)?,
        None => SAMPLE.repeat(60).into_bytes(),
    };
    let txt = Txt::parse(bytes);
    let mut doc = txt.chapter(0);
    doc.english = english;
    let settings = Settings { size, book_fonts: book_font.is_some(), hyphenate, ..Settings::default() };
    let area = settings.area(SCREEN_SIZE);

    let engine = FontEngine::load(&mut NoCard, &family).map_err(|e| format!("{e:?}"))?;
    engine.set_render(Render { hinting, antialias, ..engine.render() });
    if let Some(path) = &book_font {
        let bytes: &'static [u8] = Box::leak(std::fs::read(path)?.into_boxed_slice());
        let font = Font::new(FontData::Static(bytes)).map_err(|e| format!("{e:?}"))?;
        engine.set_book(vec![BookFace { family: 1, face: Face::Regular, font }]);
        for run in &mut doc.runs {
            run.family = 1;
        }
    }
    let t = Instant::now();
    let laid = layout::layout(&doc, &engine, &settings, area.size);
    let layout_time = t.elapsed();
    let pages = pages.min(laid.page_count());
    println!(
        "{}: {} px, {} pages in the chapter, {} hyphenated lines, layout {:.1} ms; drawing {pages} pages",
        engine.family(),
        size,
        laid.page_count(),
        laid.lines.iter().filter(|l| l.hyphen).count(),
        layout_time.as_secs_f64() * 1e3
    );
    if !glyphcache::IMPLEMENTED {
        println!("glyph cache: not implemented yet, every glyph is rasterized on every draw");
    }

    let mut ink = Count(0);
    for pass in ["cold", "warm"] {
        let (before, shaped) = (engine.rasterized(), engine.shaped());
        let t = Instant::now();
        for page in 0..pages {
            let Ok(()) = layout::draw_page(&doc, &laid, page, &engine, &settings, area, &mut ink);
        }
        let per_page = t.elapsed().as_secs_f64() * 1e3 / pages.max(1) as f64;
        println!("{pass}: {per_page:.3} ms a page, {} glyphs rasterized, {} shaping calls", engine.rasterized() - before, engine.shaped() - shaped);
    }
    println!("({} ink pixels drawn)", ink.0);
    Ok(())
}
