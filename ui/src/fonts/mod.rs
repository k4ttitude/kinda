//! Runtime fonts: TTF and OTF files from `/.kinda/fonts/` on the card, plus
//! Literata built into the firmware for a card without fonts.
//!
//! - Listing reads only each file's table directory, `name` and `OS/2`
//!   tables (a few KB), to group files into families of up to four faces.
//! - A loaded font keeps the whole file in memory (PSRAM on the device):
//!   shaping reads GSUB, GPOS and outlines all over the file. Literata stays
//!   in flash and costs no RAM.
//! - `outline`: a glyph's points, and heavier or lighter strokes.
//! - `raster`: outlines to anti-aliased bitmaps.

mod outline;
pub mod raster;

use alloc::{boxed::Box, string::String, vec, vec::Vec};

use rustybuzz::ttf_parser::{name::Table as NameTable, name_id, os2};
use core::cell::OnceCell;

use self_cell::self_cell;
use skrifa::{
    FontRef, MetadataProvider, OutlineGlyphCollection,
    outline::{Engine, GlyphStyles, HintingInstance, HintingOptions, SmoothMode, Target},
    prelude::{LocationRef, Size},
};

use self::raster::Synthetic;

use crate::{
    reader::doc::Face,
    storage::{Storage, StorageError},
};

/// Where the card's fonts live; files may also sit one folder down
/// (`/.kinda/fonts/Merriweather/Merriweather-Regular.ttf`).
pub const FONT_DIR: &str = "/.kinda/fonts";

/// The most heap a family's faces may take together. Text faces are
/// 150–700 KB each; CJK fonts, which Kinda doesn't support, run to 10 MB and
/// more. The heap (16 MB of PSRAM) also holds an open book (a TXT up to
/// 4 MB) and the glyph cache.
pub const FAMILY_BUDGET: u64 = 6 << 20;

/// The built-in family's name.
pub const BUILTIN: &str = "Literata";

/// Literata 3 (OFL), the design's reading face, in `Face` order.
static LITERATA: [&[u8]; 4] = [
    include_bytes!("../../fonts/Literata-Regular.ttf"),
    include_bytes!("../../fonts/Literata-Italic.ttf"),
    include_bytes!("../../fonts/Literata-SemiBold.ttf"),
    include_bytes!("../../fonts/Literata-SemiBoldItalic.ttf"),
];

/// Where a face's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Builtin(&'static [u8]),
    Card(String),
}

/// A font family: a name and up to four faces in `Face` order. Regular is
/// always there; a missing face falls back to a near one when drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    pub name: String,
    pub faces: [Option<Source>; 4],
}

impl Family {
    /// Literata, built in.
    pub fn builtin() -> Self {
        Self { name: String::from(BUILTIN), faces: LITERATA.map(|f| Some(Source::Builtin(f))) }
    }

    /// How many faces the family has.
    pub fn styles(&self) -> usize {
        self.faces.iter().flatten().count()
    }
}

/// What listing learns about one font file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceInfo {
    pub path: String,
    pub family: String,
    /// OS/2 weight class: 400 regular, 700 bold.
    pub weight: u16,
    pub italic: bool,
}

/// Why a font didn't load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    Storage(StorageError),
    /// Not a font Kinda can use.
    Invalid,
}

impl From<StorageError> for FontError {
    fn from(e: StorageError) -> Self {
        FontError::Storage(e)
    }
}

/// Every family Kinda can use: Literata first, then the card's by name. A
/// card family named Literata replaces the built-in one.
pub fn families(storage: &mut impl Storage) -> Vec<Family> {
    let infos: Vec<FaceInfo> = storage.fonts().unwrap_or_default().into_iter().filter_map(|p| read_info(storage, &p)).collect();
    let card = group(infos);
    let mut all = Vec::with_capacity(card.len() + 1);
    if !card.iter().any(|f| f.name.eq_ignore_ascii_case(BUILTIN)) {
        all.push(Family::builtin());
    }
    all.extend(card);
    all
}

