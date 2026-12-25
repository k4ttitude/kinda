//! A looked-up word: marked white on black on the page, with a panel over
//! the page that says what the dictionary has (`21-dictionary-*.html`), and
//! the screen that picks a dictionary (`13-settings-dictionary.html`).

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, foot_note, library::button, reader, strip};
use crate::{
    SCREEN_SIZE,
    dict::{
        MAX_SIMILAR,
        entry::{Face, Text},
        flow::{self, Flow, LINE},
    },
    gfx::{
        self, INK, Icon, IconSize, PAPER,
        text::{self, Align, Buf},
    },
    nav::{Action, Drive, Screen, lookup::{Body, Dictionaries, Lookup}},
    reader::Reader,
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, Row},
};

/// The panel's title row and its last row, and the line at its edge
/// (`.dh`, `.df`, `.sheet`).
const HEAD: i32 = 96;
const FOOT: i32 = 88;
const EDGE: i32 = 2;
/// What a panel takes besides its text.
pub const CHROME: i32 = HEAD + FOOT + EDGE;
/// Space under a panel's last line, if it has no last row.
const BOTTOM: i32 = 28;
const GAP: i32 = 20;
/// A similar word's row.
const WORD_ROW: i32 = 80;
/// The line over the similar words.
const WORDS_TITLE: i32 = 40;
const BUTTON: i32 = 60;
/// The progress bar's height.
const BAR: i32 = 8;
/// The most lines of a message.
const MESSAGE_LINES: usize = 4;
/// Dictionaries, and "Off", on a page of the settings screen.
pub const DICTIONARY_ROWS: usize = 7;

/// The height of a panel that offers `words` similar words.
pub fn similar_height(words: usize) -> i32 {
    // Fits: at most `MAX_SIMILAR`.
    let words = words.min(MAX_SIMILAR) as i32;
    CHROME + LINE + if words > 0 { GAP + WORDS_TITLE + words * WORD_ROW } else { 0 }
}

/// Whether a panel of `height` px has room for the line over the words.
const fn titles_words(height: i32) -> bool {
    height >= CHROME + LINE + GAP + WORDS_TITLE + WORD_ROW
}

/// How many of `words` similar words fit a panel of `height` px.
pub fn similar_rows(height: i32, words: usize) -> usize {
    let title = if titles_words(height) { WORDS_TITLE } else { 0 };
    let rows = (height - CHROME - LINE - GAP - title).max(0) / WORD_ROW;
    usize::try_from(rows).unwrap_or(0).min(words)
}

/// What a panel says that isn't about a word's meaning.
const fn message(body: &Body) -> &'static str {
    match body {
        Body::Entry { .. } | Body::Similar(_) => "",
        Body::Building { .. } => s::DICTIONARY_BUILDING,
        Body::NoDictionary => s::NO_DICTIONARY_BODY,
        Body::CardOut => s::DICTIONARY_CARD_OUT,
        Body::Failed => s::DICTIONARY_FAILED,
    }
}

/// The height of a panel with a message.
pub fn message_height(body: &Body) -> i32 {
    // Fits: at most `MESSAGE_LINES`.
    let lines = text::REGULAR_30.wrap(message(body), CONTENT_WIDTH as i32, MESSAGE_LINES).count() as i32;
    let below = match body {
        Body::NoDictionary => GAP + BUTTON,
        Body::Building { .. } => GAP + BAR,
        Body::Entry { .. } | Body::Similar(_) | Body::CardOut | Body::Failed => 0,
    };
    EDGE + HEAD + lines * LINE + below + BOTTOM
}

