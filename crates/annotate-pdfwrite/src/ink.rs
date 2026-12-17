//! The image of ink: one outline per annotation, filled with the nonzero rule, so where
//! strokes and their pieces overlap the ink does not get darker, also with a see-through
//! marker.
//!
//! Every point has a tip: a pen a circle of the width of the line at that point (`width ×
//! pressure`), a marker and a fountain pen an ellipse of `width × pressure` by `height ×
//! pressure`, turned by the azimuth of the pencil. Each piece between two points is the
//! convex hull of their tips, a stroke of one point its tip. All hulls run
//! counter-clockwise, so under the nonzero rule they add up and leave no holes.

use std::f64::consts::TAU;

use crate::{EmbedPoint, EmbedStroke, InkPen};

/// Corners of the polygon that stands for a tip.
const TIP_CORNERS: usize = 16;

/// A tip smaller than this (in points) counts as its middle.
const POINT_TIP: f64 = 0.005;

/// A point no further than this from the one before (in points) and with the same tip adds
/// nothing.
const SAME_POINT: f64 = 0.01;

type Point = (f64, f64);

/// The tip of `stroke` at its point `index` as a polygon.
fn tip(stroke: &EmbedStroke, index: usize, pen: InkPen) -> Vec<Point> {
    let point = stroke.points[index];
    let pressure = if point.pressure.is_finite() {
        point.pressure.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let finite = |value: f64| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    let half_width = finite(stroke.width) * pressure / 2.0;
    let (half_height, turn) = match pen {
        InkPen::Pen => (half_width, 0.0),
        InkPen::Marker | InkPen::Fountain => (
            finite(stroke.height) * pressure / 2.0,
            if point.azimuth.is_finite() {
                point.azimuth
            } else {
                0.0
            },
        ),
    };
    if half_width.max(half_height) < POINT_TIP {
        return vec![(point.x, point.y)];
    }
    let (sin, cos) = turn.sin_cos();
    (0..TIP_CORNERS)
        .map(|corner| {
            #[allow(
                clippy::cast_precision_loss,
                reason = "a corner index below 16, exact as f64"
            )]
            let angle = TAU * corner as f64 / TIP_CORNERS as f64;
            let (u, v) = (half_width * angle.cos(), half_height * angle.sin());
            (point.x + u * cos - v * sin, point.y + u * sin + v * cos)
        })
        .collect()
}

fn cross(o: Point, a: Point, b: Point) -> f64 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

/// The convex hull of `points`, counter-clockwise (monotone chain).
fn hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut lower: Vec<Point> = Vec::with_capacity(points.len());
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Point> = Vec::with_capacity(points.len());
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The outline of the ink: one polygon per piece, each counter-clockwise; a polygon of one
/// or two corners is a stroke with no width there and paints nothing.
pub(crate) fn outline(strokes: &[EmbedStroke], pen: InkPen) -> Vec<Vec<Point>> {
    let mut polygons = Vec::new();
    for stroke in strokes {
        let mut before: Option<(EmbedPoint, Vec<Point>)> = None;
        let mut pieces = 0;
        for index in 0..stroke.points.len() {
            let point = stroke.points[index];
            if !point.x.is_finite() || !point.y.is_finite() {
                continue;
            }
            if let Some((at, _)) = &before
                && (at.x - point.x).hypot(at.y - point.y) <= SAME_POINT
                && at.pressure.to_bits() == point.pressure.to_bits()
                && at.azimuth.to_bits() == point.azimuth.to_bits()
            {
                continue;
            }
            let here = tip(stroke, index, pen);
            if let Some((_, tip_before)) = &before {
                let mut corners = tip_before.clone();
                corners.extend_from_slice(&here);
                polygons.push(hull(corners));
                pieces += 1;
            }
            before = Some((point, here));
        }
        if pieces == 0
            && let Some((_, only)) = before
        {
            polygons.push(hull(only));
        }
    }
    polygons.retain(|polygon| polygon.len() >= 3);
    polygons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f64, y: f64, pressure: f64) -> EmbedPoint {
        EmbedPoint {
            x,
            y,
            pressure,
            azimuth: 0.0,
        }
    }

    fn area(polygon: &[Point]) -> f64 {
        let mut sum = 0.0;
        for (i, a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            sum += a.0 * b.1 - b.0 * a.1;
        }
        sum / 2.0
    }

    #[test]
    fn every_piece_runs_counter_clockwise() {
        let stroke = EmbedStroke {
            points: vec![
                point(10.0, 10.0, 1.0),
                point(30.0, 12.0, 0.5),
                point(20.0, 40.0, 0.8),
                point(5.0, 5.0, 1.0),
            ],
            width: 4.0,
            height: 4.0,
        };
        for pen in [InkPen::Pen, InkPen::Marker, InkPen::Fountain] {
            let polygons = outline(std::slice::from_ref(&stroke), pen);
            assert_eq!(polygons.len(), 3);
            assert!(polygons.iter().all(|polygon| area(polygon) > 0.0));
        }
    }

    #[test]
    fn the_pen_is_as_wide_as_the_line_at_each_point() {
        let stroke = EmbedStroke {
            points: vec![point(0.0, 0.0, 1.0), point(100.0, 0.0, 0.5)],
            width: 4.0,
            height: 4.0,
        };
        let polygons = outline(&[stroke], InkPen::Pen);
        let ys = |x: f64| -> f64 {
            polygons[0]
                .iter()
                .filter(|p| (p.0 - x).abs() < 1e-9)
                .map(|p| p.1.abs())
                .fold(0.0, f64::max)
        };
        assert!((ys(0.0) - 2.0).abs() < 1e-9);
        assert!((ys(100.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_marker_tip_turns_with_the_azimuth() {
        let flat = |azimuth| EmbedStroke {
            points: vec![EmbedPoint {
                x: 0.0,
                y: 0.0,
                pressure: 1.0,
                azimuth,
            }],
            width: 10.0,
            height: 2.0,
        };
        let extent = |polygons: &[Vec<Point>]| {
            let xs = polygons[0].iter().map(|p| p.0.abs()).fold(0.0, f64::max);
            let ys = polygons[0].iter().map(|p| p.1.abs()).fold(0.0, f64::max);
            (xs, ys)
        };
        let (x, y) = extent(&outline(&[flat(0.0)], InkPen::Marker));
        assert!((x - 5.0).abs() < 1e-9 && (y - 1.0).abs() < 0.01);
        let (x, y) = extent(&outline(
            &[flat(std::f64::consts::FRAC_PI_2)],
            InkPen::Marker,
        ));
        assert!((x - 1.0).abs() < 0.01 && (y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_stroke_of_one_point_is_its_tip_and_no_width_paints_nothing() {
        let dot = EmbedStroke {
            points: vec![point(5.0, 5.0, 1.0), point(5.0, 5.0, 1.0)],
            width: 2.0,
            height: 2.0,
        };
        assert_eq!(outline(&[dot], InkPen::Pen).len(), 1);
        let nothing = EmbedStroke {
            points: vec![point(5.0, 5.0, 0.0), point(6.0, 5.0, 0.0)],
            width: 2.0,
            height: 2.0,
        };
        assert!(outline(&[nothing], InkPen::Pen).is_empty());
    }
}
