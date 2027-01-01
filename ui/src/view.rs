//! The component library: one method per component of `design/build.py`, on a
//! `Frame` that lays components out top to bottom like the mockups' flex
//! column. The same code draws a screen and finds what a tap hits, so the two
//! can't disagree.

use core::convert::Infallible;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use crate::{
    SCREEN_SIZE,
    clock::DateTime,
    gfx::{
        self, INK, Icon, IconSize, PAPER, STROKE,
        text::{self, Align, Buf, Font, Paint},
    },
    nav::Action,
    power::{self, Battery},
};

// Sizes from `design/tokens.css`.
/// The safe area's inset on every side (`--inset`).
pub const INSET: i32 = 2;
/// Side margin inside the safe area (`--margin`).
pub const MARGIN: i32 = 32;
/// The safe area: 680×1212.
pub const SAFE: Rectangle = Rectangle::new(
    Point::new(INSET, INSET),
    Size::new(SCREEN_SIZE.width - 2 * INSET as u32, SCREEN_SIZE.height - 2 * INSET as u32),
);
/// Left edge of content: safe area plus margin.
pub const LEFT: i32 = INSET + MARGIN;
/// Width of content between the margins.
pub const CONTENT_WIDTH: u32 = SAFE.size.width - 2 * MARGIN as u32;
const STRIP: u32 = 48;
const HEADER: u32 = 96;
const FOOTER: u32 = 96;
const GROUP: u32 = 64;
/// Height of a preview box (`.preview`).
pub const PREVIEW: u32 = 250;
/// Control outlines and the header line (`--line`).
const LINE: u32 = 2;
/// The tap zone diagram's square, and the space above and below it
/// (`.zones` in `13-settings-controls`).
const ZONES_SIDE: u32 = 300;
const ZONES_TOP: u32 = 12;
/// Space between a touch area's edges and its label.
const ZONE_PAD: u32 = 4;
const ZONES_BOTTOM: u32 = 12;
/// Squircle radius of controls and dialogs (`--radius`).
pub const RADIUS: u32 = 12;
/// Squircle radius of covers and small cells (`--radius-s`).
pub const RADIUS_S: u32 = 6;
/// A square icon button (`.iconbtn`, the row height).
const ICON_BUTTON: u32 = 96;
/// The active tab's bar, over the light line above the labels (`.tabs-b > .on`).
const TAB_BAR: u32 = 5;
/// The - and + of a chosen number's row, the value between them, and the
/// space right of the + (`.row.step`).
const STEP_BUTTON: u32 = 88;
pub(crate) const STEP_VALUE: u32 = 120;
const STEP_RIGHT: u32 = 8;
/// From one line of a two-line value to the next (`.row.tall .value`).
const VALUE_LINE: i32 = 36;
/// Gap between a row's parts (`.row` gap).
const ROW_GAP: i32 = 24;
/// Indent per nesting level of a contents row (`.row.l1`).
const LEVEL_INDENT: i32 = 40;

/// A draw target that draws nothing, for finding what a tap hits.
pub struct NullTarget;

impl OriginDimensions for NullTarget {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for NullTarget {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, _: I) -> Result<(), Infallible> {
        Ok(())
    }
}

/// Words of `Rows`: one bit per screen row.
const ROW_WORDS: usize = SCREEN_SIZE.height.div_ceil(64) as usize;
/// The screen's size as coordinates (both fit an `i32`).
const SCREEN_W_PX: i32 = SCREEN_SIZE.width as i32;
const SCREEN_H_PX: i32 = SCREEN_SIZE.height as i32;

/// A set of screen rows: what a frame's chrome covers, or what a redraw
/// must restore.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rows([u64; ROW_WORDS]);

impl Rows {
    /// Adds rows `range`, cut to the screen.
    pub fn add(&mut self, range: core::ops::Range<i32>) {
        let end = range.end.min(SCREEN_H_PX);
        // Non-negative and below the screen height: fits usize.
        for y in range.start.max(0)..end {
            if let Some(word) = self.0.get_mut(y as usize / 64) {
                *word |= 1 << (y % 64);
            }
        }
    }

    #[must_use]
    pub fn contains(&self, y: i32) -> bool {
        usize::try_from(y).ok().and_then(|y| self.0.get(y / 64)).is_some_and(|word| word >> (y % 64) & 1 == 1)
    }

    /// The rows in `self` or in `other`.
    #[must_use]
    pub fn or(mut self, other: &Self) -> Self {
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a |= b);
        self
    }

    /// The rows in `self` but not in `other`.
    #[must_use]
    pub fn and_not(mut self, other: &Self) -> Self {
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a &= !b);
        self
    }

    /// The runs of rows in the set, top to bottom.
    pub fn runs(&self) -> impl Iterator<Item = core::ops::Range<i32>> + '_ {
        let height = SCREEN_H_PX;
        let mut y = 0;
        core::iter::from_fn(move || {
            while y < height && !self.contains(y) {
                y += 1;
            }
            let start = y;
            while y < height && self.contains(y) {
                y += 1;
            }
            (start < y).then_some(start..y)
        })
    }
}

/// A draw target that only notes the rows drawn on: a dry run that finds
/// what a screen's chrome or an overlay covers.
#[derive(Default)]
pub struct Touched(pub Rows);

impl OriginDimensions for Touched {
    fn size(&self) -> Size {
        SCREEN_SIZE
    }
}

