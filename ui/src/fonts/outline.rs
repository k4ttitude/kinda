//! A glyph's outline as points and verbs, and making its strokes heavier or
//! lighter. The reader's rasterizer uses it on the device, and `build.rs`
//! when it bakes the UI's text, so both thicken strokes the same way.

use alloc::vec::Vec;

/// A contour with more points than this keeps its weight. Finding the next
/// distinct point looks at all of them at worst, so a hostile font with 65,535
/// points on one spot would hang the reader. Real contours have under 200.
const MOST_POINTS: usize = 1024;

/// An outline with more points than this keeps its weight, or many contours
/// just under `MOST_POINTS` would add up to the same.
const MOST_OUTLINE_POINTS: usize = 8192;

/// The least share of its ink a glyph keeps when its strokes are thinned: 2 px
/// stems that lose a pixel keep half, 1 px ones nearly nothing.
const LEAST_INK: f32 = 1.0 / 3.0;

/// One step of an outline. It takes 1 (move, line), 2 (quad), 3 (curve) or 0
/// (close) points.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Move,
    Line,
    Quad,
    Curve,
    Close,
}

/// Offsets every contour of the outline along its normals, so strokes grow
/// by `x` px across and `y` px up and down (shrink if negative), keeping
/// their center: FreeType's `FT_Outline_EmboldenXY` without its shift.
/// Control points move like on-curve points, as in FreeType.
///
/// Returns whether it did. Strokes about as thin as what shrinking takes off
/// would vanish, so such an outline stays as it is, and so does one of
/// countless points.
pub fn embolden(points: &mut [[f32; 2]], verbs: &[Verb], moved: &mut Vec<[f32; 2]>, x: f32, y: f32) -> bool {
    if points.len() > MOST_OUTLINE_POINTS {
        return false;
    }
    let (hx, hy) = (x / 2.0, y / 2.0);
    // Outer contours run counter-clockwise (y up) in CFF fonts and clockwise
    // in TrueType ones: the sign of the total area tells which.
    let area = signed_area(points, verbs);
    let ccw = area > 0.0;
    moved.clear();
    moved.extend_from_slice(points);
    for range in contours(verbs) {
        let start = range.start;
        let c = &points[range];
        let n = c.len();
        if n > MOST_POINTS {
            continue;
        }
        // The unit direction from point `i` to the next distinct one, and
        // the length of that step.
        let step = |i: usize, back: bool| -> Option<([f32; 2], f32)> {
            for k in 1..n {
                let j = if back { (i + n - k) % n } else { (i + k) % n };
                let (dx, dy) = if back { (c[i][0] - c[j][0], c[i][1] - c[j][1]) } else { (c[j][0] - c[i][0], c[j][1] - c[i][1]) };
                let l = libm::sqrtf(dx * dx + dy * dy);
                if l > 1e-4 {
                    return Some(([dx / l, dy / l], l));
                }
            }
            None
        };
        for i in 0..n {
            let (Some((din, lin)), Some((dout, lout))) = (step(i, true), step(i, false)) else { continue };
            // 1 + the cosine of the turn; near 0 the contour doubles back.
            let d = din[0] * dout[0] + din[1] * dout[1] + 1.0;
            if d <= 1.0 / 16.0 {
                continue;
            }
            // The outward bisector, scaled so each edge moves by half the
            // strength (the miter), but no farther than the shorter edge
            // allows; x and y apart.
            let (mut sx, mut sy) = (din[1] + dout[1], -(din[0] + dout[0]));
            let mut q = dout[0] * din[1] - dout[1] * din[0];
            if !ccw {
                sx = -sx;
                sy = -sy;
                q = -q;
            }
            let l = lin.min(lout);
            let scale = |half: f32| if half * q <= l * d { half / d } else { l / q };
            moved[start + i] = [c[i][0] + sx * scale(hx), c[i][1] + sy * scale(hy)];
        }
    }
    if (x < 0.0 || y < 0.0) && signed_area(moved, verbs) / area < LEAST_INK {
        return false;
    }
    points.copy_from_slice(moved);
    true
}

