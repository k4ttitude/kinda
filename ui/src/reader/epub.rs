//! EPUB 2 and 3. Opening reads the zip directory, `container.xml`, the
//! package (metadata, manifest, spine), the contents (EPUB 3 nav document,
//! else the EPUB 2 NCX) and the stylesheets. Each spine item is a chapter,
//! parsed from XHTML into a `Doc` when the reader gets to it.
//!
//! Supported: paragraphs, headings, lists, blockquotes, line breaks,
//! bold and italic, rules, and the CSS subset in `css`. Images show their
//! alt text. Tables flatten into paragraphs.

use alloc::{string::String, vec::Vec};

use super::{
    OpenError, Position, TocEntry,
    css::{FontFace, Sheet},
    doc::{Block, BlockKind, Doc, DocBuilder, Face, TextAlign},
    embed::{self, Scheme},
    engine::BookFace,
    nfc,
    xpointer::{Pointer, Walk},
    xml::{self, Token, Tokenizer, local},
    zip::{Zip, ZipError},
};
use crate::{
    fonts::{Font, FontData, FontError},
    gfx::text,
    storage::{Storage, StorageError},
};

/// The largest embedded font file Kinda loads. Text faces are 30 to 700 KB;
/// a full CJK font, which Kinda can't show anyway, runs to 10 MB.
pub const MAX_FONT_FILE: u64 = 2 << 20;

/// The most heap a book's embedded faces take together. The reader's own
/// family takes up to `fonts::FAMILY_BUDGET` (6 MB) next to them in the
/// 16 MB heap, with the open chapter and the caches.
pub const BOOK_FONTS_BUDGET: u64 = 4 << 20;

impl From<ZipError> for OpenError {
    fn from(e: ZipError) -> Self {
        match e {
            ZipError::Storage(s) => OpenError::Storage(s),
            ZipError::Corrupt => OpenError::Format("This EPUB is damaged."),
            ZipError::Unsupported => OpenError::Format("This EPUB uses a compression Kinda can't read."),
            ZipError::NotFound => OpenError::Format("This EPUB is missing a file it needs."),
        }
    }
}

#[derive(Debug)]
struct Chapter {
    /// Path in the zip.
    path: String,
    size: u32,
    /// Its place in the whole spine, from 1: KOReader counts items there that
    /// Kinda leaves out (`linear="no"`, pictures).
    fragment: u32,
}

/// An open EPUB.
#[derive(Debug)]
pub struct Epub {
    zip: Zip,
    chapters: Vec<Chapter>,
    toc: Vec<TocEntry>,
    /// The fragment (`#id`) each contents entry points at, if any.
    anchors: Vec<Option<String>>,
    sheet: Sheet,
    /// The embedded faces the CSS uses (`Sheet::used_faces`).
    fonts: Vec<FontFace>,
    /// Files `META-INF/encryption.xml` lists, by zip path.
    scrambled: Vec<(String, Scheme)>,
    /// The package's unique identifier, the IDPF scheme's key.
    uid: String,
    /// The first identifier that is a UUID, the Adobe scheme's key: a book
    /// may name an ISBN as its unique identifier and carry a UUID besides.
    uuid: String,
    /// The book's `dc:language` is English: hyphenation patterns apply.
    english: bool,
    pub title: String,
    pub author: String,
}

/// Bytes as text, without a byte order mark.
fn utf8(bytes: Vec<u8>) -> String {
    let mut s = String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    if s.starts_with('\u{FEFF}') {
        s.drain(..3);
    }
    s
}

/// The folder part of a zip path, with its trailing slash ("" at the root).
fn dir_of(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..=i])
}

/// Resolves `href` (relative, maybe percent-encoded, maybe with a
/// `#fragment`) against folder `dir`. Returns the zip path and fragment.
fn resolve(dir: &str, href: &str) -> (String, Option<String>) {
    let href = xml::decoded(href);
    let (path, fragment) = match href.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f))),
        None => (href.as_str(), None),
    };
    let decoded = percent_decode(path);
    let mut parts: Vec<&str> = if decoded.starts_with('/') { Vec::new() } else { dir.split('/').filter(|p| !p.is_empty()).collect() };
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    (parts.join("/"), fragment.filter(|f| !f.is_empty()))
}

fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return String::from(s);
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (bytes.get(i + 1).and_then(|&b| hex(b)), bytes.get(i + 2).and_then(|&b| hex(b)))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    utf8(out)
}

/// Text inside an element (a title, a contents entry), decoded, composed,
/// whitespace collapsed.
fn collapse_into(raw: &str, out: &mut String) {
    let mut decoded = String::new();
    xml::decode(raw, &mut decoded);
    for word in decoded.split_whitespace() {
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        nfc::push_composed(out, word);
    }
}

/// What the library needs from an EPUB without opening it to read: the
/// package's title and author, and its cover image's path in the zip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub title: String,
    pub author: String,
    pub cover: Option<String>,
}