impl DrawTarget for Touched {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
        for Pixel(p, _) in pixels {
            if (0..SCREEN_W_PX).contains(&p.x) {
                self.0.add(p.y..p.y.saturating_add(1));
            }
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, _: Gray4) -> Result<(), Infallible> {
        self.0.add(area.intersection(&self.bounding_box()).rows());
        Ok(())
    }

    fn fill_contiguous<I: IntoIterator<Item = Gray4>>(&mut self, area: &Rectangle, _: I) -> Result<(), Infallible> {
        self.fill_solid(area, PAPER)
    }
}

/// An empty state's text column (`empty`): the screen less 64 px a side.
pub const EMPTY_WIDTH: u32 = SAFE.size.width - 2 * 64;
/// The most body lines an empty state shows; more are cut.
pub const EMPTY_LINES: usize = 6;
/// Space above a list of facts, and each fact's row (`facts`).
const FACTS_TOP: u32 = 16;
const FACT_ROW: u32 = 64;

/// One pass over a screen: drawing it, or finding the action under a tap.
pub struct Frame<'t, D: DrawTarget<Color = Gray4>> {
    target: Option<&'t mut D>,
    error: Option<D::Error>,
    tap: Option<Point>,
    hit: Option<Action>,
    /// Next free row from the top.
    top: i32,
    /// First used row from the bottom.
    bottom: i32,
    /// What the strip and the reader's status bar show.
    battery: Option<Battery>,
    /// The time the strip shows, `None` while the clock is unset.
    clock: Option<DateTime>,
    /// Whether the Wi-Fi radio is on, for the strip.
    wifi: bool,
}

impl<'t, D: DrawTarget<Color = Gray4>> Frame<'t, D> {
    /// A pass that draws on `target`, starting from a white screen.
    pub fn draw(target: &'t mut D) -> Self {
        let mut frame = Self::blank(Some(target), None);
        frame.paint(|t| t.clear(PAPER));
        frame
    }

    fn blank(target: Option<&'t mut D>, tap: Option<Point>) -> Self {
        Self { target, error: None, tap, hit: None, top: SAFE.top_left.y, bottom: SAFE.top_left.y + SAFE.size.height as i32, battery: None, clock: None, wifi: false }
    }

    /// A pass that draws on `target` over what it shows (an overlay).
    pub fn over(target: &'t mut D) -> Self {
        Self::blank(Some(target), None)
    }

    /// Sets the battery the strip and the status bar show.
    pub fn with_battery(mut self, battery: Option<Battery>) -> Self {
        self.battery = battery;
        self
    }

    /// Sets the time the strip shows.
    pub fn with_clock(mut self, clock: Option<DateTime>) -> Self {
        self.clock = clock;
        self
    }

    /// Sets whether the strip shows Wi-Fi as on.
    pub fn with_wifi(mut self, on: bool) -> Self {
        self.wifi = on;
        self
    }

    pub fn clock(&self) -> Option<DateTime> {
        self.clock
    }

    pub fn battery(&self) -> Option<Battery> {
        self.battery
    }

    /// Ends a drawing pass with the first draw error, if any.
    pub fn finish(self) -> Result<(), D::Error> {
        self.error.map_or(Ok(()), Err)
    }

    /// Runs `f` on the target when drawing; does nothing when hit-testing.
    pub fn paint(&mut self, f: impl FnOnce(&mut D) -> Result<(), D::Error>) {
        if let (Some(target), None) = (self.target.as_deref_mut(), &self.error)
            && let Err(e) = f(target)
        {
            self.error = Some(e);
        }
    }

    /// Takes the next `height` rows from the top of the free space.
    pub fn take(&mut self, height: u32) -> Rectangle {
        let area = Rectangle::new(Point::new(SAFE.top_left.x, self.top), Size::new(SAFE.size.width, height));
        self.top += height as i32;
        area
    }

    /// Takes `height` rows from the bottom of the free space.
    pub fn take_bottom(&mut self, height: u32) -> Rectangle {
        self.bottom -= height as i32;
        Rectangle::new(Point::new(SAFE.top_left.x, self.bottom), Size::new(SAFE.size.width, height))
    }

    /// The free space between what's taken from the top and the bottom.
    pub fn rest(&self) -> Rectangle {
        Rectangle::new(Point::new(SAFE.top_left.x, self.top), Size::new(SAFE.size.width, (self.bottom - self.top).max(0) as u32))
    }

    /// Makes `area` do `action` when tapped. The first area that matches wins.
    pub fn tappable(&mut self, area: Rectangle, action: Action) {
        if self.hit.is_none() && self.tap.is_some_and(|p| area.contains(p)) {
            self.hit = Some(action);
        }
    }

    /// Like `tappable`, for what's drawn over a screen (a menu, a dialog):
    /// it wins over everything before it, and the last match wins.
    pub fn tappable_over(&mut self, area: Rectangle, action: Action) {
        if self.tap.is_some_and(|p| area.contains(p)) {
            self.hit = Some(action);
        }
    }

    /// Text on one line of `font`'s line height, its box's top-left corner
    /// at `at` and `width` wide. `paint` is a `Gray4` for text on the page,
    /// or `Paint::on` for text on another fill.
    pub fn text(&mut self, font: &'static Font, s: &str, at: Point, width: u32, align: Align, paint: impl Into<Paint>) {
        let (baseline, paint) = (at.y + font.baseline(), paint.into());
        self.paint(|t| font.draw_line(t, s, Point::new(at.x, baseline), width, align, paint));
    }

    /// An icon with its top-left corner at `at`. `paint` is as for `text`.
    pub fn icon(&mut self, icon: Icon, size: IconSize, at: Point, paint: impl Into<Paint>) {
        let paint = paint.into();
        self.paint(|t| gfx::icon(t, icon, size, at, paint));
    }

