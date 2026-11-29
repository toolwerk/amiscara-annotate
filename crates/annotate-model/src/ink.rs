//! Strokes of an ink annotation in `aa:ink` (data concept, 5.1 and 5.3).
//!
//! Every stroke is a list of whole numbers, four per point: `x`, `y` in 1/100 PDF point
//! in the coordinate system of the page (origin bottom left, without page rotation, like
//! `aa:geometry`), pressure from 0 to 1000 and time in milliseconds since the start of the
//! first stroke. The pressure is the share of the width of the stroke at that point: the line
//! is `width * pressure / 1000` wide there. The first point of a stroke stands as it is, every further one as the
//! difference to the point before. A stroke may carry the tilt of the pencil, two numbers
//! per point coded the same way: azimuth in 1/1000 rad from 0 to 6283 (counterclockwise
//! from the x axis of the PDF page) and altitude in 1/1000 rad from 0 (flat) to 1571
//! (upright). The width is one number per stroke in PDF points: the largest visible width of
//! the line with the pencil upright, for a marker and a fountain pen in the direction of
//! drawing in which the line is widest; the height of a flat tip only where it differs from
//! the width.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::annotation::{InvalidAnnotation, MAX_LINE_WIDTH};
use crate::serde_util::{whole_i64_list, whole_i64_list_not_null};

/// Most strokes of one ink annotation.
pub const MAX_INK_STROKES: usize = 1000;

/// Most points of one stroke.
pub const MAX_INK_POINTS: usize = 10_000;

/// Largest coordinate of a point in 1/100 PDF point, in either direction.
pub const MAX_INK_COORDINATE: i64 = 100_000_000;

/// Pressure of a point at full force.
pub const MAX_INK_PRESSURE: i64 = 1000;

/// Largest azimuth in 1/1000 rad (2π rounded).
pub const MAX_INK_AZIMUTH: i64 = 6283;

/// Largest altitude in 1/1000 rad (π/2 rounded), the pencil upright.
pub const MAX_INK_ALTITUDE: i64 = 1571;

/// Latest time of a point in milliseconds since the start of the first stroke, about 126
/// years.
pub const MAX_INK_TIME: i64 = 4_000_000_000_000;

/// Largest number in `points` and `tilt` in either direction, as every JSON reader reads it
/// exactly (2^53 - 1).
const MAX_INK_NUMBER: i64 = (1 << 53) - 1;

/// Numbers per point in [`InkStroke::points`].
const POINT_NUMBERS: usize = 4;

/// Numbers per point in [`InkStroke::tilt`].
const TILT_NUMBERS: usize = 2;

/// The strokes of an ink annotation in `aa:ink`. A field of its own when merging, like
/// `aa:geometry`: moving on one device and recoloring on another keeps both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ink {
    /// From 1 to [`MAX_INK_STROKES`] strokes.
    pub strokes: Vec<InkStroke>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One stroke of an ink annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InkStroke {
    /// Four numbers per point, delta coded (module documentation).
    #[serde(deserialize_with = "whole_i64_list")]
    pub points: Vec<i64>,
    /// Largest visible width of the line in the stroke in PDF points, above 0 and at most
    /// [`MAX_LINE_WIDTH`].
    pub width: f64,
    /// Height of a flat tip in PDF points, measured like the width, where it differs from it.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub height: Option<f64>,
    /// Azimuth and altitude per point, delta coded; half as many numbers as `points`.
    #[serde(
        default,
        deserialize_with = "whole_i64_list_not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub tilt: Option<Vec<i64>>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One point of a stroke with its values as they are, not as differences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InkSample {
    /// In 1/100 PDF point.
    pub x: i64,
    /// In 1/100 PDF point.
    pub y: i64,
    /// From 0 to [`MAX_INK_PRESSURE`].
    pub pressure: i64,
    /// Milliseconds since the start of the first stroke.
    pub time: i64,
    /// Azimuth and altitude in 1/1000 rad, if the stroke has a tilt.
    pub tilt: Option<(i64, i64)>,
}

fn invalid(text: impl Into<String>) -> InvalidAnnotation {
    InvalidAnnotation(text.into())
}

/// The running sums of `numbers` in groups of `width`: the values as they are.
fn undelta(numbers: &[i64], width: usize) -> Result<Vec<Vec<i64>>, InvalidAnnotation> {
    let mut sum = vec![0_i64; width];
    let mut out = Vec::with_capacity(numbers.len() / width);
    for (index, group) in numbers.chunks_exact(width).enumerate() {
        if index == 0 {
            sum.copy_from_slice(group);
        } else {
            for (total, delta) in sum.iter_mut().zip(group) {
                *total = total
                    .checked_add(*delta)
                    .ok_or_else(|| invalid("aa:ink number out of range"))?;
            }
        }
        out.push(sum.clone());
    }
    Ok(out)
}