/// Reads the family name, weight and slant of the font file at `path`, or
/// `None` if it isn't a TTF or OTF file.
pub fn read_info(storage: &mut impl Storage, path: &str) -> Option<FaceInfo> {
    let mut head = [0u8; 12];
    if storage.read_at(path, 0, &mut head).ok()? < head.len() {
        return None;
    }
    // TrueType, OpenType with CFF, or Apple TrueType. Collections (ttcf) aren't supported.
    if !matches!(&head[..4], [0, 1, 0, 0] | b"OTTO" | b"true") {
        return None;
    }
    let tables = usize::from(u16::from_be_bytes([head[4], head[5]]));
    if tables == 0 || tables > 64 {
        return None;
    }
    let mut dir = vec![0u8; tables * 16];
    if storage.read_at(path, 12, &mut dir).ok()? < dir.len() {
        return None;
    }
    let find = |tag: &[u8; 4]| {
        dir.as_chunks::<16>().0.iter().find(|r| &r[..4] == tag).map(|r| {
            let offset = u32::from_be_bytes([r[8], r[9], r[10], r[11]]);
            let length = u32::from_be_bytes([r[12], r[13], r[14], r[15]]);
            (u64::from(offset), length as usize)
        })
    };
    let read_table = |storage: &mut _, (offset, length): (u64, usize), max: usize| -> Option<Vec<u8>> {
        if length > max {
            return None;
        }
        let mut data = vec![0u8; length];
        (Storage::read_at(storage, path, offset, &mut data).ok()? == length).then_some(data)
    };
    let name_data = read_table(storage, find(b"name")?, 256 << 10)?;
    let family = family_name(&NameTable::parse(&name_data)?)?;
    let (weight, italic) = match find(b"OS/2").and_then(|t| read_table(storage, t, 4096)) {
        Some(data) => match os2::Table::parse(&data) {
            Some(t) => (t.weight().to_number(), t.style() != os2::Style::Normal),
            None => (400, false),
        },
        None => (400, false),
    };
    Some(FaceInfo { path: String::from(path), family, weight, italic })
}

/// The typographic family name (id 16), else the family name (id 1),
/// preferring US English, from the Unicode entries.
fn family_name(table: &NameTable<'_>) -> Option<String> {
    let mut best: Option<(u8, String)> = None;
    for name in table.names {
        let rank = match name.name_id {
            name_id::TYPOGRAPHIC_FAMILY => 0,
            name_id::FAMILY => 2,
            _ => continue,
        } + u8::from(name.language_id != 0x409);
        if !name.is_unicode() || best.as_ref().is_some_and(|(r, _)| *r <= rank) {
            continue;
        }
        let units = name.name.as_chunks::<2>().0.iter().map(|&b| u16::from_be_bytes(b));
        let text: String = char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        let text = String::from(text.trim());
        if !text.is_empty() {
            best = Some((rank, text));
        }
    }
    best.map(|(_, name)| name)
}

/// Groups font files into families by name, sorted by name, and picks each
/// family's four faces.
pub fn group(mut infos: Vec<FaceInfo>) -> Vec<Family> {
    infos.sort_by(|a, b| a.family.cmp(&b.family).then(a.path.cmp(&b.path)));
    let mut out = Vec::new();
    for chunk in infos.chunk_by(|a, b| a.family == b.family) {
        let upright: Vec<&FaceInfo> = chunk.iter().filter(|f| !f.italic).collect();
        let italic: Vec<&FaceInfo> = chunk.iter().filter(|f| f.italic).collect();
        let (regular, bold) = pick(if upright.is_empty() { &italic } else { &upright });
        let (italic, bold_italic) = pick(&italic);
        let source = |f: Option<&FaceInfo>| f.map(|f| Source::Card(f.path.clone()));
        out.push(Family {
            name: chunk[0].family.clone(),
            faces: [source(regular), source(italic), source(bold), source(bold_italic)],
        });
    }
    out
}