    /// An icon centered in `area`.
    fn icon_in(&mut self, icon: Icon, size: IconSize, area: Rectangle) {
        let side = size as u32;
        let at = area.top_left
            + Point::new(area.size.width.saturating_sub(side) as i32 / 2, area.size.height.saturating_sub(side) as i32 / 2);
        self.icon(icon, size, at, INK);
    }

    // ------------------------------------------------------------ chrome

    /// The system strip: time left; Wi-Fi and battery right (`strip`).
    /// `note` is centered, for "Preview build" on screens showing placeholders.
    pub fn strip(&mut self, time: &str, note: Option<&str>) {
        let area = self.take(STRIP);
        let font = &text::REGULAR_22;
        let top = area.top_left.y + (STRIP as i32 - font.line_height()) / 2;
        let icon_top = area.top_left.y + (STRIP as i32 - IconSize::S as i32) / 2;
        let right = LEFT + CONTENT_WIDTH as i32;
        self.text(font, time, Point::new(LEFT, top), CONTENT_WIDTH, Align::Left, INK);
        if let Some(note) = note {
            self.text(&text::BOLD_22, note, Point::new(LEFT, top), CONTENT_WIDTH, Align::Center, INK);
        }
        // No number while the gauge hasn't answered: only the icon.
        let mut percent = Buf::<8>::new();
        if let Some(b) = self.battery {
            // Fits: at most "100%".
            percent.write_cut(format_args!("{}%", b.percent));
        }
        self.text(font, percent.as_str(), Point::new(LEFT, top), CONTENT_WIDTH, Align::Right, INK);
        let gap = 16;
        let text_gap = if percent.as_str().is_empty() { 0 } else { font.width(percent.as_str()) + gap };
        let battery_x = right - text_gap - IconSize::S as i32;
        self.icon(power::icon(self.battery), IconSize::S, Point::new(battery_x, icon_top), INK);
        let wifi_icon = if self.wifi { Icon::Wifi } else { Icon::WifiOff };
        self.icon(wifi_icon, IconSize::S, Point::new(battery_x - gap - IconSize::S as i32, icon_top), INK);
    }

    /// The title bar, with a back button (`header`).
    pub fn header(&mut self, title: &str, back: bool) {
        self.header_with(title, back, None);
    }

    /// The title bar with a back button and an icon button on the right.
    pub fn header_action(&mut self, title: &str, icon: Icon, action: Action) {
        self.header_with(title, true, Some((icon, action)));
    }

    fn header_with(&mut self, title: &str, back: bool, trailing: Option<(Icon, Action)>) {
        let area = self.take(HEADER);
        let inner = HEADER - LINE;
        let y = area.top_left.y;
        let title_left = if back {
            let button = Rectangle::new(area.top_left, Size::new(ICON_BUTTON, inner));
            self.icon_in(Icon::Back, IconSize::M, button);
            self.tappable(button, Action::Back);
            SAFE.top_left.x + ICON_BUTTON as i32
        } else {
            LEFT
        };
        let mut right = LEFT + CONTENT_WIDTH as i32;
        if let Some((icon, action)) = trailing {
            let x = SAFE.top_left.x + SAFE.size.width as i32 - ICON_BUTTON as i32;
            let button = Rectangle::new(Point::new(x, y), Size::new(ICON_BUTTON, inner));
            self.icon_in(icon, IconSize::M, button);
            self.tappable(button, action);
            right = x;
        }
        let font = &text::BOLD_38;
        let width = (right - title_left).max(0) as u32;
        self.text(font, title, Point::new(title_left, y + (inner as i32 - font.line_height()) / 2), width, Align::Left, INK);
        let line = Rectangle::new(Point::new(area.top_left.x, y + inner as i32), Size::new(area.size.width, LINE));
        self.paint(|t| t.fill_solid(&line, STROKE));
    }

    /// A section heading, optionally a link with a chevron (`group`).
    pub fn group(&mut self, title: &str, go: Option<Action>) {
        let area = self.take(GROUP);
        let font = &text::BOLD_26;
        let top = area.top_left.y + GROUP as i32 - 12 - font.line_height();
        self.text(font, title, Point::new(LEFT, top), CONTENT_WIDTH, Align::Left, INK);
        if let Some(action) = go {
            let side = IconSize::S as i32;
            let at = Point::new(LEFT + CONTENT_WIDTH as i32 - side, top + (font.line_height() - side) / 2);
            self.icon(Icon::ChevronRight, IconSize::S, at, INK);
            self.tappable(area, action);
        }
    }

    /// "Page 1 of 2" with previous and next buttons, at the bottom (`pager`).
    pub fn pager(&mut self, page: u16, pages: u16) {
        let area = self.take_bottom(FOOTER);
        let font = &text::REGULAR_26;
        let mut label = Buf::<32>::new();
        // Fits: the strings are short and the numbers at most 5 digits.
        label.write_cut(format_args!("{} {} {} {}", crate::strings::PAGE, page + 1, crate::strings::OF, pages));
        let top = area.top_left.y + (FOOTER as i32 - font.line_height()) / 2;
        self.text(font, label.as_str(), Point::new(area.top_left.x, top), area.size.width, Align::Center, INK);
        let button = Size::new(ICON_BUTTON, FOOTER);
        if page > 0 {
            let prev = Rectangle::new(area.top_left, button);
            self.icon_in(Icon::Prev, IconSize::M, prev);
            self.tappable(prev, Action::PrevPage);
        }
        if page + 1 < pages {
            let next = Rectangle::new(area.top_left + Point::new((area.size.width - ICON_BUTTON) as i32, 0), button);
            self.icon_in(Icon::Next, IconSize::M, next);
            self.tappable(next, Action::NextPage);
        }
    }