/// Reads the package file only: no contents, no style sheets.
pub fn info(storage: &mut impl Storage, path: &str) -> Result<(Zip, Info), OpenError> {
    let zip = Zip::open(storage, path)?;
    let container = utf8(zip.read(storage, "META-INF/container.xml")?);
    let opf_path = rootfile(&container).ok_or(OpenError::Format("This EPUB has no package file."))?;
    let opf = utf8(zip.read(storage, &opf_path)?);
    let opf_dir = dir_of(&opf_path);
    let mut info = Info::default();
    // EPUB 2 names the cover's manifest id in a meta; EPUB 3 marks the item.
    let mut cover_id = None;
    let mut images: Vec<(String, String)> = Vec::new();
    let mut tokens = Tokenizer::new(&opf);
    while let Some(t) = tokens.next() {
        let Token::Start { name, attrs, empty } = t else { continue };
        match local(name) {
            "title" if info.title.is_empty() && !empty => collapse_into(tokens.skip_element(name), &mut info.title),
            "creator" if info.author.is_empty() && !empty => collapse_into(tokens.skip_element(name), &mut info.author),
            "meta" if attrs.get("name") == Some("cover") => cover_id = attrs.get("content").map(xml::decoded),
            "item" => {
                let (Some(id), Some(href)) = (attrs.get("id"), attrs.get("href")) else { continue };
                let media = attrs.get("media-type").unwrap_or("");
                if !media.starts_with("image/") {
                    continue;
                }
                let path = resolve(opf_dir, href).0;
                if attrs.get("properties").is_some_and(|p| p.split_whitespace().any(|p| p == "cover-image")) {
                    info.cover = Some(path.clone());
                }
                images.push((xml::decoded(id), path));
            }
            _ => {}
        }
    }
    if info.cover.is_none() {
        let by_id = cover_id.and_then(|id| images.iter().find(|(i, _)| *i == id));
        // Last resort: an image named like a cover.
        let named = || images.iter().find(|(i, p)| i.to_ascii_lowercase().contains("cover") || p.to_ascii_lowercase().contains("cover"));
        info.cover = by_id.or_else(named).map(|(_, p)| p.clone());
    }
    Ok((zip, info))
}

/// The package file's path, from `META-INF/container.xml`.
fn rootfile(container: &str) -> Option<String> {
    Tokenizer::new(container).find_map(|t| match t {
        Token::Start { name, attrs, .. } if local(name) == "rootfile" => attrs.get("full-path").map(xml::decoded),
        Token::Start { .. } | Token::End { .. } | Token::Text(_) | Token::CData(_) => None,
    })
}

struct ManifestItem {
    id: String,
    path: String,
    media: String,
    properties: String,
}

impl Epub {
    /// Whether the file's directory still says the same.
    pub fn is_unchanged(&self, storage: &mut impl Storage) -> Result<bool, StorageError> {
        self.zip.is_unchanged(storage)
    }

    pub fn open(storage: &mut impl Storage, path: &str) -> Result<Self, OpenError> {
        let zip = Zip::open(storage, path)?;
        let container = utf8(zip.read(storage, "META-INF/container.xml")?);
        let opf_path = rootfile(&container).ok_or(OpenError::Format("This EPUB has no package file."))?;
        let opf = utf8(zip.read(storage, &opf_path)?);
        let opf_dir = dir_of(&opf_path);

        let mut title = String::new();
        let mut author = String::new();
        let mut manifest: Vec<ManifestItem> = Vec::new();
        // With whether it's part of the book's reading order.
        let mut spine_ids: Vec<(String, bool)> = Vec::new();
        let mut ncx_id = None;
        // The identifier the package names unique, else the first.
        let (mut uid_id, mut uid, mut first_id) = (None, None, None);
        let mut uuid = None;
        let mut language = None;
        let mut tokens = Tokenizer::new(&opf);
        while let Some(t) = tokens.next() {
            let Token::Start { name, attrs, empty } = t else { continue };
            match local(name) {
                "package" => uid_id = attrs.get("unique-identifier").map(xml::decoded),
                "identifier" if !empty => {
                    let id = attrs.get("id").map(xml::decoded);
                    let text = String::from(xml::decoded(tokens.skip_element(name)).trim());
                    if uuid.is_none() && embed::is_uuid(&text) {
                        uuid = Some(text.clone());
                    }
                    if uid.is_none() && id.is_some() && id == uid_id {
                        uid = Some(text);
                    } else if first_id.is_none() {
                        first_id = Some(text);
                    }
                }
                "language" if language.is_none() && !empty => language = Some(is_english(tokens.skip_element(name))),
                "title" if title.is_empty() && !empty => collapse_into(tokens.skip_element(name), &mut title),
                "creator" if author.is_empty() && !empty => collapse_into(tokens.skip_element(name), &mut author),
                "item" => {
                    if let (Some(id), Some(href)) = (attrs.get("id"), attrs.get("href")) {
                        manifest.push(ManifestItem {
                            id: xml::decoded(id),
                            path: resolve(opf_dir, href).0,
                            media: String::from(attrs.get("media-type").unwrap_or("")),
                            properties: String::from(attrs.get("properties").unwrap_or("")),
                        });
                    }
                }
                "spine" => ncx_id = attrs.get("toc").map(xml::decoded),
                "itemref" => {
                    if let Some(id) = attrs.get("idref") {
                        spine_ids.push((xml::decoded(id), attrs.get("linear") != Some("no")));
                    }
                }
                _ => {}
            }
        }
        let item = |id: &str| manifest.iter().find(|m| m.id == id);
        let chapters: Vec<Chapter> = spine_ids
            .iter()
            .filter_map(|(id, linear)| Some((item(id)?, linear)))
            .zip(1u32..)
            .filter(|((m, linear), _)| **linear && (m.media.contains("html") || m.media.is_empty()))
            .filter_map(|((m, _), fragment)| zip.entry(&m.path).map(|e| Chapter { path: m.path.clone(), size: e.size, fragment }))
            .collect();
        if chapters.is_empty() {
            return Err(OpenError::Format("This EPUB has no chapters."));
        }

        let sheet = read_sheets(&zip, storage, &manifest);
        let fonts: Vec<FontFace> = sheet.used_faces().cloned().collect();
        // Most books have no encryption.xml; without it nothing's scrambled.
        let scrambled = match zip.read(storage, "META-INF/encryption.xml") {
            Ok(bytes) => embed::listed(&utf8(bytes)).into_iter().map(|(uri, scheme)| (resolve("", &uri).0, scheme)).collect(),
            Err(_) => Vec::new(),
        };

        // Contents: EPUB 3 nav first, else the NCX. A book without either
        // still reads, with an empty contents screen.
        let nav = manifest.iter().find(|m| m.properties.split_whitespace().any(|p| p == "nav"));
        let ncx = ncx_id.as_deref().and_then(item).or_else(|| manifest.iter().find(|m| m.media == "application/x-dtbncx+xml"));
        let mut links: Vec<Link> = Vec::new();
        if let Some(nav) = nav
            && let Ok(bytes) = zip.read(storage, &nav.path)
        {
            links = nav_links(&utf8(bytes), dir_of(&nav.path));
        }
        if links.is_empty()
            && let Some(ncx) = ncx
            && let Ok(bytes) = zip.read(storage, &ncx.path)
        {
            links = ncx_links(&utf8(bytes), dir_of(&ncx.path));
        }
        let mut toc = Vec::new();
        let mut anchors = Vec::new();
        for (title, level, path, fragment) in links {
            if let Some(chapter) = chapters.iter().position(|c| c.path == path) {
                toc.push(TocEntry { title, level, chapter: chapter as u32, offset: 0 });
                anchors.push(fragment);
            }
        }

        let uid = uid.or(first_id).unwrap_or_default();
        let uuid = uuid.unwrap_or_else(|| uid.clone());
        let english = language.unwrap_or(false);
        Ok(Self { zip, chapters, toc, anchors, sheet, fonts, scrambled, uid, uuid, english, title, author })
    }