/// Twice the area the outline fills, positive if its outer contours run
/// counter-clockwise (y up). Counters run the other way and count against it.
pub fn signed_area(points: &[[f32; 2]], verbs: &[Verb]) -> f32 {
    let mut area = 0.0;
    for range in contours(verbs) {
        let c = &points[range];
        for (a, b) in c.iter().zip(c.iter().cycle().skip(1)) {
            area += a[0] * b[1] - b[0] * a[1];
        }
    }
    area
}

/// The point ranges of each contour, from the verbs.
pub fn contours(verbs: &[Verb]) -> impl Iterator<Item = core::ops::Range<usize>> + '_ {
    let mut at = 0;
    let mut start = 0;
    let mut verbs = verbs.iter().peekable();
    core::iter::from_fn(move || {
        loop {
            let verb = *verbs.next()?;
            at += match verb {
                Verb::Move | Verb::Line => 1,
                Verb::Quad => 2,
                Verb::Curve => 3,
                Verb::Close => 0,
            };
            // A contour ends at a close or before the next move.
            let ends = verb == Verb::Close || verbs.peek().is_none_or(|v| **v == Verb::Move);
            if ends {
                let range = start..at;
                start = at;
                if range.len() >= 2 {
                    return Some(range);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_grows_by_the_strength_both_ways() {
        // A 10 px square, clockwise (TrueType) and counter-clockwise (CFF).
        for ccw in [false, true] {
            let mut pts = [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]];
            if ccw {
                pts.reverse();
            }
            let mut points = pts.to_vec();
            let verbs = [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close];
            embolden(&mut points, &verbs, &mut Vec::new(), 2.0, 2.0);
            let xs: Vec<f32> = points.iter().map(|p| p[0]).collect();
            let ys: Vec<f32> = points.iter().map(|p| p[1]).collect();
            let span = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min);
            assert!((span(&xs) - 12.0).abs() < 1e-3 && (span(&ys) - 12.0).abs() < 1e-3, "ccw {ccw}: {points:?}");
            assert!((xs.iter().copied().fold(f32::MAX, f32::min) + 1.0).abs() < 1e-3, "stays centered");
        }
    }

    #[test]
    fn thinning_never_erases_a_stroke() {
        // A 1 px stem, 10 px tall, loses nothing. A 3 px one goes to 2 px.
        let verbs = [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close];
        for (width, done, left) in [(1.0, false, 1.0), (3.0, true, 2.0)] {
            let mut points = [[0.0, 0.0], [0.0, 10.0], [width, 10.0], [width, 0.0]];
            assert_eq!(embolden(&mut points, &verbs, &mut Vec::new(), -1.0, 0.0), done);
            assert!((points[2][0] - points[1][0] - left).abs() < 1e-3, "{width} px: {points:?}");
        }
    }

    #[test]
    fn a_contour_of_countless_points_keeps_its_weight() {
        // All on one spot: 4 billion steps without the limit.
        let mut points = alloc::vec![[5.0, 5.0]; 65_535];
        let mut verbs = alloc::vec![Verb::Line; 65_535];
        verbs[0] = Verb::Move;
        embolden(&mut points, &verbs, &mut Vec::new(), 1.0, 1.0);
        assert!(points.iter().all(|&p| p == [5.0, 5.0]));
        // Nor one of 63 contours that each stay under the limit.
        for (i, verb) in verbs.iter_mut().enumerate() {
            *verb = if i % 1024 == 0 { Verb::Move } else { Verb::Line };
        }
        assert!(!embolden(&mut points, &verbs, &mut Vec::new(), 1.0, 1.0));
    }

    #[test]
    fn contours_split_at_moves_and_closes() {
        let verbs = [Verb::Move, Verb::Line, Verb::Quad, Verb::Close, Verb::Move, Verb::Curve, Verb::Move, Verb::Line];
        let ranges: Vec<_> = contours(&verbs).collect();
        assert_eq!(ranges, [0..4, 4..8, 8..10]);
    }
}