    /// A settings screen's tabs, at the bottom where a list has its pager
    /// (`bottom_tabs`): the light line, and under it a label for each tab,
    /// the one at `on` bold under a black bar. Each takes taps over its full
    /// width and height.
    pub fn tabs(&mut self, labels: &[&str], on: u8) {
        let area = self.take_bottom(FOOTER);
        let y = area.top_left.y;
        let line = Rectangle::new(Point::new(LEFT, y), Size::new(CONTENT_WIDTH, LINE));
        self.paint(|t| t.fill_solid(&line, STROKE));
        // Fits: a screen has two or three tabs.
        let count = labels.len() as u32;
        for ((page, i), label) in (0u8..).zip(0u32..).zip(labels) {
            // Fits: at most the content width (616 px). Rounded this way, the
            // tabs meet with no gap whatever their number.
            let (start, end) = (i * CONTENT_WIDTH / count, (i + 1) * CONTENT_WIDTH / count);
            let tab = Rectangle::new(Point::new(LEFT + start as i32, y), Size::new(end - start, FOOTER));
            let font = if page == on { &text::BOLD_30 } else { &text::REGULAR_30 };
            if page == on {
                self.paint(|t| t.fill_solid(&Rectangle::new(tab.top_left, Size::new(tab.size.width, TAB_BAR)), INK));
            }
            let top = y + (FOOTER as i32 - font.line_height()) / 2;
            self.text(font, label, Point::new(tab.top_left.x, top), tab.size.width, Align::Center, INK);
            self.tappable(tab, Action::Tab(page));
        }
    }

    /// Home's last row: Settings left, "..." right (`homebar`).
    pub fn homebar(&mut self, settings: Action, more: Action) {
        let area = self.take_bottom(FOOTER);
        let y = area.top_left.y;
        let side = IconSize::M as i32;
        self.icon(Icon::Gear, IconSize::M, Point::new(LEFT, y + (FOOTER as i32 - side) / 2), INK);
        let font = &text::REGULAR_30;
        let label_left = LEFT + side + ROW_GAP;
        self.text(font, crate::strings::SETTINGS, Point::new(label_left, y + (FOOTER as i32 - font.line_height()) / 2), 300, Align::Left, INK);
        let button = Rectangle::new(Point::new(SAFE.top_left.x + (SAFE.size.width - ICON_BUTTON) as i32, y), Size::new(ICON_BUTTON, FOOTER));
        self.icon_in(Icon::More, IconSize::M, button);
        self.tappable(button, more);
        self.tappable(Rectangle::new(area.top_left, Size::new(area.size.width - ICON_BUTTON, FOOTER)), settings);
    }

    /// A "<" back button where home's last row has "...", so a screen that
    /// "..." opened closes from the same spot.
    pub fn corner_back(&mut self) {
        let area = self.take_bottom(FOOTER);
        let button = Rectangle::new(Point::new(SAFE.top_left.x + (SAFE.size.width - ICON_BUTTON) as i32, area.top_left.y), Size::new(ICON_BUTTON, FOOTER));
        self.icon_in(Icon::Back, IconSize::M, button);
        self.tappable(button, Action::Back);
    }

    // ------------------------------------------------------------ rows