    /// The unpacked size of the faces `load_fonts` tries, by the zip's
    /// directory. A face too big to load isn't read, so it doesn't count.
    pub fn font_file_bytes(&self) -> u64 {
        let sizes = self.fonts.iter().filter_map(|f| self.zip.entry(&f.path)).map(|e| u64::from(e.size));
        sizes.filter(|&size| size <= MAX_FONT_FILE).fold(0, u64::saturating_add)
    }

    /// The embedded faces the book's CSS uses, loaded, within
    /// `BOOK_FONTS_BUDGET` bytes in all: every family's regular face
    /// first, the face most text needs, then the rest in CSS order.
    /// A face that fails (a missing file, too big, not TTF or OTF, scrambled
    /// with a scheme Kinda can't undo) is left out, so its text draws in the
    /// reader's font: that is the error's handling.
    pub fn load_fonts(&self, storage: &mut impl Storage) -> Vec<BookFace> {
        let mut budget = BOOK_FONTS_BUDGET;
        let mut out = Vec::new();
        let regular = |f: &&FontFace| f.face == Face::Regular;
        for face in self.fonts.iter().filter(regular).chain(self.fonts.iter().filter(|f| !regular(f))) {
            if let Ok(font) = self.load_font(storage, face, budget.min(MAX_FONT_FILE)) {
                budget = budget.saturating_sub(font.heap_bytes() as u64);
                out.push(BookFace { family: face.family, face: face.face, font });
            }
        }
        out
    }

    /// Loads one embedded face of at most `max` bytes.
    fn load_font(&self, storage: &mut impl Storage, face: &FontFace, max: u64) -> Result<Font, FontError> {
        let mut bytes = self.zip.read_max(storage, &face.path, max).map_err(|e| match e {
            ZipError::Storage(e) => FontError::Storage(e),
            ZipError::Corrupt | ZipError::Unsupported | ZipError::NotFound => FontError::Invalid,
        })?;
        if let Some(&(_, scheme)) = self.scrambled.iter().find(|(path, _)| path.eq_ignore_ascii_case(&face.path))
            && !embed::unscramble(&mut bytes, scheme, if scheme == Scheme::Adobe { &self.uuid } else { &self.uid })
        {
            return Err(FontError::Invalid);
        }
        Font::new(FontData::Owned(bytes.into_boxed_slice()))
    }

    pub fn chapter_count(&self) -> usize {
        self.chapters.len()
    }

