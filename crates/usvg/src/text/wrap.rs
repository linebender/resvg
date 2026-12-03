// Copyright 2026 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Geometry of SVG 2 wrapping areas (`shape-inside` and `shape-subtract`).
//!
//! Shapes are flattened into polygons. A line box is a horizontal band and the space
//! available for it is the intersection of the `shape-inside` scanline intervals over
//! the whole band, minus the horizontal extent of the `shape-subtract` shapes in that band.

use tiny_skia_path::{PathSegment, Point};

use crate::WrapShapes;

/// Number of line segments used to approximate a curve.
const CURVE_STEPS: usize = 16;

type Polygon = Vec<Point>;

/// A shape as a set of closed polygons, filled using the `nonzero` rule.
type Shape = Vec<Polygon>;

pub(crate) struct WrapArea {
    inside: Vec<Shape>,
    subtract: Vec<Shape>,
    padding: f32,
    margin: f32,
    top: f32,
    bottom: f32,
}

impl WrapArea {
    pub(crate) fn new(shapes: &WrapShapes) -> Option<Self> {
        let inside: Vec<Shape> = shapes
            .inside()
            .iter()
            .map(|s| flatten(s.path()))
            .filter(|s| !s.is_empty())
            .collect();

        let subtract: Vec<Shape> = shapes
            .subtract()
            .iter()
            .map(|s| flatten(s.path()))
            .filter(|s| !s.is_empty())
            .collect();

        let mut top = f32::INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        for p in inside.iter().flatten().flatten() {
            top = top.min(p.y);
            bottom = bottom.max(p.y);
        }

        if !(top.is_finite() && bottom.is_finite() && bottom > top) {
            return None;
        }

        Some(WrapArea {
            inside,
            subtract,
            padding: shapes.padding(),
            margin: shapes.margin(),
            top,
            bottom,
        })
    }

    /// The topmost position of a line box.
    pub(crate) fn top(&self) -> f32 {
        self.top + self.padding
    }

    /// The bottommost position of a line box.
    pub(crate) fn bottom(&self) -> f32 {
        self.bottom - self.padding
    }

    /// Returns the widest horizontal interval available to a line box
    /// that spans from `top` to `bottom`.
    pub(crate) fn line_interval(&self, top: f32, bottom: f32) -> Option<(f32, f32)> {
        let p = self.padding;
        let (t, b) = (top - p, bottom + p);

        let eps = ((b - t) / 4.0).min(0.01);
        let mut ys = if b - t > 2.0 * eps {
            vec![t + eps, b - eps]
        } else {
            vec![(t + b) / 2.0]
        };

        for pt in self.inside.iter().flatten().flatten() {
            if pt.y > t && pt.y < b {
                ys.push(pt.y);
            }
        }

        let mut available: Option<Vec<(f32, f32)>> = None;
        for y in ys {
            let mut intervals = Vec::new();
            for shape in &self.inside {
                intervals.extend(shape_intervals(shape, y));
            }

            let intervals = merge(intervals);
            let intervals = match available {
                Some(prev) => intersect(&prev, &intervals),
                None => intervals,
            };

            if intervals.is_empty() {
                return None;
            }

            available = Some(intervals);
        }

        let mut available: Vec<(f32, f32)> = available?
            .into_iter()
            .map(|(l, r)| (l + p, r - p))
            .filter(|(l, r)| r > l)
            .collect();

        let m = self.margin;
        for shape in &self.subtract {
            if let Some((l, r)) = shape_extent(shape, top - m, bottom + m) {
                available = subtract(&available, (l - m, r + m));
            }
        }

        available
            .into_iter()
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
    }
}

/// Converts a path into polygons, approximating curves with line segments.
fn flatten(path: &tiny_skia_path::Path) -> Shape {
    fn finish(shape: &mut Shape, poly: &mut Polygon) {
        if poly.len() > 2 {
            shape.push(std::mem::take(poly));
        } else {
            poly.clear();
        }
    }

    let mut shape = Vec::new();
    let mut poly: Polygon = Vec::new();
    let mut last = Point::zero();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                finish(&mut shape, &mut poly);
                poly.push(p);
                last = p;
            }
            PathSegment::LineTo(p) => {
                poly.push(p);
                last = p;
            }
            PathSegment::QuadTo(p1, p) => {
                for i in 1..=CURVE_STEPS {
                    let t = i as f32 / CURVE_STEPS as f32;
                    let mt = 1.0 - t;
                    poly.push(Point::from_xy(
                        mt * mt * last.x + 2.0 * mt * t * p1.x + t * t * p.x,
                        mt * mt * last.y + 2.0 * mt * t * p1.y + t * t * p.y,
                    ));
                }
                last = p;
            }
            PathSegment::CubicTo(p1, p2, p) => {
                for i in 1..=CURVE_STEPS {
                    let t = i as f32 / CURVE_STEPS as f32;
                    let mt = 1.0 - t;
                    let (a, b, c, d) =
                        (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t);
                    poly.push(Point::from_xy(
                        a * last.x + b * p1.x + c * p2.x + d * p.x,
                        a * last.y + b * p1.y + c * p2.y + d * p.y,
                    ));
                }
                last = p;
            }
            PathSegment::Close => {
                if let Some(first) = poly.first().copied() {
                    last = first;
                }
                finish(&mut shape, &mut poly);
            }
        }
    }

    finish(&mut shape, &mut poly);
    shape
}