    /// A list of rows, with a dotted divider between them (`rows`).
    pub fn rows(&mut self, rows: &[Row<'_>]) {
        for (i, row) in rows.iter().enumerate() {
            self.row(row, i + 1 < rows.len());
        }
    }

    /// One row (`row`). `divider`: a dotted line under it.
    pub fn row(&mut self, row: &Row<'_>, divider: bool) {
        let area = self.take(row.kind.height());
        let y = area.top_left.y;
        let h = row.kind.height() as i32;
        let mut left = LEFT + i32::from(row.level) * LEVEL_INDENT;
        let mut right = LEFT + CONTENT_WIDTH as i32;
        if row.current {
            // A bar at the margin marks the current entry (`.row.current`).
            let bar = Rectangle::new(Point::new(LEFT, y + 24), Size::new(8, (h - 48) as u32));
            self.paint(|t| gfx::fill_rounded(t, bar, 2, INK));
            left = left.max(LEFT + 8 + ROW_GAP);
        }
        if let Some(icon) = row.lead {
            self.icon(icon, IconSize::M, Point::new(left, y + (h - IconSize::M as i32) / 2), INK);
        }
        if row.lead.is_some() || row.lead_slot {
            left += IconSize::M as i32 + ROW_GAP;
        }
        if row.chevron {
            right -= IconSize::M as i32;
            self.icon(Icon::ChevronRight, IconSize::M, Point::new(right, y + (h - IconSize::M as i32) / 2), INK);
            right -= ROW_GAP;
        }
        if let Some(value) = row.value {
            let font = &text::REGULAR_26;
            let label_w = if row.cut_value { text::REGULAR_30.width(row.label) + ROW_GAP } else { 0 };
            let w = font.width(value).max(row.value_2.map_or(0, |v| font.width(v))).min(right - left - label_w).max(0);
            let middle = y + (h - font.line_height()) / 2;
            let top = if row.value_2.is_some() { middle - VALUE_LINE / 2 } else { middle };
            self.text(font, value, Point::new(right - w, top), w as u32, Align::Right, INK);
            if let Some(second) = row.value_2 {
                self.text(font, second, Point::new(right - w, top + VALUE_LINE), w as u32, Align::Right, INK);
            }
            right -= w + ROW_GAP;
        }
        let label = if row.current || row.bold { &text::BOLD_30 } else { &text::REGULAR_30 };
        let width = (right - left).max(0) as u32;
        match row.sub {
            None => self.text(label, row.label, Point::new(left, y + (h - label.line_height()) / 2), width, Align::Left, INK),
            Some(sub) => {
                let small = &text::REGULAR_26;
                let top = y + (h - label.line_height() - 2 - small.line_height()) / 2;
                self.text(label, row.label, Point::new(left, top), width, Align::Left, INK);
                self.text(small, sub, Point::new(left, top + label.line_height() + 2), width, Align::Left, INK);
            }
        }
        if divider {
            self.paint(|t| gfx::dotted_line(t, LEFT, y + h - 1, CONTENT_WIDTH, INK));
        }
        if let Some(action) = row.action {
            self.tappable(area, action);
        }
    }

    /// The row of a number while it's chosen: - and + around its value
    /// (`.row.step`).
    pub fn step_row(&mut self, label: &str, value: &str, [minus, plus]: [Action; 2], divider: bool) {
        let area = self.take(RowKind::Plain.height());
        let y = area.top_left.y;
        let h = RowKind::Plain.height() as i32;
        let button = Size::new(STEP_BUTTON, RowKind::Plain.height());
        let right = SAFE.top_left.x + (SAFE.size.width - STEP_RIGHT) as i32;
        let plus_x = right - STEP_BUTTON as i32;
        let value_x = plus_x - STEP_VALUE as i32;
        let minus_x = value_x - STEP_BUTTON as i32;
        let font = &text::REGULAR_30;
        // Fits: the - starts right of the margin.
        self.text(font, label, Point::new(LEFT, y + (h - font.line_height()) / 2), (minus_x - LEFT) as u32, Align::Left, INK);
        for (x, icon, action) in [(minus_x, Icon::Minus, minus), (plus_x, Icon::Plus, plus)] {
            let target = Rectangle::new(Point::new(x, y), button);
            self.icon_in(icon, IconSize::M, target);
            self.tappable(target, action);
        }
        let font = &text::REGULAR_26;
        self.text(font, value, Point::new(value_x, y + (h - font.line_height()) / 2), STEP_VALUE, Align::Center, INK);
        if divider {
            self.paint(|t| gfx::dotted_line(t, LEFT, y + h - 1, CONTENT_WIDTH, INK));
        }
    }

    /// A settings row with an in-row control: label 40%, control 60%
    /// (`setting`). Returns the row's area.
    pub fn setting(&mut self, label: &str, control: Control, divider: bool) -> Rectangle {
        let area = self.take(RowKind::Plain.height());
        let y = area.top_left.y;
        let h = RowKind::Plain.height() as i32;
        let (control_left, control_width) = Self::control_column();
        let label_width = (control_left - LEFT) as u32;
        let font = &text::REGULAR_30;
        self.text(font, label, Point::new(LEFT, y + (h - font.line_height()) / 2), label_width - 16, Align::Left, INK);
        match control {
            Control::Seg { options, on } => self.seg(options, on, control_left, control_width, y + (h - 48) / 2),
            Control::Toggle(on) => self.toggle(on, LEFT + CONTENT_WIDTH as i32, y + h / 2),
        }
        if divider {
            self.paint(|t| gfx::dotted_line(t, LEFT, y + h - 1, CONTENT_WIDTH, INK));
        }
        area
    }

    /// A settings row with a button group whose options do `actions`, in
    /// order.
    pub fn choice(&mut self, label: &str, options: &[&str], on: usize, actions: &[Action], divider: bool) {
        let row = self.setting(label, Control::Seg { options, on }, divider);
        let (left, width) = Self::control_column();
        let top = row.top_left.y + (RowKind::Plain.height() as i32 - 48) / 2;
        // Each option takes taps over the whole row height, not only its 48 px pill.
        for (cell, &action) in Self::seg_cells(options.len(), left, width, top).zip(actions) {
            self.tappable(Rectangle::new(Point::new(cell.top_left.x, row.top_left.y), Size::new(cell.size.width, row.size.height)), action);
        }
    }

    /// The control column of a settings row: left edge and width.
    fn control_column() -> (i32, u32) {
        let label_width = CONTENT_WIDTH * 2 / 5;
        (LEFT + label_width as i32, CONTENT_WIDTH - label_width)
    }

    /// The cells of a button group of `n` options.
    fn seg_cells(n: usize, left: i32, width: u32, top: i32) -> impl Iterator<Item = Rectangle> {
        assert!(n <= 3, "more than 3 options: use a Value > row");
        let column = width / 3;
        let first = 3 - n as u32;
        (0..n as u32).map(move |i| Rectangle::new(Point::new(left + ((first + i) * column) as i32, top), Size::new(column, 48)))
    }

    /// Button group: up to 3 options in 3 even columns, right-aligned (`seg`).
    fn seg(&mut self, options: &[&str], on: usize, left: i32, width: u32, top: i32) {
        for ((i, option), cell) in options.iter().enumerate().zip(Self::seg_cells(options.len(), left, width, top)) {
            let (x, column) = (cell.top_left.x, cell.size.width);
            let (fill, ink, font) = if i == on { (INK, PAPER, &text::BOLD_22) } else { (PAPER, INK, &text::REGULAR_22) };
            self.paint(|t| t.fill_solid(&cell, fill));
            self.text(font, option, Point::new(x, top + (48 - font.line_height()) / 2), column, Align::Center, ink);
            if i > 0 {
                let sep = Rectangle::new(Point::new(x, top), Size::new(LINE, 48));
                self.paint(|t| t.fill_solid(&sep, STROKE));
            }
        }
    }

    /// Toggle with its right edge at `right`, centered on `center_y` (`toggle`).
    pub fn toggle(&mut self, on: bool, right: i32, center_y: i32) {
        let size = Size::new(72, 40);
        let area = Rectangle::new(Point::new(right - size.width as i32, center_y - size.height as i32 / 2), size);
        let knob_x = if on { area.top_left.x + 72 - 2 - 4 - 28 } else { area.top_left.x + 2 + 4 };
        let knob = Rectangle::new(Point::new(knob_x, area.top_left.y + 6), Size::new(28, 28));
        let (box_fill, knob_fill) = if on { (INK, PAPER) } else { (PAPER, INK) };
        self.paint(|t| {
            gfx::outline_rounded(t, area, RADIUS, LINE, INK, box_fill)?;
            gfx::fill_rounded(t, knob, 4, knob_fill)
        });
    }

    // ------------------------------------------------------------ blocks

    /// An empty state centered in the free space: big icon, title, text (`empty`).
    pub fn empty(&mut self, icon: Icon, title: &str, body: &str) {
        let area = self.rest();
        self.empty_in(area, icon, title, body, 0);
    }

    /// `empty` centered in `area`, with `below` px kept under the text (for
    /// a button). Returns where that space starts.
    pub fn empty_in(&mut self, area: Rectangle, icon: Icon, title: &str, body: &str, below: u32) -> i32 {
        let width = EMPTY_WIDTH;
        let left = SAFE.top_left.x + 64;
        let (h2, p) = (&text::BOLD_38, &text::REGULAR_30);
        // Fits: at most 3 and `EMPTY_LINES` lines.
        let title_lines = h2.wrap(title, width as i32, 3).count() as i32;
        let body_lines = p.wrap(body, width as i32, EMPTY_LINES).count() as i32;
        let height = IconSize::Xl as i32 + 20 + title_lines * h2.line_height() + 20 + body_lines * p.line_height() + below as i32;
        let mut y = area.top_left.y + (area.size.height as i32 - height) / 2;
        self.icon(icon, IconSize::Xl, Point::new(SAFE.top_left.x + (SAFE.size.width - IconSize::Xl as u32) as i32 / 2, y), INK);
        y += IconSize::Xl as i32 + 20;
        for line in h2.wrap(title, width as i32, 3) {
            self.text(h2, line, Point::new(left, y), width, Align::Center, INK);
            y += h2.line_height();
        }
        y += 20;
        for line in p.wrap(body, width as i32, EMPTY_LINES) {
            self.text(p, line, Point::new(left, y), width, Align::Center, INK);
            y += p.line_height();
        }
        y
    }

    /// Facts as label and value rows (`kv`): the label bold on the left,
    /// the value on the right, `FACT_ROW` px each.
    pub fn facts(&mut self, facts: &[(&str, &str)]) {
        let small = &text::REGULAR_26;
        // Fits: a handful of rows.
        let kv = self.take(FACTS_TOP + facts.len() as u32 * FACT_ROW);
        let half = CONTENT_WIDTH / 2;
        let mut y = kv.top_left.y + FACTS_TOP as i32;
        for (key, value) in facts {
            let top = y + (FACT_ROW as i32 - small.line_height()) / 2;
            self.text(&text::BOLD_26, key, Point::new(LEFT, top), half, Align::Left, INK);
            self.text(small, value, Point::new(LEFT + half as i32, top), half, Align::Right, INK);
            y += FACT_ROW as i32;
        }
    }

    /// A preview box on settings screens: light outline, `PREVIEW` tall
    /// (`preview`). Returns the area inside its padding.
    pub fn preview(&mut self) -> Rectangle {
        self.preview_of(PREVIEW)
    }

    /// The touch area diagram (`.zones` in `13-settings-controls`): a
    /// square standing for the screen, each area scaled into it with its
    /// label on up to two lines, a dotted line between neighbours.
    pub fn zone_diagram<'s>(&mut self, zones: impl IntoIterator<Item = (Rectangle, &'s str)>) {
        let area = self.take(ZONES_TOP + ZONES_SIDE + ZONES_BOTTOM);
        // Fits: the side (300 px) is below the safe area's width.
        let left = SAFE.top_left.x + (SAFE.size.width - ZONES_SIDE) as i32 / 2;
        let outer = Rectangle::new(Point::new(left, area.top_left.y + ZONES_TOP as i32), Size::new(ZONES_SIDE, ZONES_SIDE));
        self.paint(|t| gfx::outline_rounded(t, outer, RADIUS, LINE, STROKE, PAPER));
        // 20 px, not the mockup's 22: "Previous" has to fit a third of the
        // 300 px square with its padding.
        let font = &text::REGULAR_20;
        for (zone, label) in zones {
            let r = scale_into(zone, outer);
            // An area that doesn't start at the box's edge has a neighbour
            // before it: the dotted divider (`--divider-v`) between them.
            if r.top_left.x > outer.top_left.x {
                self.paint(|t| gfx::dotted_vline(t, r.top_left.x, r.top_left.y, r.size.height, INK));
            }
            if r.top_left.y > outer.top_left.y {
                self.paint(|t| gfx::dotted_line(t, r.top_left.x, r.top_left.y, r.size.width, INK));
            }
            // Fits: an area is at most the 300 px square, so the width less
            // its padding and the two lines' height are small.
            let width = r.size.width.saturating_sub(2 * ZONE_PAD) as i32;
            let lines = font.wrap(label, width, 2).count() as i32;
            let mut y = r.top_left.y + (r.size.height as i32 - lines * font.line_height()) / 2;
            for line in font.wrap(label, width, 2) {
                self.text(font, line, Point::new(r.top_left.x + ZONE_PAD as i32, y), width.max(0) as u32, Align::Center, INK);
                y += font.line_height();
            }
        }
    }

    /// A preview box `height` px tall, for a screen whose rows leave less
    /// room than `preview` takes.
    pub fn preview_of(&mut self, height: u32) -> Rectangle {
        let area = self.take(16 + height + 8);
        let outer = Rectangle::new(Point::new(LEFT, area.top_left.y + 16), Size::new(CONTENT_WIDTH, height));
        self.paint(|t| gfx::outline_rounded(t, outer, RADIUS, LINE, STROKE, PAPER));
        Rectangle::new(outer.top_left + Point::new(24, 16), outer.size - Size::new(48, 32))
    }
}