    pub fn weights(&self) -> impl Iterator<Item = u32> + '_ {
        self.chapters.iter().map(|c| c.size)
    }

    pub fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    /// The fragment contents entry `i` points at.
    pub fn anchor(&self, i: usize) -> Option<&str> {
        self.anchors.get(i).and_then(|a| a.as_deref())
    }

    /// Parses chapter `index`, recording where the contents' anchors in it
    /// land. A chapter over `MAX_CHAPTER` is refused: parsing it would need
    /// its compressed and inflated bytes, its text and runs at once.
    pub fn chapter(&self, storage: &mut impl Storage, index: usize) -> Result<Doc, OpenError> {
        let Some(chapter) = self.chapters.get(index) else { return Ok(Doc::default()) };
        let html = self.html(storage, chapter)?;
        let wanted: Vec<&str> =
            self.toc.iter().zip(&self.anchors).filter(|(e, _)| e.chapter as usize == index).filter_map(|(_, a)| a.as_deref()).collect();
        let mut doc = xhtml_doc(&html, &self.sheet, &wanted);
        doc.english = self.english;
        Ok(doc)
    }

    fn html(&self, storage: &mut impl Storage, chapter: &Chapter) -> Result<String, OpenError> {
        if chapter.size > MAX_CHAPTER {
            return Err(OpenError::Format("This chapter is too large for Kinda."));
        }
        Ok(utf8(self.zip.read(storage, &chapter.path)?))
    }

    /// The XPointer KOReader has for `at` (see `xpointer`). Parses the chapter.
    pub fn pointer(&self, storage: &mut impl Storage, at: Position) -> Result<Option<String>, OpenError> {
        let Some(chapter) = self.chapters.get(at.chapter as usize) else { return Ok(None) };
        let mut walk = Walk::to_pointer(at.offset, chapter.fragment);
        xhtml_doc_with(&self.html(storage, chapter)?, &self.sheet, &[], Some(&mut walk));
        Ok(walk.pointer())
    }

    /// Where KOReader's `pointer` is. `None` if this book has no such place,
    /// or Kinda leaves that part of it out.
    pub fn find_pointer(&self, storage: &mut impl Storage, pointer: &str) -> Result<Option<Position>, OpenError> {
        let Some(pointer) = Pointer::parse(pointer) else { return Ok(None) };
        let Some((index, chapter)) = self.chapters.iter().enumerate().find(|(_, c)| c.fragment == pointer.fragment) else { return Ok(None) };
        let mut walk = Walk::to_offset(pointer);
        xhtml_doc_with(&self.html(storage, chapter)?, &self.sheet, &[], Some(&mut walk));
        // Fits: a spine has far fewer items.
        Ok(walk.offset().map(|offset| Position { chapter: index as u32, offset }))
    }
}

/// Whether a `dc:language` tag (`en`, `en-US`, `eng`) names English.
fn is_english(tag: &str) -> bool {
    let tag = tag.trim();
    let base = tag.split(['-', '_']).next().unwrap_or("");
    base.eq_ignore_ascii_case("en") || base.eq_ignore_ascii_case("eng")
}

/// The book's stylesheets. Every sheet's `@font-face` rules go in first, so
/// a `font-family` in one file finds a family another declares. Each file
/// is read twice rather than all kept at once: a book may have many sheets,
/// and fonts inlined as `data:` URLs make one sheet megabytes. A sheet that
/// can't be read is left out; the book reads without its styles.
fn read_sheets(zip: &Zip, storage: &mut impl Storage, manifest: &[ManifestItem]) -> Sheet {
    let mut sheet = Sheet::default();
    for css in manifest.iter().filter(|m| m.media == "text/css") {
        if let Ok(bytes) = zip.read(storage, &css.path) {
            sheet.add_font_faces(&utf8(bytes), |href| resolve(dir_of(&css.path), href).0);
        }
    }
    for css in manifest.iter().filter(|m| m.media == "text/css") {
        if let Ok(bytes) = zip.read(storage, &css.path) {
            sheet.add(&utf8(bytes));
        }
    }
    sheet
}

/// The largest chapter Kinda parses, uncompressed. The largest in the test
/// books is 1.34 MB (Hỏa Ngục, the whole book in one file).
const MAX_CHAPTER: u32 = 2 << 20;

/// A contents link: title, nesting level, zip path, fragment.
type Link = (String, u8, String, Option<String>);

/// The links of the nav document's `toc` nav, or of its first nav when none
/// is marked `toc`.
fn nav_links(html: &str, dir: &str) -> Vec<Link> {
    let mut tokens = Tokenizer::new(html);
    let mut first: Option<Vec<Link>> = None;
    let mut current: Vec<Link> = Vec::new();
    // Inside a nav: how deep in nested navs, and whether it's the toc.
    let mut nav_depth = 0u32;
    let mut is_toc = false;
    let mut depth = 0u8;
    while let Some(t) = tokens.next() {
        match t {
            Token::Start { name, attrs, empty: false } if local(name) == "nav" => {
                if nav_depth == 0 {
                    is_toc = attrs.iter().any(|(n, v)| local(n) == "type" && v.split_whitespace().any(|w| w == "toc"));
                    current.clear();
                    depth = 0;
                }
                nav_depth += 1;
            }
            Token::End { name } if local(name) == "nav" && nav_depth > 0 => {
                nav_depth -= 1;
                if nav_depth == 0 {
                    if is_toc {
                        return current;
                    }
                    if first.is_none() {
                        first = Some(core::mem::take(&mut current));
                    }
                }
            }
            Token::Start { name, empty: false, .. } if nav_depth > 0 && matches!(local(name), "ol" | "ul") => {
                depth = depth.saturating_add(1);
            }
            Token::End { name } if nav_depth > 0 && matches!(local(name), "ol" | "ul") => depth = depth.saturating_sub(1),
            Token::Start { name, attrs, empty: false } if nav_depth > 0 && local(name) == "a" => {
                let href = attrs.get("href").unwrap_or("");
                let mut title = String::new();
                // The link's text, through any nested spans.
                for t in Tokenizer::new(tokens.skip_element(name)) {
                    if let Token::Text(s) | Token::CData(s) = t {
                        collapse_into(s, &mut title);
                    }
                }
                if !href.is_empty() && !title.is_empty() {
                    let (path, fragment) = resolve(dir, href);
                    current.push((title, depth.saturating_sub(1), path, fragment));
                }
            }
            Token::Start { .. } | Token::End { .. } | Token::Text(_) | Token::CData(_) => {}
        }
    }
    first.unwrap_or_default()
}