fn edges(shape: &Shape) -> impl Iterator<Item = (Point, Point)> + '_ {
    shape
        .iter()
        .flat_map(|poly| (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()])))
}

/// Returns the intervals of a horizontal line at `y` that are inside the shape.
fn shape_intervals(shape: &Shape, y: f32) -> Vec<(f32, f32)> {
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for (a, b) in edges(shape) {
        if a.y == b.y {
            continue;
        }

        let (lo, hi, dir) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
        if y >= lo.y && y < hi.y {
            let x = lo.x + (y - lo.y) * (hi.x - lo.x) / (hi.y - lo.y);
            crossings.push((x, dir));
        }
    }

    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut intervals = Vec::new();
    let mut winding = 0;
    let mut start = 0.0;
    for (x, dir) in crossings {
        let was_inside = winding != 0;
        winding += dir;
        let is_inside = winding != 0;
        if !was_inside && is_inside {
            start = x;
        } else if was_inside && !is_inside && x > start {
            intervals.push((start, x));
        }
    }

    intervals
}

/// Returns the horizontal extent of the part of the shape between `top` and `bottom`.
fn shape_extent(shape: &Shape, top: f32, bottom: f32) -> Option<(f32, f32)> {
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    for (a, b) in edges(shape) {
        let (lo, hi) = if a.y <= b.y { (a, b) } else { (b, a) };
        if hi.y < top || lo.y > bottom {
            continue;
        }

        let x_at = |y: f32| {
            if hi.y == lo.y {
                lo.x
            } else {
                lo.x + (y - lo.y) * (hi.x - lo.x) / (hi.y - lo.y)
            }
        };

        let x1 = if lo.y < top { x_at(top) } else { lo.x };
        let x2 = if hi.y > bottom { x_at(bottom) } else { hi.x };
        left = left.min(x1).min(x2);
        right = right.max(x1).max(x2);
    }

    if left < right {
        Some((left, right))
    } else {
        None
    }
}

fn merge(mut intervals: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::with_capacity(intervals.len());
    for (l, r) in intervals {
        match merged.last_mut() {
            Some(last) if l <= last.1 => last.1 = last.1.max(r),
            _ => merged.push((l, r)),
        }
    }

    merged
}

fn intersect(a: &[(f32, f32)], b: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut result = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let l = a[i].0.max(b[j].0);
        let r = a[i].1.min(b[j].1);
        if l < r {
            result.push((l, r));
        }

        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }

    result
}

fn subtract(intervals: &[(f32, f32)], (sl, sr): (f32, f32)) -> Vec<(f32, f32)> {
    let mut result = Vec::with_capacity(intervals.len() + 1);
    for &(l, r) in intervals {
        if sr <= l || sl >= r {
            result.push((l, r));
            continue;
        }

        if sl > l {
            result.push((l, sl));
        }

        if sr < r {
            result.push((sr, r));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Shape {
        vec![vec![
            Point::from_xy(x, y),
            Point::from_xy(x + w, y),
            Point::from_xy(x + w, y + h),
            Point::from_xy(x, y + h),
        ]]
    }

    #[test]
    fn rect_intervals() {
        let shape = rect(10.0, 10.0, 100.0, 50.0);
        assert_eq!(shape_intervals(&shape, 20.0), vec![(10.0, 110.0)]);
        assert!(shape_intervals(&shape, 5.0).is_empty());
        assert!(shape_intervals(&shape, 60.0).is_empty());
    }

    #[test]
    fn interval_ops() {
        assert_eq!(merge(vec![(5.0, 8.0), (0.0, 6.0)]), vec![(0.0, 8.0)]);
        assert_eq!(
            intersect(&[(0.0, 10.0), (20.0, 30.0)], &[(5.0, 25.0)]),
            vec![(5.0, 10.0), (20.0, 25.0)]
        );
        assert_eq!(
            subtract(&[(0.0, 100.0)], (40.0, 60.0)),
            vec![(0.0, 40.0), (60.0, 100.0)]
        );
    }

    #[test]
    fn subtract_extent() {
        let shape = rect(40.0, 0.0, 20.0, 10.0);
        assert_eq!(shape_extent(&shape, 5.0, 20.0), Some((40.0, 60.0)));
        assert_eq!(shape_extent(&shape, 15.0, 20.0), None);
    }
}