/// `zone`, a part of the screen, at the same place in `into`, which stands
/// for the whole screen.
fn scale_into(zone: Rectangle, into: Rectangle) -> Rectangle {
    // The products fit i32: coordinates and sizes are below the screen's
    // 1216 px, so each product stays under 1216 * 1216.
    let sx = |v: i32| v * into.size.width as i32 / SCREEN_SIZE.width as i32;
    let sy = |v: i32| v * into.size.height as i32 / SCREEN_SIZE.height as i32;
    let end = zone.top_left + zone.size;
    let (x0, y0) = (sx(zone.top_left.x), sy(zone.top_left.y));
    let (x1, y1) = (sx(end.x), sy(end.y));
    // `max(0)` makes the casts to u32 exact: an empty zone stays empty.
    Rectangle::new(into.top_left + Point::new(x0, y0), Size::new((x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32))
}

impl Frame<'static, NullTarget> {
    /// A pass that only looks for what's under `tap`.
    pub fn hit_test(tap: Point) -> Self {
        Self::blank(None, Some(tap))
    }

    /// The action under the tap, after the screen ran its layout.
    pub fn hit(self) -> Option<Action> {
        self.hit
    }
}

/// The heights a row comes in (`row` kinds in `build.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// 96 px: one line.
    Plain,
    /// 120 px: a title and one line under it, or a value of two lines.
    Tall,
}