/// (title, level, path, fragment) of every navPoint in an NCX.
fn ncx_links(ncx: &str, dir: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut depth = 0u8;
    let mut label = String::new();
    let mut in_label = false;
    for t in Tokenizer::new(ncx) {
        match t {
            Token::Start { name, empty: false, .. } if local(name) == "navPoint" => {
                depth = depth.saturating_add(1);
                label.clear();
            }
            Token::End { name } if local(name) == "navPoint" => depth = depth.saturating_sub(1),
            Token::Start { name, empty: false, .. } if local(name) == "navLabel" => in_label = true,
            Token::End { name } if local(name) == "navLabel" => in_label = false,
            Token::Text(s) | Token::CData(s) if in_label => collapse_into(s, &mut label),
            Token::Start { name, attrs, .. } if local(name) == "content" && depth > 0 => {
                if let Some(src) = attrs.get("src")
                    && !label.is_empty()
                {
                    let (path, fragment) = resolve(dir, src);
                    out.push((core::mem::take(&mut label), depth - 1, path, fragment));
                }
            }
            Token::Start { .. } | Token::End { .. } | Token::Text(_) | Token::CData(_) => {}
        }
    }
    out
}

/// A tag name, lowercase, without its prefix; kept inline so the element
/// stack doesn't allocate. Longer names (rare, none the reader styles) are
/// cut, which only matters for matching their end tag.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Tag {
    bytes: [u8; 12],
    len: u8,
}

impl Tag {
    fn new(name: &str) -> Self {
        let name = local(name).as_bytes();
        let len = name.len().min(12);
        let mut bytes = [0; 12];
        for (b, c) in bytes.iter_mut().zip(&name[..len]) {
            *b = c.to_ascii_lowercase();
        }
        Self { bytes, len: len as u8 }
    }

    fn as_str(&self) -> &str {
        // Built from a `str` cut at 12 bytes; a cut inside a character
        // (non-ASCII tag names don't occur in XHTML) reads as empty.
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

/// What an open element contributes to the text inside it.
#[derive(Clone, Copy)]
struct Open {
    tag: Tag,
    face: Face,
    /// The embedded font family (`Run::family`).
    family: u8,
    align: Option<TextAlign>,
    indent: Option<i16>,
    margin_left: u16,
    margin_right: u16,
    /// A block element: closing it ends the paragraph.
    block: bool,
    /// The kind of the block this element's text goes in.
    kind: BlockKind,
    /// The element's own bottom margin, owed to the next block.
    margin_bottom: u16,
    /// A list (`<ul>`, `<ol>`): items so far, and whether they're numbered.
    list: Option<(u16, bool)>,
    pre: bool,
}

const ROOT: Open = Open {
    tag: Tag { bytes: [0; 12], len: 0 },
    face: Face::Regular,
    family: 0,
    align: None,
    indent: None,
    margin_left: 0,
    margin_right: 0,
    block: true,
    kind: BlockKind::Paragraph,
    margin_bottom: 0,
    list: None,
    pre: false,
};

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" | "pre" | "section" | "article" | "header"
            | "footer" | "aside" | "figure" | "figcaption" | "dt" | "dd" | "dl" | "ol" | "ul" | "table" | "tr" | "td" | "th"
            | "caption" | "body" | "nav" | "main" | "address" | "center"
    )
}

/// One em-sixteenth of margin as sixteenths of a line, at the default 1.5
/// line height.
fn em16_to_line16(v: u16) -> u16 {
    v * 2 / 3
}

/// Parses XHTML into a `Doc`. `wanted` lists the element ids whose text
/// offsets the contents need; they land in `Doc::anchors`.
pub fn xhtml_doc(html: &str, sheet: &Sheet, wanted: &[&str]) -> Doc {
    xhtml_doc_with(html, sheet, wanted, None)
}