/// Page `page` of the panel over the reader's page.
pub fn panel<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>, page: u16) {
    reader::page_under(frame, reader, ctx);
    let Some(lookup) = ctx.lookup else { return };
    frame.paint(|t| reader.draw_marked(&lookup.marks.boxes, t));

    let (from, to) = (lookup.rows.start, lookup.rows.end);
    // `max(0)` makes the cast exact.
    let area = Rectangle::new(Point::new(0, from), Size::new(SCREEN_SIZE.width, (to - from).max(0) as u32));
    // One rounded line at the panel's edge: the box around it starts off the
    // screen on the other three sides.
    let past = Size::new(area.size.width + 2 * EDGE as u32, area.size.height + RADIUS);
    let out = Point::new(-EDGE, if lookup.above { from - RADIUS as i32 } else { from });
    frame.paint(|t| {
        t.fill_solid(&area, PAPER)?;
        let mut inside = t.clipped(&area);
        gfx::outline_rounded(&mut inside, Rectangle::new(out, past), RADIUS, EDGE as u32, INK, PAPER)
    });

    let top = if lookup.above { from } else { from + EDGE };
    head(frame, lookup, top);
    let y = top + HEAD;
    let foot = if lookup.above { to - EDGE - FOOT } else { to - FOOT };
    match &lookup.body {
        Body::Entry { text, flow, pages, .. } => {
            if let Some(shown) = pages.get(usize::from(page)) {
                entry(frame, text, flow, shown, y);
            }
            self::foot(frame, ctx, foot, page, pages.len());
        }
        Body::Similar(words) => {
            similar(frame, words, y, to - from);
            self::foot(frame, ctx, foot, 0, 1);
        }
        Body::Building { .. } | Body::NoDictionary | Body::CardOut | Body::Failed => note(frame, &lookup.body, y),
    }
    // Taps between the panel's parts do nothing; anywhere else closes it.
    frame.tappable(area, Action::Nothing);
    frame.tappable(Rectangle::new(Point::zero(), SCREEN_SIZE), Action::CloseLookup);
}

/// The word, how it sounds, and X.
fn head<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, lookup: &Lookup, top: i32) {
    // Fits, both: 684 and 96.
    let close = Rectangle::new(Point::new(SCREEN_SIZE.width as i32 - HEAD, top), Size::new(HEAD as u32, HEAD as u32));
    frame.icon(Icon::Close, IconSize::M, close.top_left + Size::new(28, 28), INK);
    frame.tappable(close, Action::CloseLookup);
    let title = if matches!(lookup.body, Body::NoDictionary) { s::NO_DICTIONARY } else { &lookup.title };
    // A word with letters the big font lacks shows whole in the other one.
    let font = if text::BOLD_38.has_all(title) { &text::BOLD_38 } else { &text::REGULAR_30 };
    let room = close.top_left.x - LEFT;
    let y = top + (HEAD - font.line_height()) / 2;
    frame.text(font, title, Point::new(LEFT, y), room as u32, Align::Left, INK);
    if let Body::Entry { text: entry, .. } = &lookup.body
        && let Some(phonetic) = &entry.phonetic
    {
        // Whole or not at all: half of a sound helps nobody.
        let (x, small) = (LEFT + font.width(title) + GAP, &text::REGULAR_30);
        if x + small.width(phonetic) <= close.top_left.x {
            let y = y + font.baseline() - small.baseline();
            frame.text(small, phonetic, Point::new(x, y), (close.top_left.x - x) as u32, Align::Left, INK);
        }
    }
}

/// One page of an entry, from row `y`.
fn entry<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, text: &Text, flow: &Flow, page: &flow::Page, mut y: i32) {
    if let Some(line) = page.heading.and_then(|i| flow.lines.get(i)) {
        line_at(frame, text, flow, line, y);
        y += line.height;
    }
    for (i, line) in flow.lines.get(page.lines.clone()).unwrap_or_default().iter().enumerate() {
        if i > 0 {
            y += line.gap;
        }
        line_at(frame, text, flow, line, y);
        y += line.height;
    }
}