impl RowKind {
    const fn height(self) -> u32 {
        match self {
            RowKind::Plain => 96,
            RowKind::Tall => 120,
        }
    }
}

/// One list row: an optional icon, a label (and a line under it), an optional
/// value, and a chevron when it opens something.
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub label: &'a str,
    pub sub: Option<&'a str>,
    pub value: Option<&'a str>,
    /// A second line under `value`, in a tall row.
    pub value_2: Option<&'a str>,
    /// Cut a long value, not the label, when both don't fit.
    pub cut_value: bool,
    pub lead: Option<Icon>,
    /// Keep the lead's room even without an icon, so a list of choices
    /// lines up with its checked row.
    pub lead_slot: bool,
    pub kind: RowKind,
    pub chevron: bool,
    pub action: Option<Action>,
    /// Nesting depth (contents): each level indents `LEVEL_INDENT`.
    pub level: u8,
    /// The current entry: bold, with a bar at the margin.
    pub current: bool,
    /// A bold label (a part heading in the contents).
    pub bold: bool,
}

impl<'a> Row<'a> {
    /// A row that opens `action`, with a chevron.
    pub const fn link(label: &'a str, action: Action) -> Self {
        Self { label, sub: None, value: None, value_2: None, cut_value: false, lead: None, lead_slot: false, kind: RowKind::Plain, chevron: true, action: Some(action), level: 0, current: false, bold: false }
    }

    /// A row that does `action` in place, without a chevron.
    pub const fn act(label: &'a str, action: Action) -> Self {
        Self { chevron: false, ..Self::link(label, action) }
    }

    /// One choice of a list: a check mark if `on`, no chevron (`13-settings-key`).
    pub const fn choice(label: &'a str, action: Action, on: bool) -> Self {
        let lead = if on { Some(Icon::Check) } else { None };
        Self { lead, lead_slot: true, chevron: false, bold: on, ..Self::link(label, action) }
    }

    /// A tall row with a line under the label.
    pub const fn sub(self, sub: &'a str) -> Self {
        Self { sub: Some(sub), kind: RowKind::Tall, ..self }
    }

    /// "Value >": the current value before the chevron.
    pub const fn value(self, value: &'a str) -> Self {
        Self { value: Some(value), ..self }
    }

    /// A tall row whose value has up to two lines.
    pub const fn values(self, first: &'a str, second: Option<&'a str>) -> Self {
        Self { value_2: second, kind: RowKind::Tall, ..self.value(first) }
    }

    /// `value`, cut to the room the label leaves: for a list of any length
    /// under a short label.
    pub const fn long_value(self, value: &'a str) -> Self {
        Self { cut_value: true, ..self.value(value) }
    }

    pub const fn lead(self, icon: Icon) -> Self {
        Self { lead: Some(icon), ..self }
    }

    pub const fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    /// A contents entry: no chevron, indented by `level`, marked if current.
    pub const fn entry(self, level: u8, current: bool) -> Self {
        Self { chevron: false, level, current, ..self }
    }
}