/// The differences of `rows` to the row before; the first row as it is.
fn delta(rows: impl Iterator<Item = Vec<i64>>) -> Vec<i64> {
    let mut out = Vec::new();
    let mut before: Option<Vec<i64>> = None;
    for row in rows {
        match &before {
            None => out.extend_from_slice(&row),
            Some(last) => out.extend(row.iter().zip(last).map(|(now, then)| now - then)),
        }
        before = Some(row);
    }
    out
}

impl InkStroke {
    /// A stroke of `samples` with the visible `width` and `height` (PDF points). The tilt is
    /// written if the first sample has one; the height only where it differs from the
    /// width by more than 1/100 point.
    #[must_use]
    pub fn encode(samples: &[InkSample], width: f64, height: f64) -> Self {
        let points = delta(samples.iter().map(|s| vec![s.x, s.y, s.pressure, s.time]));
        let tilt = samples.first().and_then(|first| first.tilt).map(|_| {
            delta(samples.iter().map(|s| {
                let (azimuth, altitude) = s.tilt.unwrap_or((0, MAX_INK_ALTITUDE));
                vec![azimuth, altitude]
            }))
        });
        Self {
            points,
            width,
            height: ((height - width).abs() > 0.01).then_some(height),
            tilt,
            extra: Map::new(),
        }
    }

    /// The points with their values as they are.
    ///
    /// # Errors
    ///
    /// As [`InkStroke::validate`].
    pub fn decode(&self) -> Result<Vec<InkSample>, InvalidAnnotation> {
        let numbers = self.points.iter().chain(self.tilt.iter().flatten());
        if let Some(number) = numbers
            .copied()
            .find(|number| number.unsigned_abs() > MAX_INK_NUMBER.unsigned_abs())
        {
            return Err(invalid(format!("aa:ink number {number} beyond 2^53 - 1")));
        }
        let count = self.points.len() / POINT_NUMBERS;
        if !self.points.len().is_multiple_of(POINT_NUMBERS) || count == 0 || count > MAX_INK_POINTS
        {
            return Err(invalid(format!(
                "aa:ink stroke has {} numbers, expected 4 per point and 1 to {MAX_INK_POINTS} points",
                self.points.len()
            )));
        }
        let points = undelta(&self.points, POINT_NUMBERS)?;
        let tilt = match &self.tilt {
            None => None,
            Some(tilt) if tilt.len() == count * TILT_NUMBERS => Some(undelta(tilt, TILT_NUMBERS)?),
            Some(tilt) => {
                return Err(invalid(format!(
                    "aa:ink tilt has {} numbers, expected {}",
                    tilt.len(),
                    count * TILT_NUMBERS
                )));
            }
        };
        let mut samples = Vec::with_capacity(count);
        let mut last_time = 0;
        for (index, point) in points.iter().enumerate() {
            let &[x, y, pressure, time] = point.as_slice() else {
                return Err(invalid("aa:ink point without four numbers"));
            };
            if x.abs() > MAX_INK_COORDINATE || y.abs() > MAX_INK_COORDINATE {
                return Err(invalid(format!(
                    "aa:ink point ({x}, {y}) beyond {MAX_INK_COORDINATE}"
                )));
            }
            if !(0..=MAX_INK_PRESSURE).contains(&pressure) {
                return Err(invalid(format!(
                    "aa:ink pressure {pressure} not within 0 to {MAX_INK_PRESSURE}"
                )));
            }
            if !(0..=MAX_INK_TIME).contains(&time) || (index > 0 && time < last_time) {
                return Err(invalid(format!(
                    "aa:ink time {time} below 0, above {MAX_INK_TIME} or falling"
                )));
            }
            last_time = time;
            let tilt = match tilt.as_ref().and_then(|rows| rows.get(index)) {
                None => None,
                Some(row) => {
                    let &[azimuth, altitude] = row.as_slice() else {
                        return Err(invalid("aa:ink tilt without two numbers"));
                    };
                    if !(0..=MAX_INK_AZIMUTH).contains(&azimuth)
                        || !(0..=MAX_INK_ALTITUDE).contains(&altitude)
                    {
                        return Err(invalid(format!(
                            "aa:ink tilt ({azimuth}, {altitude}) out of range"
                        )));
                    }
                    Some((azimuth, altitude))
                }
            };
            samples.push(InkSample {
                x,
                y,
                pressure,
                time,
                tilt,
            });
        }
        Ok(samples)
    }

    /// Checks the rules the types alone do not express: four numbers per point, 1 to
    /// [`MAX_INK_POINTS`] points, values in range after adding up the differences, time
    /// not falling, tilt half as long as the points, width and height above 0 and at most
    /// [`MAX_LINE_WIDTH`].
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidAnnotation> {
        for (name, size) in [("width", Some(self.width)), ("height", self.height)] {
            if let Some(size) = size
                && !(size > 0.0 && size <= MAX_LINE_WIDTH)
            {
                return Err(invalid(format!(
                    "aa:ink {name} {size} not above 0 and at most {MAX_LINE_WIDTH}"
                )));
            }
        }
        self.decode().map(|_| ())
    }
}