fn line_at<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, text: &Text, flow: &Flow, line: &flow::Line, y: i32) {
    // Every face on the line sits on the same baseline.
    let baseline = y + flow::font(Face::Bold, line.heading).baseline_in(LINE.min(line.height));
    let mut put = |face: Face, x: i32, range: core::ops::Range<usize>| {
        let s = text.text.get(range).unwrap_or_default();
        let (font, at) = (flow::font(face, line.heading), Point::new(LEFT + x, baseline));
        frame.paint(|t| if face == Face::Italic { font.draw_leaned(t, s, at, INK) } else { font.draw(t, s, at, INK) });
    };
    let (x, marker) = &line.marker;
    if !marker.is_empty() {
        put(Face::Regular, *x, marker.clone());
    }
    for piece in flow.pieces.get(line.pieces.clone()).unwrap_or_default() {
        put(piece.face, piece.x, piece.text.clone());
    }
}

/// "Not in this dictionary", and the similar words to tap.
fn similar<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, words: &[alloc::string::String], mut y: i32, height: i32) {
    let font = &text::REGULAR_30;
    frame.text(font, s::NOT_IN_DICTIONARY, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
    if words.is_empty() {
        return;
    }
    y += LINE + GAP;
    if titles_words(height) {
        frame.text(&text::BOLD_26, s::SIMILAR_WORDS, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += WORDS_TITLE;
    }
    for ((n, i), word) in (1..).zip(0u8..).zip(words) {
        frame.text(font, word, Point::new(LEFT, y + (WORD_ROW - font.line_height()) / 2), CONTENT_WIDTH, Align::Left, INK);
        frame.tappable(Rectangle::new(Point::new(0, y), Size::new(SCREEN_SIZE.width, WORD_ROW as u32)), Action::SimilarWord(i));
        y += WORD_ROW;
        if n < words.len() {
            frame.paint(|t| gfx::dotted_line(t, LEFT, y - 1, CONTENT_WIDTH, INK));
        }
    }
}

/// A message, with the button or the bar that goes with it.
fn note<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, body: &Body, mut y: i32) {
    let font = &text::REGULAR_30;
    // Fits: 616.
    for line in font.wrap(message(body), CONTENT_WIDTH as i32, MESSAGE_LINES) {
        frame.text(font, line, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += LINE;
    }
    y += GAP;
    match body {
        Body::NoDictionary => {
            let area = Rectangle::new(Point::new(LEFT, y), Size::new(CONTENT_WIDTH, BUTTON as u32));
            button(frame, area, s::OPEN_USB_DRIVE, None, true, Action::Open(Screen::UsbDrive(Drive::Waiting)));
        }
        Body::Building { percent, .. } => {
            let width = CONTENT_WIDTH * u32::from(*percent).min(100) / 100;
            frame.paint(|t| t.fill_solid(&Rectangle::new(Point::new(LEFT, y), Size::new(width, BAR as u32)), INK));
        }
        Body::Entry { .. } | Body::Similar(_) | Body::CardOut | Body::Failed => {}
    }
}

/// The dictionary's name, and the pager if there's more than one page.
fn foot<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>, top: i32, page: u16, pages: usize) {
    let font = &text::REGULAR_26;
    let y = top + (FOOT - font.line_height()) / 2;
    let side = SCREEN_SIZE.width as i32;
    let mut room = CONTENT_WIDTH;
    if pages > 1 {
        let mut label = Buf::<16>::new();
        // Fits: at most 5 digits each.
        label.write_cut(format_args!("{} / {pages}", page + 1));
        // Fits, all: parts of the screen's width.
        let width = font.width(label.as_str()).max(72);
        let (next, prev) = (side - FOOT, side - 2 * FOOT - width);
        frame.text(font, label.as_str(), Point::new(prev + FOOT, y), width as u32, Align::Center, INK);
        let shown = [(page > 0, prev, Icon::Prev, Action::PrevPage), (usize::from(page) + 1 < pages, next, Icon::Next, Action::NextPage)];
        for (shown, x, icon, action) in shown {
            if shown {
                frame.icon(icon, IconSize::M, Point::new(x + (FOOT - 40) / 2, top + (FOOT - 40) / 2), INK);
                frame.tappable(Rectangle::new(Point::new(x, top), Size::new(FOOT as u32, FOOT as u32)), action);
            }
        }
        room = (prev - LEFT) as u32;
    }
    let name = ctx.dictionary.chosen().and_then(|i| ctx.dictionary.list.get(i)).map_or("", |d| d.name.as_str());
    frame.text(font, name, Point::new(LEFT, y), room, Align::Left, INK);
}

/// "147,000 words".
fn words(count: Option<u32>) -> Buf<32> {
    let mut out = Buf::new();
    // Fits: at most 13 characters and the word.
    match count {
        None => {}
        Some(n @ 0..1000) => out.write_cut(format_args!("{n} {}", s::WORDS)),
        Some(n @ 1000..1_000_000) => out.write_cut(format_args!("{},{:03} {}", n / 1000, n % 1000, s::WORDS)),
        Some(n) => out.write_cut(format_args!("{},{:03},{:03} {}", n / 1_000_000, n / 1000 % 1000, n % 1000, s::WORDS)),
    }
    out
}

/// How many pages the settings screen has for `dictionaries`.
pub fn dictionary_pages(dictionaries: &Dictionaries) -> u8 {
    u8::try_from((dictionaries.list.len() + 1).div_ceil(DICTIONARY_ROWS)).unwrap_or(u8::MAX)
}

/// The value of the Dictionary row in Reader defaults.
pub fn dictionary_name(dictionaries: &Dictionaries) -> &str {
    if dictionaries.is_off() {
        return s::OFF;
    }
    dictionaries.chosen().and_then(|i| dictionaries.list.get(i)).map_or(s::NO_DICTIONARIES, |d| d.name.as_str())
}

/// Picks a dictionary, or none.
pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, dictionaries: &Dictionaries, page: u8) {
    strip(frame, false);
    frame.header(s::DICTIONARY, true);
    let (chosen, pages) = (dictionaries.chosen(), dictionary_pages(dictionaries));
    let skip = usize::from(page) * DICTIONARY_ROWS;
    let count = dictionaries.list.len();
    let on_page = (count + 1).saturating_sub(skip).min(DICTIONARY_ROWS);
    for i in skip..skip + on_page {
        let divider = i + 1 < skip + on_page;
        match dictionaries.list.get(i) {
            Some(d) => {
                let words = words(d.words);
                let row = Row::choice(&d.name, Action::PickDictionary(u8::try_from(i).ok()), chosen == Some(i));
                frame.row(&row.sub(words.as_str()), divider);
            }
            None => frame.row(&Row::choice(s::OFF, Action::PickDictionary(None), dictionaries.is_off()).sub(s::DICTIONARY_OFF_SUB), divider),
        }
    }
    if pages > 1 {
        frame.pager(u16::from(page), u16::from(pages));
    }
    foot_note(frame, s::DICTIONARY_NOTE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_counts_read_well() {
        for (n, text) in [(None, ""), (Some(7), "7 words"), (Some(1000), "1,000 words"), (Some(147_306), "147,306 words"), (Some(1_002_003), "1,002,003 words"), (Some(u32::MAX), "4294,967,295 words")] {
            assert_eq!(words(n).as_str(), text);
        }
    }

    #[test]
    fn similar_words_fit_the_panel_they_ask_for() {
        for n in 0..=MAX_SIMILAR {
            assert_eq!(similar_rows(similar_height(n), n), n);
        }
        // The smallest panel (24 to 64 px text): one word at least.
        assert_eq!(similar_rows(400, 4), 1);
        assert_eq!(similar_rows(0, 4), 0);
    }

    #[test]
    fn messages_fit_the_smallest_panel() {
        for body in [Body::NoDictionary, Body::CardOut, Body::Failed, Body::Building { builder: None, percent: 0 }] {
            let lines = text::REGULAR_30.wrap(message(&body), CONTENT_WIDTH as i32, usize::MAX).count();
            assert!(lines <= MESSAGE_LINES && message_height(&body) <= 400, "{body:?}: {lines} lines");
        }
    }
}