/// The control in a `setting` row.
#[derive(Clone, Copy, Debug)]
pub enum Control<'a> {
    /// Button group; `on` is the chosen option's index.
    Seg { options: &'a [&'a str], on: usize },
    Toggle(bool),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::Layout;

    #[test]
    fn scaled_zones_tile_the_diagram() {
        let into = Rectangle::new(Point::new(192, 166), Size::new(300, 300));
        let scaled: [Rectangle; 3] = core::array::from_fn(|i| Layout::Three.zones(SCREEN_SIZE).nth(i).map_or(Rectangle::zero(), |(zone, _)| scale_into(zone, into)));
        // 684 px in thirds of 228 px: edges at 0, 100, 200 and 300 in the box.
        let edges = scaled.map(|r| (r.top_left.x - into.top_left.x, r.top_left.x - into.top_left.x + r.size.width as i32));
        assert_eq!(edges, [(0, 100), (100, 200), (200, 300)]);
        assert!(scaled.iter().all(|r| r.top_left.y == into.top_left.y && r.size.height == 300));
        // A zone of no size gives no size, not a wrapped u32.
        let empty = scale_into(Rectangle::new(Point::new(400, 600), Size::zero()), into);
        assert_eq!(empty.size, Size::zero());
        // Two areas: halves of the box.
        let mut halves = Layout::Two.zones(SCREEN_SIZE).map(|(zone, _)| scale_into(zone, into).size.width);
        assert_eq!((halves.next(), halves.next(), halves.next()), (Some(150), Some(150), None));
        // The whole screen is the whole box.
        assert_eq!(scale_into(Rectangle::new(Point::zero(), SCREEN_SIZE), into), into);
    }

    #[test]
    fn rows_combine_and_list_their_runs() {
        let mut a = Rows::default();
        a.add(-5..3);
        a.add(60..70);
        a.add(1200..2000);
        let mut b = Rows::default();
        b.add(62..64);
        let runs: alloc::vec::Vec<_> = a.and_not(&b).runs().collect();
        assert_eq!(runs, [0..3, 60..62, 64..70, 1200..1216]);
        assert_eq!(b.or(&a), a);
        assert_eq!(Rows::default().runs().count(), 0);
        assert!(a.contains(1215) && !a.contains(1216) && !a.contains(-1));
    }

    #[test]
    fn touched_notes_the_rows_drawn_on() {
        let mut t = Touched::default();
        let Ok(()) = t.fill_solid(&Rectangle::new(Point::new(10, -4), Size::new(5, 10)), INK);
        let Ok(()) = t.draw_iter([Pixel(Point::new(3, 100), INK), Pixel(Point::new(-1, 200), INK)]);
        let runs: alloc::vec::Vec<_> = t.0.runs().collect();
        assert_eq!(runs, [0..6, 100..101]);
    }

    /// The columns inked, as one flag each.
    struct Columns([bool; SCREEN_SIZE.width as usize]);
    impl OriginDimensions for Columns {
        fn size(&self) -> Size {
            SCREEN_SIZE
        }
    }
    impl DrawTarget for Columns {
        type Color = Gray4;
        type Error = Infallible;
        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
            for Pixel(p, color) in pixels {
                if color != PAPER && let Some(column) = usize::try_from(p.x).ok().and_then(|x| self.0.get_mut(x)) {
                    *column = true;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn a_long_value_leaves_the_label_whole() {
        let long = "Progress bar, Book %, Battery icon and %, Time left in chapter, Time left in book";
        assert!(text::REGULAR_26.width(long) > CONTENT_WIDTH as i32);
        let mut columns = Columns([false; SCREEN_SIZE.width as usize]);
        let mut frame = Frame::over(&mut columns);
        frame.row(&Row::link("Center", Action::Back).long_value(long), false);
        let label_end = LEFT + text::REGULAR_30.width("Center");
        let inked = |from: i32, to: i32| (from..to).any(|x| columns.0[x as usize]);
        assert!(inked(LEFT, label_end), "the label shows");
        assert!(!inked(label_end + 1, label_end + ROW_GAP - 1), "a gap follows it");
        assert!(inked(label_end + ROW_GAP, label_end + ROW_GAP + 60), "the value fills the rest");
    }

    #[test]
    fn a_plain_value_shows_whole_beside_a_long_label() {
        let title = "A chapter title much longer than a contents row has room for, and then some";
        let mut columns = Columns([false; SCREEN_SIZE.width as usize]);
        let mut frame = Frame::over(&mut columns);
        frame.row(&Row::link(title, Action::Back).entry(0, false).value("38%"), false);
        let right = LEFT + CONTENT_WIDTH as i32;
        let value_left = right - text::REGULAR_26.width("38%");
        let inked = |from: i32, to: i32| (from..to).any(|x| columns.0[x as usize]);
        assert!(!inked(value_left - ROW_GAP + 1, value_left - 1), "the label is cut before the value");
        assert!(inked(value_left, value_left + 15) && inked(right - 15, right), "all of the value shows");
    }

    #[test]
    fn pager_and_rows_tap_their_actions() {
        let mut frame = Frame::hit_test(Point::new(640, 1180));
        frame.pager(0, 2);
        assert_eq!(frame.hit(), Some(Action::NextPage));

        let mut frame = Frame::hit_test(Point::new(40, 1180));
        frame.pager(0, 2);
        assert_eq!(frame.hit(), None, "no previous page on page 1");

        let mut frame = Frame::hit_test(Point::new(300, 2 + 96 + 60));
        frame.take(96);
        frame.rows(&[Row::link("A", Action::Back), Row::link("B", Action::NextPage)]);
        assert_eq!(frame.hit(), Some(Action::Back));
    }
}