/// `xhtml_doc`, with a `walk` that goes along to find a place.
#[expect(clippy::too_many_lines, reason = "one pass over the tokens with shared state; splitting it is a change of its own")]
pub(super) fn xhtml_doc_with(html: &str, sheet: &Sheet, wanted: &[&str], mut walk: Option<&mut Walk>) -> Doc {
    let mut b = DocBuilder::new();
    let mut stack: Vec<Open> = Vec::with_capacity(32);
    let mut top = ROOT;
    let mut owed_space = 0u16;
    // A list item's marker waits for the item's first text, which may sit
    // in a child block (`<li><p>Apple</p></li>`).
    let mut marker: Option<text::Buf<8>> = None;
    let mut decoded = String::new();
    let mut tokens = Tokenizer::new(html);

    while let Some(t) = tokens.next() {
        match t {
            Token::Text(raw) | Token::CData(raw) => {
                let text = if matches!(t, Token::Text(_)) && raw.contains('&') {
                    decoded.clear();
                    xml::decode(raw, &mut decoded);
                    decoded.as_str()
                } else {
                    raw
                };
                if let Some(m) = &marker
                    && !text.trim().is_empty()
                {
                    b.push_raw(m.as_str());
                    marker = None;
                }
                match walk.as_deref_mut() {
                    Some(walk) => walk.text(&mut b, text, top.pre, raw),
                    None => push_text(&mut b, text, top.pre),
                }
            }
            Token::Start { name, attrs, empty } => {
                let tag = Tag::new(name);
                let tag_str = tag.as_str();
                if let Some(walk) = walk.as_deref_mut() {
                    walk.start(name, is_block(tag_str) || tag_str == "hr", empty);
                }
                if matches!(tag_str, "head" | "script" | "style" | "title") && !empty {
                    tokens.skip_element(name);
                    if let Some(walk) = walk.as_deref_mut() {
                        walk.end(name);
                    }
                    continue;
                }
                for key in ["id", "name"] {
                    if key == "name" && tag_str != "a" {
                        continue;
                    }
                    if let Some(id) = attrs.get(key) {
                        let id = xml::decoded(id);
                        if wanted.contains(&id.as_str()) {
                            b.anchor(id);
                        }
                    }
                }
                let mut decl = sheet.style(tag_str, attrs.get("class").unwrap_or(""));
                if let Some(style) = attrs.get("style") {
                    decl.merge(&sheet.decl(&xml::decoded(style)));
                }
                if decl.hidden == Some(true) {
                    if !empty {
                        tokens.skip_element(name);
                        if let Some(walk) = walk.as_deref_mut() {
                            walk.end(name);
                        }
                    }
                    continue;
                }
                match tag_str {
                    "br" => {
                        b.line_break();
                        continue;
                    }
                    "hr" => {
                        b.push_empty(BlockKind::Rule, 16);
                        continue;
                    }
                    "img" | "image" => {
                        // Inline, where it sits: a drop cap ("[T]he night")
                        // or a picture alone in its paragraph.
                        if let Some(alt) = attrs.get("alt").map(xml::decoded)
                            && !alt.trim().is_empty()
                        {
                            b.push_alt(&alt);
                        }
                        continue;
                    }
                    _ => {}
                }
                if empty {
                    continue;
                }
                let block = is_block(tag_str);
                let heading = tag_str.len() == 2 && tag_str.starts_with('h') && tag_str.as_bytes()[1].is_ascii_digit();
                let mut open = Open { tag, block, margin_bottom: 0, list: None, ..top };
                let mut face = top.face;
                if matches!(tag_str, "em" | "i" | "cite" | "var" | "dfn") {
                    face = Face::new(face.is_bold(), true);
                }
                if matches!(tag_str, "strong" | "b") || heading {
                    face = Face::new(true, face.is_italic());
                }
                if let Some(it) = decl.italic {
                    face = Face::new(face.is_bold(), it);
                }
                if let Some(bold) = decl.bold {
                    face = Face::new(bold, face.is_italic());
                }
                open.face = face;
                if let Some(family) = decl.family {
                    open.family = family;
                }
                if decl.align.is_some() {
                    open.align = decl.align;
                }
                if decl.indent.is_some() {
                    open.indent = decl.indent;
                }
                if tag_str == "blockquote" {
                    open.margin_left += 24;
                    open.margin_right += 24;
                }
                if matches!(tag_str, "ul" | "ol") {
                    open.margin_left += 24;
                    open.list = Some((0, tag_str == "ol"));
                }
                open.margin_left = open.margin_left.saturating_add(decl.margin_left.unwrap_or(0));
                open.margin_right = open.margin_right.saturating_add(decl.margin_right.unwrap_or(0));
                if block {
                    open.margin_bottom = decl.margin_bottom.unwrap_or(if heading { 16 } else { 0 });
                    open.pre |= tag_str == "pre";
                    open.kind = if heading {
                        BlockKind::Heading(tag_str.as_bytes()[1] - b'0')
                    } else if tag_str == "li" || top.kind == BlockKind::ListItem {
                        BlockKind::ListItem
                    } else {
                        BlockKind::Paragraph
                    };
                    let space = owed_space.max(decl.margin_top.unwrap_or(0));
                    owed_space = 0;
                    b.start_block(block_style(&open, open.kind, em16_to_line16(space)));
                    if tag_str == "li" {
                        let list = stack.iter_mut().rev().find_map(|o| o.list.as_mut());
                        let mut m = text::Buf::<8>::new();
                        // Fits: "65535. " is 7 bytes.
                        match list {
                            Some((n, true)) => {
                                *n = n.saturating_add(1);
                                m.write_cut(format_args!("{n}. "))
                            }
                            _ => m.write_cut(format_args!("• ")),
                        }
                        marker = Some(m);
                    }
                }
                b.set_face(open.face);
                b.set_family(open.family);
                stack.push(open);
                top = open;
            }
            Token::End { name } => {
                let tag = Tag::new(name);
                if let Some(walk) = walk.as_deref_mut() {
                    walk.end(name);
                }
                // Close up to the matching open element; ignore stray ends.
                let Some(i) = stack.iter().rposition(|o| o.tag == tag) else { continue };
                let mut ended_block = false;
                for o in stack[i..].iter().rev() {
                    if o.block {
                        ended_block = true;
                        owed_space = owed_space.max(o.margin_bottom);
                    }
                    if o.tag.as_str() == "li" {
                        marker = None;
                    }
                }
                stack.truncate(i);
                top = stack.last().copied().unwrap_or(ROOT);
                if ended_block {
                    // Text after the block, still inside its parent, continues
                    // as the parent's kind with no indent.
                    let kind = if top.kind == BlockKind::ListItem { BlockKind::ListItem } else { BlockKind::Paragraph };
                    b.start_block(block_style(&top, kind, 0));
                }
                b.set_face(top.face);
                b.set_family(top.family);
            }
        }
    }
    b.finish()
}

fn block_style(open: &Open, kind: BlockKind, space_before: u16) -> Block {
    Block {
        kind,
        align: open.align,
        margin_left: open.margin_left,
        margin_right: open.margin_right,
        indent: open.indent,
        space_before,
        ..Block::default()
    }
}