impl Ink {
    /// Checks the number of strokes and every stroke ([`InkStroke::validate`]).
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidAnnotation> {
        if self.strokes.is_empty() || self.strokes.len() > MAX_INK_STROKES {
            return Err(invalid(format!(
                "aa:ink has {} strokes, expected 1 to {MAX_INK_STROKES}",
                self.strokes.len()
            )));
        }
        self.strokes.iter().try_for_each(InkStroke::validate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(x: i64, y: i64, pressure: i64, time: i64, tilt: Option<(i64, i64)>) -> InkSample {
        InkSample {
            x,
            y,
            pressure,
            time,
            tilt,
        }
    }

    #[test]
    fn points_are_delta_coded_there_and_back() {
        let samples = [
            sample(10_000, 70_000, 500, 0, Some((785, 1200))),
            sample(10_050, 69_990, 620, 8, Some((790, 1190))),
            sample(10_120, 69_950, 0, 16, Some((6283, 0))),
        ];
        let stroke = InkStroke::encode(&samples, 3.0, 3.0);
        assert_eq!(
            stroke.points,
            [10_000, 70_000, 500, 0, 50, -10, 120, 8, 70, -40, -620, 8]
        );
        assert_eq!(stroke.tilt, Some(vec![785, 1200, 5, -10, 5493, -1190]));
        assert_eq!(stroke.height, None);
        stroke.validate().expect("valid");
        assert_eq!(stroke.decode().expect("decode"), samples);
        let json = serde_json::to_string(&stroke).expect("json");
        assert_eq!(
            json,
            r#"{"points":[10000,70000,500,0,50,-10,120,8,70,-40,-620,8],"width":3.0,"tilt":[785,1200,5,-10,5493,-1190]}"#
        );
        let back: InkStroke = serde_json::from_str(&json).expect("read");
        assert_eq!(back, stroke);
    }

    #[test]
    fn whole_numbers_also_as_float_and_height_only_where_it_differs() {
        let stroke: InkStroke =
            serde_json::from_str(r#"{"points":[1.0,2,3,4.0],"width":2.5,"height":12.0}"#)
                .expect("read");
        assert_eq!(stroke.points, [1, 2, 3, 4]);
        assert_eq!(stroke.height, Some(12.0));
        let plain = InkStroke::encode(&[sample(0, 0, 0, 0, None)], 3.0, 3.005);
        assert_eq!((plain.height, plain.tilt), (None, None));
        assert!(serde_json::from_str::<InkStroke>(r#"{"points":[1.5,2,3,4],"width":1}"#).is_err());
        assert!(
            serde_json::from_str::<InkStroke>(r#"{"points":[1,2,3,4],"width":1,"tilt":null}"#)
                .is_err()
        );
    }

    #[test]
    fn broken_rules_are_found() {
        let stroke = |points: Vec<i64>, tilt: Option<Vec<i64>>, width: f64| InkStroke {
            points,
            width,
            height: None,
            tilt,
            extra: Map::new(),
        };
        let bad = [
            stroke(vec![], None, 1.0),
            stroke(vec![1, 2, 3], None, 1.0),
            stroke(vec![0, 0, 1001, 0], None, 1.0),
            stroke(vec![0, 0, 500, 0, 0, 0, -501, 0], None, 1.0),
            stroke(vec![0, 0, 0, 10, 0, 0, 0, -1], None, 1.0),
            stroke(vec![0, 0, 0, -1], None, 1.0),
            stroke(vec![MAX_INK_COORDINATE + 1, 0, 0, 0], None, 1.0),
            stroke(
                vec![0, 0, 0, 0, i64::MAX, 0, 0, 0, i64::MAX, 0, 0, 0],
                None,
                1.0,
            ),
            stroke(vec![0, 0, 0, 0], Some(vec![1]), 1.0),
            stroke(vec![0, 0, 0, 0], Some(vec![6284, 0]), 1.0),
            stroke(vec![0, 0, 0, 0], Some(vec![0, 1572]), 1.0),
            stroke(vec![0, 0, 0, 0], None, 0.0),
            stroke(vec![0, 0, 0, 0], None, MAX_LINE_WIDTH + 1.0),
            stroke(vec![0; 4 * (MAX_INK_POINTS + 1)], None, 1.0),
            stroke(vec![0, 0, 0, MAX_INK_NUMBER + 1], None, 1.0),
            stroke(vec![0, 0, 0, MAX_INK_TIME + 1], None, 1.0),
            stroke(vec![0, 0, 0, MAX_INK_TIME, 0, 0, 0, 1], None, 1.0),
        ];
        for (index, stroke) in bad.iter().enumerate() {
            assert!(stroke.validate().is_err(), "case {index}");
        }
        stroke(vec![0; 4 * MAX_INK_POINTS], None, 1.0)
            .validate()
            .expect("most points");
        let ink = |strokes: usize| Ink {
            strokes: vec![stroke(vec![0, 0, 0, 0], None, 1.0); strokes],
            extra: Map::new(),
        };
        assert!(ink(0).validate().is_err());
        assert!(ink(MAX_INK_STROKES + 1).validate().is_err());
        ink(MAX_INK_STROKES).validate().expect("most strokes");
    }
}