/// The regular (weight nearest 400) and bold (heavier than regular, at least
/// 550, nearest 700) of `faces`; lighter wins a tie.
fn pick<'a>(faces: &[&'a FaceInfo]) -> (Option<&'a FaceInfo>, Option<&'a FaceInfo>) {
    let nearest = |target: u16, f: &&&FaceInfo| (f.weight.abs_diff(target), f.weight);
    let regular = faces.iter().min_by_key(|f| nearest(400, f)).copied();
    let bold = regular.and_then(|r| {
        faces.iter().filter(|f| f.weight >= 550 && f.weight > r.weight).min_by_key(|f| nearest(700, f)).copied()
    });
    (regular, bold)
}

/// A font's bytes: in flash for the built-in family, on the heap for a
/// card's.
pub enum FontData {
    Static(&'static [u8]),
    Owned(Box<[u8]>),
}

impl FontData {
    fn bytes(&self) -> &[u8] {
        match self {
            FontData::Static(b) => b,
            FontData::Owned(b) => b,
        }
    }
}

/// A font parsed twice: `rustybuzz` shapes, `skrifa` reads outlines (and
/// hints them). Both only borrow the bytes.
pub struct Parsed<'a> {
    shaper: rustybuzz::Face<'a>,
    outlines: OutlineGlyphCollection<'a>,
}

self_cell!(
    struct Cell {
        owner: FontData,
        #[covariant]
        dependent: Parsed,
    }
);

/// A loaded font: its bytes and the faces parsed from them.
pub struct Font {
    cell: Cell,
    /// The auto-hinter's per-font analysis (which glyphs are Latin, Greek,
    /// ...), shared by every size; made on first use.
    styles: OnceCell<GlyphStyles>,
}

impl Font {
    /// Parses `data`. A font needs a space glyph: shaping draws soft hyphens
    /// and zero-width spaces with it, and without one drops them, which
    /// layout can't handle.
    pub fn new(data: FontData) -> Result<Self, FontError> {
        let cell = Cell::try_new(data, |d| {
            let shaper = rustybuzz::Face::from_slice(d.bytes(), 0).ok_or(FontError::Invalid)?;
            if shaper.glyph_index(' ').is_none() {
                return Err(FontError::Invalid);
            }
            let outlines = FontRef::new(d.bytes()).map_err(|_| FontError::Invalid)?.outline_glyphs();
            Ok(Parsed { shaper, outlines })
        })?;
        Ok(Font { cell, styles: OnceCell::new() })
    }

    /// Loads the face at `source`, if it fits in `budget` bytes of heap.
    pub fn load(storage: &mut impl Storage, source: &Source, budget: u64) -> Result<Self, FontError> {
        match source {
            Source::Builtin(bytes) => Self::new(FontData::Static(bytes)),
            Source::Card(path) => {
                if storage.size(path)? > budget {
                    return Err(FontError::Storage(StorageError::TooBig));
                }
                Self::new(FontData::Owned(storage.read(path)?.into_boxed_slice()))
            }
        }
    }

    pub fn face(&self) -> &rustybuzz::Face<'_> {
        &self.cell.borrow_dependent().shaper
    }

    pub fn outlines(&self) -> &OutlineGlyphCollection<'_> {
        &self.cell.borrow_dependent().outlines
    }

    /// A hinter for this font at `size` px, vertical only. Always FreeType's
    /// auto-hinter, as CrossPoint and dpReader force it: a font's own
    /// TrueType hints target Windows screens.
    pub fn hinter(&self, size: u16) -> Option<HintingInstance> {
        let styles = self.styles.get_or_init(|| GlyphStyles::new(self.outlines())).clone();
        let options = HintingOptions { engine: Engine::Auto(Some(styles)), target: Target::from(SmoothMode::Light) };
        HintingInstance::new(self.outlines(), Size::new(f32::from(size)), LocationRef::default(), options).ok()
    }

    /// The heap bytes the file takes (0 for a built-in font).
    pub fn heap_bytes(&self) -> usize {
        match self.cell.borrow_owner() {
            FontData::Static(_) => 0,
            FontData::Owned(b) => b.len(),
        }
    }
}