/// Text into the builder: collapsed, or line by line inside `<pre>`.
pub(super) fn push_text(b: &mut DocBuilder, text: &str, pre: bool) {
    if !pre {
        b.push_text(text);
        return;
    }
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            b.line_break();
        }
        if !line.is_empty() {
            b.push_raw(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{reader::doc::BlockKind, storage::MemStorage};

    const TINY3: &[u8] = include_bytes!("testdata/tiny3.epub");
    const TINY2: &[u8] = include_bytes!("testdata/tiny2.epub");

    fn open(bytes: &[u8]) -> (MemStorage, Epub) {
        let mut s = MemStorage::with(&[("/t.epub", bytes)]);
        let e = Epub::open(&mut s, "/t.epub").unwrap();
        (s, e)
    }

    fn texts(doc: &Doc) -> Vec<&str> {
        doc.blocks.iter().map(|b| doc.block_text(b)).collect()
    }

    #[test]
    fn reads_metadata_spine_and_nav_contents() {
        let (_, e) = open(TINY3);
        assert_eq!(e.title, "Tiếng Việt & Friends");
        assert_eq!(e.author, "Kinda Tests");
        assert_eq!(e.chapter_count(), 2);
        let toc: Vec<(&str, u8, u32)> = e.toc().iter().map(|t| (t.title.as_str(), t.level, t.chapter)).collect();
        assert_eq!(toc, [("One", 0, 0), ("One, part B", 1, 0), ("Two", 0, 1)], "the toc nav, not landmarks");
        assert_eq!(e.anchor(1), Some("part"));
        assert_eq!(e.anchor(0), None);
    }

    #[test]
    fn epub2_uses_the_ncx() {
        let (_, e) = open(TINY2);
        let toc: Vec<(&str, u8)> = e.toc().iter().map(|t| (t.title.as_str(), t.level)).collect();
        assert_eq!(toc, [("Chapter One", 0), ("Part B", 1), ("Chapter Two", 0)]);
    }

    #[test]
    fn xhtml_becomes_styled_blocks() {
        let (mut s, e) = open(TINY3);
        let doc = e.chapter(&mut s, 0).unwrap();
        assert_eq!(
            texts(&doc),
            [
                "Chapter One",
                "First & italic and bold\u{A0}text.",
                "Second paragraph,\nwith a break.",
                "A quote.",
                "• Apple",
                "• Pear",
                "1. First",
                "2. Second",
                "",
                "[A map]",
                "Part B",
                "Việt text.",
            ]
        );
        let kinds: Vec<BlockKind> = doc.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds[0], BlockKind::Heading(1));
        assert_eq!(kinds[4], BlockKind::ListItem);
        assert_eq!(kinds[8], BlockKind::Rule);
        assert_eq!(doc.blocks[9].align, Some(TextAlign::Center), "the picture's paragraph is centered by CSS");
        assert!(!doc.blocks.is_empty() && doc.has_text);
        assert_eq!(kinds[10], BlockKind::Heading(2));
        // CSS: `p { text-indent: 0 }`, `p.indent { 1.5em }`, quotes indent.
        assert_eq!(doc.blocks[1].indent, Some(0));
        assert_eq!(doc.blocks[2].indent, Some(24));
        assert!(doc.blocks[3].margin_left > 0);
        // Faces: "italic" and "bold" are their own runs.
        let faces: Vec<(&str, Face)> =
            doc.block_runs(&doc.blocks[1]).map(|(r, f, _)| (&doc.text[r.start as usize..r.end as usize], f)).collect();
        assert!(faces.contains(&("italic ", Face::Italic)), "{faces:?}");
        assert!(faces.iter().any(|&(t, f)| t.starts_with("bold") && f == Face::Bold), "{faces:?}");
        // The anchor the contents point at.
        assert_eq!(doc.anchor("part"), Some(doc.blocks[10].text.start));
    }

    #[test]
    fn the_books_language_says_whether_patterns_apply() {
        let (mut s, e) = open(FONTS);
        assert!(e.chapter(&mut s, 0).unwrap().english, "en-US");
        let (mut s, e) = open(TINY3);
        assert!(!e.chapter(&mut s, 0).unwrap().english, "no dc:language");
        for (tag, english) in [("en", true), ("EN-gb", true), ("eng", true), (" en_US ", true), ("vi", false), ("english", false), ("", false)] {
            assert_eq!(is_english(tag), english, "{tag:?}");
        }
    }

    #[test]
    fn hrefs_resolve_against_their_folder() {
        assert_eq!(resolve("OEBPS/text/", "../images/a%20b.jpg#x"), (String::from("OEBPS/images/a b.jpg"), Some(String::from("x"))));
        assert_eq!(resolve("", "chapter.xhtml"), (String::from("chapter.xhtml"), None));
        assert_eq!(resolve("a/", "./b/../c.xhtml#"), (String::from("a/c.xhtml"), None));
    }

    #[test]
    fn broken_books_fail_with_a_reason() {
        let mut s = MemStorage::with(&[("/x.epub", b"PK not really a zip, but long enough to look")]);
        assert!(matches!(Epub::open(&mut s, "/x.epub"), Err(OpenError::Format(_))));
    }

    #[test]
    fn list_items_keep_their_marker_with_child_paragraphs() {
        let doc = xhtml_doc("<ol><li><p>Apple</p></li><li><p>Pear</p><p>more</p></li></ol><ul><li>x</li></ul>", &Sheet::default(), &[]);
        assert_eq!(texts(&doc), ["1. Apple", "2. Pear", "more", "• x"]);
        assert!(doc.blocks.iter().all(|b| b.kind == BlockKind::ListItem));
    }

    #[test]
    fn images_are_inline_and_dont_count_as_text() {
        let doc = xhtml_doc(r#"<h1><img alt="Logo"/> Title</h1><p><img alt="T"/>he night</p>"#, &Sheet::default(), &[]);
        assert_eq!(texts(&doc), ["[Logo] Title", "[T]he night"]);
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading(1));
        let cover = xhtml_doc(r#"<div><img src="c.jpg" alt="Cover image"/></div>"#, &Sheet::default(), &[]);
        assert_eq!(texts(&cover), ["[Cover image]"]);
        assert!(!cover.has_text);
    }

    #[test]
    fn anchors_point_at_their_text_and_a_bom_is_dropped() {
        let doc = xhtml_doc("<div>foo<br/><h2 id=\"x\">Bar</h2><p>baz <a name=\"n\"/>qux</p></div>", &Sheet::default(), &["x", "n"]);
        assert_eq!(doc.anchor("x"), Some(doc.blocks[1].text.start));
        assert_eq!(&doc.text[doc.anchor("n").unwrap() as usize..], "qux");
        assert_eq!(utf8(b"\xEF\xBB\xBF<html/>".to_vec()), "<html/>");
    }

    const FONTS: &[u8] = include_bytes!("testdata/fonts.epub");

    #[test]
    fn embedded_fonts_load_unscrambled_and_bad_ones_are_left_out() {
        // Book Sans loads only with the key from the identifier the
        // package names, not the ISBN before it.
        let (mut s, e) = open(FONTS);
        let used: Vec<(u8, Face, &str)> = e.fonts.iter().map(|f| (f.family, f.face, f.path.as_str())).collect();
        assert_eq!(
            used,
            [
                (1, Face::Regular, "OEBPS/fonts/sans.ttf"),
                (1, Face::Bold, "OEBPS/fonts/missing-bold.ttf"),
                (2, Face::Regular, "OEBPS/fonts/adobe.ttf"),
                (3, Face::Regular, "OEBPS/fonts/broken.ttf"),
                (4, Face::Regular, "OEBPS/fonts/locked.ttf"),
            ]
        );
        // IDPF and Adobe unscramble; missing, garbage and encrypted don't
        // load. Regular faces come first.
        let loaded: Vec<(u8, Face)> = e.load_fonts(&mut s).iter().map(|f| (f.family, f.face)).collect();
        assert_eq!(loaded, [(1, Face::Regular), (2, Face::Regular)]);
        // A file over the cap isn't read.
        assert_eq!(e.load_font(&mut s, &e.fonts[0], 1000).err(), Some(FontError::Storage(crate::storage::StorageError::TooBig)));
        // Runs carry their family: body 1, the heading 2, `serif` the reader's.
        let doc = e.chapter(&mut s, 0).unwrap();
        let font_of = |text: &str| {
            let at = doc.text.find(text).unwrap() as u32;
            doc.runs.iter().rev().find(|r| r.start <= at).unwrap().family
        };
        assert_eq!((font_of("Embedded Fonts"), font_of("This paragraph is set"), font_of("names a font file")), (2, 1, 3));
        assert_eq!(font_of("asks for serif"), 0);
        assert_eq!(xhtml_doc(r#"<p style="font-family: 'Book Sans'">x</p>"#, &e.sheet, &[]).runs[0].family, 1, "style attributes too");
    }

    #[test]
    fn fonts_resolve_across_many_large_sheets() {
        // 30 sheets, 7.8 MB of CSS: one names the family, the last declares
        // it. Each sheet is read alone, twice, never all at once.
        let (mut s, e) = open(include_bytes!("testdata/sheets.epub"));
        let loaded: Vec<(u8, Face)> = e.load_fonts(&mut s).iter().map(|f| (f.family, f.face)).collect();
        assert_eq!(loaded, [(1, Face::Regular)]);
        let doc = e.chapter(&mut s, 0).unwrap();
        assert!(doc.runs.iter().any(|r| r.family == 1));
    }

    #[test]
    fn truncated_and_garbage_fonts_fail_without_panicking() {
        let font = include_bytes!("testdata/book-sans.ttf");
        for len in [0, 4, 12, 100, 1000, font.len() / 2] {
            assert!(Font::new(FontData::Owned(font[..len].into())).is_err(), "{len} bytes");
        }
        // Without its last byte it still parses (no table reads that far),
        // and must shape and draw without panicking.
        let short = Font::new(FontData::Owned(font[..font.len() - 1].into())).unwrap();
        let engine = crate::reader::engine::FontEngine::builtin();
        engine.set_book(alloc::vec![BookFace { family: 1, face: Face::Regular, font: short }]);
        let doc = xhtml_doc("<p>Hello, world</p>", &Sheet::default(), &[]);
        let mut doc = doc;
        doc.runs[0].family = 1;
        let settings = crate::reader::layout::Settings::default();
        let laid = crate::reader::layout::layout(&doc, &engine, &settings, embedded_graphics::prelude::Size::new(600, 900));
        let area = settings.area(crate::SCREEN_SIZE);
        let Ok(()) = crate::reader::layout::draw_page(&doc, &laid, 0, &engine, &settings, area, &mut crate::view::NullTarget);
        let mut garbage = font.to_vec();
        for (i, b) in garbage.iter_mut().enumerate().skip(12) {
            *b = (i * 31) as u8;
        }
        assert!(Font::new(FontData::Owned(garbage.into())).is_err());
    }

    #[test]
    fn unclosed_tags_and_stray_ends_still_read() {
        let doc = xhtml_doc("<body><p>One <i>two</p><p>three</b> four<p>five", &Sheet::default(), &[]);
        assert_eq!(texts(&doc), ["One two", "three four", "five"]);
    }
}
