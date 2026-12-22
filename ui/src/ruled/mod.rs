//! Ruled Lines (M10): a line under each text line of the page, like ruled
//! notebook paper, following `Settings` (in `io.rs`): solid, dashed or
//! dotted; 1 to 3 px thick; black or a gray; and optionally continuing below
//! the last text line down to the bottom of the text area.
//!
//! Where a rule goes and what the dash patterns are is in `io.rs`; what the
//! drawing has to do is in `tests.rs`.

mod io;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod tests;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

pub use io::*;

/// Draws the rules for `lines` (top to bottom) on `target`. `area` is the
/// page's text area. A text line's rule spans that line's box; with
/// `settings.to_bottom`, rules continue below the last line at its line
/// height, spanning the area's width. No rule is drawn that wouldn't fit
/// inside the area.
///
/// # Errors
///
/// When `target` fails to draw.
pub fn draw<D>(lines: impl Iterator<Item = LineBox>, settings: &Settings, area: Rectangle, target: &mut D) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    let rule = Rule::new(settings);
    let (left, top) = (area.top_left.x, area.top_left.y);
    let right = left.saturating_add_unsigned(area.size.width);
    let bottom = top.saturating_add_unsigned(area.size.height);
    let fits = |y: i32| y >= top && y.saturating_add(rule.thickness) <= bottom;

    let mut last = None;
    for line in lines {
        let y = line.baseline.saturating_add(GAP);
        if fits(y) {
            rule.draw(line.left, line.right, y, target)?;
        }
        last = Some((y, line.height));
    }
    // A line without a height would never get to the bottom.
    let Some((last_y, height)) = last.filter(|&(_, height)| settings.to_bottom && height > 0) else { return Ok(()) };
    let below = core::iter::successors(last_y.checked_add(height), |y| y.checked_add(height));
    for y in below.take_while(|&y| fits(y)) {
        rule.draw(left, right, y, target)?;
    }
    Ok(())
}

/// Draws a page's text with `text` and its rules, if they are on, in the
/// order that keeps both whole. Text pixels replace what's under them, so a
/// letter's gray edge would cut into a black rule: black rules go on top,
/// where they can't hide black letters. Gray rules would, so they go under;
/// a letter's faint edge then shows as a small notch in a dark gray rule.
/// Keeping the darker of the two would need a target that reads back.
///
/// # Errors
///
/// When `target` or `text` fails to draw.
pub fn draw_with_text<D>(
    lines: impl Iterator<Item = LineBox>,
    settings: &Settings,
    area: Rectangle,
    target: &mut D,
    text: impl FnOnce(&mut D) -> Result<(), D::Error>,
) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    if !settings.on {
        return text(target);
    }
    match settings.darkness {
        Darkness::Black => {
            text(target)?;
            draw(lines, settings, area, target)
        }
        Darkness::Gray(_) => {
            draw(lines, settings, area, target)?;
            text(target)
        }
    }
}

/// How one rule is drawn, worked out once for the page.
struct Rule {
    /// In px, 1 to 3.
    thickness: i32,
    color: Gray4,
    /// Pixels drawn, then the step to the next mark. `None`: one solid run.
    pattern: Option<(i32, usize)>,
}

impl Rule {
    fn new(settings: &Settings) -> Self {
        let thickness = settings.thickness.clamp(MIN_THICKNESS, MAX_THICKNESS);
        let px = i32::from(thickness);
        let pattern = match settings.style {
            Style::Solid => None,
            Style::Dashed => Some((DASH_ON, DASH_STEP)),
            // A dot, then a gap of `DOT_GAP_FACTOR` dots.
            Style::Dotted => Some((px, usize::from(thickness) * DOT_STEP_FACTOR)),
        };
        Self { thickness: px, color: settings.darkness.color(), pattern }
    }

    /// The rule from column `left` to `right - 1`, its top row at `y`.
    fn draw<D: DrawTarget<Color = Gray4>>(&self, left: i32, right: i32, y: i32, target: &mut D) -> Result<(), D::Error> {
        let mut mark = |from: i32, to: i32| {
            target.fill_solid(&Rectangle::with_corners(Point::new(from, y), Point::new(to - 1, y + self.thickness - 1)), self.color)
        };
        match self.pattern {
            // `with_corners` would turn an empty line box inside out.
            None if left < right => mark(left, right),
            None => Ok(()),
            Some((on, step)) => (left..right).step_by(step).try_for_each(|x| mark(x, x.saturating_add(on).min(right))),
        }
    }
}