/// For a face a family lacks: the face to draw instead, and how to make it
/// look like the missing one. Italic falls back to regular slanted, bold to
/// regular widened, bold italic to bold slanted, else italic widened, else
/// regular slanted and widened.
pub fn fallback(have: [bool; 4], face: Face) -> (Face, Synthetic) {
    let has = |f: Face| have[f.index()];
    let (oblique, bold) = (Synthetic { oblique: true, bold: false }, Synthetic { oblique: false, bold: true });
    match face {
        f if has(f) => (f, Synthetic::default()),
        Face::Italic => (Face::Regular, oblique),
        Face::Bold => (Face::Regular, bold),
        Face::BoldItalic if has(Face::Bold) => (Face::Bold, oblique),
        Face::BoldItalic if has(Face::Italic) => (Face::Italic, bold),
        Face::Regular | Face::BoldItalic => (Face::Regular, Synthetic { oblique: true, bold: true }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    fn info(path: &str, family: &str, weight: u16, italic: bool) -> FaceInfo {
        FaceInfo { path: String::from(path), family: String::from(family), weight, italic }
    }

    fn card(path: &str) -> Option<Source> {
        Some(Source::Card(String::from(path)))
    }

    #[test]
    fn reads_name_weight_and_slant_from_the_file() {
        let mut s = MemStorage::with(&[("/.kinda/fonts/a.ttf", LITERATA[3]), ("/.kinda/fonts/b.ttf", b"not a font at all")]);
        let i = read_info(&mut s, "/.kinda/fonts/a.ttf").unwrap();
        assert_eq!((i.family.as_str(), i.weight, i.italic), ("Literata", 600, true));
        assert_eq!(read_info(&mut s, "/.kinda/fonts/b.ttf"), None);
    }

    #[test]
    fn groups_faces_into_families() {
        let fams = group(vec![
            info("/m/Bold.ttf", "Merri", 700, false),
            info("/m/Black.ttf", "Merri", 900, false),
            info("/m/Light.ttf", "Merri", 300, false),
            info("/m/Regular.ttf", "Merri", 400, false),
            info("/m/Italic.ttf", "Merri", 400, true),
            info("/a/A.ttf", "Alpha", 500, false),
            info("/i/I.ttf", "OnlyItalic", 400, true),
        ]);
        let names: Vec<&str> = fams.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Merri", "OnlyItalic"]);
        assert_eq!(fams[0].faces, [card("/a/A.ttf"), None, None, None]);
        assert_eq!(fams[1].faces, [card("/m/Regular.ttf"), card("/m/Italic.ttf"), card("/m/Bold.ttf"), None]);
        assert_eq!(fams[1].styles(), 3);
        // A family of italics only still has a regular.
        assert_eq!(fams[2].faces[0], card("/i/I.ttf"));
    }

    #[test]
    fn semibold_counts_as_bold_and_lighter_wins_a_tie() {
        let fams = group(vec![
            info("/r.ttf", "F", 400, false),
            info("/sb.ttf", "F", 600, false),
            info("/xb.ttf", "F", 800, false),
        ]);
        assert_eq!(fams[0].faces[2], card("/sb.ttf"));
    }

    #[test]
    fn a_card_literata_replaces_the_builtin() {
        let mut s = MemStorage::with(&[("/.kinda/fonts/L.ttf", LITERATA[0]), ("/books/x.ttf", LITERATA[1])]);
        let fams = families(&mut s);
        assert_eq!(fams.len(), 1);
        assert_eq!(fams[0].faces[0], card("/.kinda/fonts/L.ttf"));
        let fams = families(&mut MemStorage::default());
        assert_eq!(fams, [Family::builtin()]);
    }

    #[test]
    fn missing_faces_fall_back() {
        let syn = |oblique, bold| Synthetic { oblique, bold };
        let only_regular = [true, false, false, false];
        assert_eq!(fallback(only_regular, Face::Italic), (Face::Regular, syn(true, false)));
        assert_eq!(fallback(only_regular, Face::Bold), (Face::Regular, syn(false, true)));
        assert_eq!(fallback(only_regular, Face::BoldItalic), (Face::Regular, syn(true, true)));
        assert_eq!(fallback([true, false, true, false], Face::BoldItalic), (Face::Bold, syn(true, false)));
        assert_eq!(fallback([true, true, false, false], Face::BoldItalic), (Face::Italic, syn(false, true)));
        assert_eq!(fallback([true; 4], Face::BoldItalic), (Face::BoldItalic, syn(false, false)));
    }

    #[test]
    fn a_damaged_font_hints_and_draws_within_bounds() {
        // Damaged outlines, not tables: those fail to parse already.
        let whole = Font::new(FontData::Static(LITERATA[0])).unwrap();
        let glyf = whole.face().raw_face().table_records.into_iter().find(|t| t.tag.to_bytes() == *b"glyf").unwrap();
        let (from, to) = (glyf.offset as usize, (glyf.offset + glyf.length) as usize);
        let mut changed = 0;
        for (stride, mask) in [(5, 0xFF), (13, 0x80), (37, 0x41), (101, 0xFF)] {
            let mut bytes = LITERATA[0].to_vec();
            for b in bytes[from..to].iter_mut().step_by(stride) {
                *b ^= mask;
            }
            let font = Font::new(FontData::Owned(bytes.into())).unwrap();
            let mut raster = raster::Rasterizer::default();
            for size in [24, 35, 64] {
                let Some(hint) = font.hinter(size) else { continue };
                for (c, weight16) in "hnmiloeW".chars().flat_map(|c| [(c, 0), (c, -16)]) {
                    let glyph = font.face().glyph_index(c).unwrap().0;
                    let job = raster::Job { glyph, size, hint: Some(&hint), fit_stems: true, synthetic: Synthetic::default(), weight16 };
                    let b = raster.rasterize(font.outlines(), &job);
                    assert!(b.width <= 4 * size && b.height <= 4 * size, "{c} at {size} px: {} by {}", b.width, b.height);
                    changed += usize::from(b != raster.rasterize(whole.outlines(), &job));
                }
            }
        }
        assert!(changed > 50, "the damage doesn't show: the test proves nothing");
    }

    #[test]
    fn loads_builtin_and_card_fonts() {
        let mut s = MemStorage::with(&[("/f.ttf", LITERATA[0]), ("/bad.ttf", b"nope")]);
        let card = |p: &str| Source::Card(String::from(p));
        let f = Font::load(&mut s, &card("/f.ttf"), FAMILY_BUDGET).unwrap();
        assert_eq!(f.heap_bytes(), LITERATA[0].len());
        assert!(f.face().glyph_index('ệ').is_some());
        assert_eq!(Font::load(&mut s, &Source::Builtin(LITERATA[1]), 0).unwrap().heap_bytes(), 0);
        assert_eq!(Font::load(&mut s, &card("/f.ttf"), 1000).err(), Some(FontError::Storage(StorageError::TooBig)));
        assert_eq!(Font::load(&mut s, &card("/bad.ttf"), FAMILY_BUDGET).err(), Some(FontError::Invalid));
        assert_eq!(Font::load(&mut s, &card("/none.ttf"), FAMILY_BUDGET).err(), Some(FontError::Storage(StorageError::NotFound)));
    }
}
