// Copyright 2021 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Error, Stream};
use alloc::vec::Vec;
use kurbo::{Arc, Point, SvgArc, Vec2};

/// Representation of a path segment.
///
/// If you want to change the segment type (for example `MoveTo` to `LineTo`)
/// you should create a new segment.
/// But you still can change points or make segment relative or absolute.
#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PathSegment {
    MoveTo {
        abs: bool,
        x: f64,
        y: f64,
    },
    LineTo {
        abs: bool,
        x: f64,
        y: f64,
    },
    HorizontalLineTo {
        abs: bool,
        x: f64,
    },
    VerticalLineTo {
        abs: bool,
        y: f64,
    },
    CurveTo {
        abs: bool,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x: f64,
        y: f64,
    },
    SmoothCurveTo {
        abs: bool,
        x2: f64,
        y2: f64,
        x: f64,
        y: f64,
    },
    Quadratic {
        abs: bool,
        x1: f64,
        y1: f64,
        x: f64,
        y: f64,
    },
    SmoothQuadratic {
        abs: bool,
        x: f64,
        y: f64,
    },
    EllipticalArc {
        abs: bool,
        rx: f64,
        ry: f64,
        x_axis_rotation: f64,
        large_arc: bool,
        sweep: bool,
        x: f64,
        y: f64,
    },
    ClosePath {
        abs: bool,
    },
}

impl PathSegment {
    /// Returns `true` if the segment is absolute.
    ///
    /// # Examples
    ///
    /// ```
    /// use svgtypes::{PathParser, PathSegment};
    ///
    /// let mut segments = Vec::new();
    /// for segment in PathParser::from("M10-20l30.1.5.1-20z") {
    ///     segments.push(segment.unwrap());
    /// }
    ///
    /// assert_eq!(segments[0].is_abs(), true);
    /// assert_eq!(segments[1].is_abs(), false);
    /// assert_eq!(segments[2].is_abs(), false);
    /// assert_eq!(segments[3].is_abs(), false);
    /// ```
    ///
    pub fn is_abs(&self) -> bool {
        match *self {
            Self::MoveTo { abs, .. } => abs,
            Self::LineTo { abs, .. } => abs,
            Self::HorizontalLineTo { abs, .. } => abs,
            Self::VerticalLineTo { abs, .. } => abs,
            Self::CurveTo { abs, .. } => abs,
            Self::SmoothCurveTo { abs, .. } => abs,
            Self::Quadratic { abs, .. } => abs,
            Self::SmoothQuadratic { abs, .. } => abs,
            Self::EllipticalArc { abs, .. } => abs,
            Self::ClosePath { abs } => abs,
        }
    }

    /// Returns the segment letter.
    ///
    /// # Examples
    ///
    /// ```
    /// use svgtypes::{PathParser, PathSegment};
    ///
    /// let mut segments = Vec::new();
    /// for segment in PathParser::from("M10-20l30.1.5.1-20z") {
    ///     segments.push(segment.unwrap());
    /// }
    ///
    /// assert_eq!(segments[0].command(), b'M');
    /// assert_eq!(segments[1].command(), b'l');
    /// assert_eq!(segments[2].command(), b'l');
    /// assert_eq!(segments[3].command(), b'z');
    /// ```
    ///
    pub fn command(&self) -> u8 {
        match self.is_abs() {
            true => match *self {
                Self::MoveTo { .. } => b'M',
                Self::LineTo { .. } => b'L',
                Self::HorizontalLineTo { .. } => b'H',
                Self::VerticalLineTo { .. } => b'V',
                Self::CurveTo { .. } => b'C',
                Self::SmoothCurveTo { .. } => b'S',
                Self::Quadratic { .. } => b'Q',
                Self::SmoothQuadratic { .. } => b'T',
                Self::EllipticalArc { .. } => b'A',
                Self::ClosePath { .. } => b'Z',
            },
            false => match *self {
                Self::MoveTo { .. } => b'm',
                Self::LineTo { .. } => b'l',
                Self::HorizontalLineTo { .. } => b'h',
                Self::VerticalLineTo { .. } => b'v',
                Self::CurveTo { .. } => b'c',
                Self::SmoothCurveTo { .. } => b's',
                Self::Quadratic { .. } => b'q',
                Self::SmoothQuadratic { .. } => b't',
                Self::EllipticalArc { .. } => b'a',
                Self::ClosePath { .. } => b'z',
            },
        }
    }
}

/// A pull-based [path data] parser.
///
/// # Errors
///
/// - Most of the `Error` types can occur.
///
/// # Notes
///
/// The library does not support implicit commands, so they will be converted to an explicit one.
/// It mostly affects an implicit `MoveTo`, which will be converted, according to the spec,
/// into an explicit `LineTo`.
///
/// Example: `M 10 20 30 40 50 60` -> `M 10 20 L 30 40 L 50 60`
///
/// # Examples
///
/// ```
/// use svgtypes::{PathParser, PathSegment};
///
/// let mut segments = Vec::new();
/// for segment in PathParser::from("M10-20l30.1.5.1-20z") {
///     segments.push(segment.unwrap());
/// }
///
/// assert_eq!(segments, &[
///     PathSegment::MoveTo { abs: true, x: 10.0, y: -20.0 },
///     PathSegment::LineTo { abs: false, x: 30.1, y: 0.5 },
///     PathSegment::LineTo { abs: false, x: 0.1, y: -20.0 },
///     PathSegment::ClosePath { abs: false },
/// ]);
/// ```
///
/// [path data]: https://www.w3.org/TR/SVG2/paths.html#PathData
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PathParser<'a> {
    stream: Stream<'a>,
    prev_cmd: Option<u8>,
}

impl<'a> From<&'a str> for PathParser<'a> {
    #[inline]
    fn from(v: &'a str) -> Self {
        PathParser {
            stream: Stream::from(v),
            prev_cmd: None,
        }
    }
}

impl Iterator for PathParser<'_> {
    type Item = Result<PathSegment, Error>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.stream.skip_spaces();

        if self.stream.at_end() {
            return None;
        }

        let res = self.parse_segment();

        if res.is_err() {
            self.stream.jump_to_end();
        }

        Some(res)
    }
}

impl PathParser<'_> {
    fn parse_segment(&mut self) -> Result<PathSegment, Error> {
        let s = &mut self.stream;
        let pos = s.pos();
        let c = s.peek().ok_or(Error::UnexpectedEnd)?;

        let cmd = match self.prev_cmd {
            None if !matches!(c, b'M' | b'm') => return Err(Error::UnexpectedData(pos)),
            // Coordinates after the first pair of a moveto are implicit lineto commands.
            Some(b'M') if s.is_number_start() => b'L',
            Some(b'm') if s.is_number_start() => b'l',
            Some(cmd) if s.is_number_start() && !matches!(cmd, b'Z' | b'z') => cmd,
            _ => {
                s.advance(1);
                c
            }
        };

        let abs = cmd.is_ascii_uppercase();
        let segment = match cmd.to_ascii_lowercase() {
            b'm' => PathSegment::MoveTo {
                abs,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b'l' => PathSegment::LineTo {
                abs,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b'h' => PathSegment::HorizontalLineTo {
                abs,
                x: s.parse_list_number()?,
            },
            b'v' => PathSegment::VerticalLineTo {
                abs,
                y: s.parse_list_number()?,
            },
            b'c' => PathSegment::CurveTo {
                abs,
                x1: s.parse_list_number()?,
                y1: s.parse_list_number()?,
                x2: s.parse_list_number()?,
                y2: s.parse_list_number()?,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b's' => PathSegment::SmoothCurveTo {
                abs,
                x2: s.parse_list_number()?,
                y2: s.parse_list_number()?,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b'q' => PathSegment::Quadratic {
                abs,
                x1: s.parse_list_number()?,
                y1: s.parse_list_number()?,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b't' => PathSegment::SmoothQuadratic {
                abs,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b'a' => PathSegment::EllipticalArc {
                abs,
                rx: s.parse_list_number()?,
                ry: s.parse_list_number()?,
                x_axis_rotation: s.parse_list_number()?,
                large_arc: parse_flag(s)?,
                sweep: parse_flag(s)?,
                x: s.parse_list_number()?,
                y: s.parse_list_number()?,
            },
            b'z' => PathSegment::ClosePath { abs },
            _ => return Err(Error::UnexpectedData(pos)),
        };

        self.prev_cmd = Some(cmd);

        Ok(segment)
    }
}

// By the SVG spec 'large-arc' and 'sweep' must contain only one char
// and can be written without any separators, e.g.: 10 20 30 01 10 20.
fn parse_flag(s: &mut Stream<'_>) -> Result<bool, Error> {
    s.skip_spaces();

    let flag = match s.peek() {
        Some(b'0') => false,
        Some(b'1') => true,
        Some(_) => return Err(Error::UnexpectedData(s.pos())),
        None => return Err(Error::UnexpectedEnd),
    };
    s.advance(1);
    s.skip_separator();

    Ok(flag)
}

#[rustfmt::skip]
#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! test {
        ($name:ident, $text:expr, $( $seg:expr ),*) => (
            #[test]
            fn $name() {
                let mut s = PathParser::from($text);
                $(
                    assert_eq!(s.next().unwrap().unwrap(), $seg);
                )*

                if let Some(res) = s.next() {
                    assert!(res.is_err());
                }
            }
        )
    }

    test!(null, "", );
    test!(not_a_path, "q", );
    test!(not_a_move_to, "L 20 30", );
    test!(stop_on_err_1, "M 10 20 L 30 40 L 50",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 }
    );

    test!(move_to_1, "M 10 20", PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 });
    test!(move_to_2, "m 10 20", PathSegment::MoveTo { abs: false, x: 10.0, y: 20.0 });
    test!(move_to_3, "M 10 20 30 40 50 60",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::LineTo { abs: true, x: 50.0, y: 60.0 }
    );
    test!(move_to_4, "M 10 20 30 40 50 60 M 70 80 90 100 110 120",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::LineTo { abs: true, x: 50.0, y: 60.0 },
        PathSegment::MoveTo { abs: true, x: 70.0, y: 80.0 },
        PathSegment::LineTo { abs: true, x: 90.0, y: 100.0 },
        PathSegment::LineTo { abs: true, x: 110.0, y: 120.0 }
    );

    test!(arc_to_1, "M 10 20 A 5 5 30 1 1 20 20",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::EllipticalArc {
            abs: true,
            rx: 5.0, ry: 5.0,
            x_axis_rotation: 30.0,
            large_arc: true, sweep: true,
            x: 20.0, y: 20.0
        }
    );

    test!(arc_to_2, "M 10 20 a 5 5 30 0 0 20 20",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::EllipticalArc {
            abs: false,
            rx: 5.0, ry: 5.0,
            x_axis_rotation: 30.0,
            large_arc: false, sweep: false,
            x: 20.0, y: 20.0
        }
    );

    test!(arc_to_10, "M10-20A5.5.3-4 010-.1",
        PathSegment::MoveTo { abs: true, x: 10.0, y: -20.0 },
        PathSegment::EllipticalArc {
            abs: true,
            rx: 5.5, ry: 0.3,
            x_axis_rotation: -4.0,
            large_arc: false, sweep: true,
            x: 0.0, y: -0.1
        }
    );

    test!(arc_to_flags_with_separators, "M 10 20 A 5 5 30 1 , 0 , 20 20",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::EllipticalArc {
            abs: true,
            rx: 5.0, ry: 5.0,
            x_axis_rotation: 30.0,
            large_arc: true, sweep: false,
            x: 20.0, y: 20.0
        }
    );

    test!(separator_1, "M 10 20 L 5 15 C 10 20 30 40 50 60",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: true,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    test!(separator_2, "M 10, 20 L 5, 15 C 10, 20 30, 40 50, 60",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: true,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    test!(separator_3, "M 10,20 L 5,15 C 10,20 30,40 50,60",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: true,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    test!(separator_4, "M10, 20 L5, 15 C10, 20 30 40 50 60",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: true,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    test!(separator_5, "M10 20V30H40V50H60Z",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::VerticalLineTo { abs: true, y: 30.0 },
        PathSegment::HorizontalLineTo { abs: true, x: 40.0 },
        PathSegment::VerticalLineTo { abs: true, y: 50.0 },
        PathSegment::HorizontalLineTo { abs: true, x: 60.0 },
        PathSegment::ClosePath { abs: true }
    );

    test!(all_segments_1, "M 10 20 L 30 40 H 50 V 60 C 70 80 90 100 110 120 S 130 140 150 160
        Q 170 180 190 200 T 210 220 A 50 50 30 1 1 230 240 Z",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::HorizontalLineTo { abs: true, x: 50.0 },
        PathSegment::VerticalLineTo { abs: true, y: 60.0 },
        PathSegment::CurveTo {
            abs: true,
            x1:  70.0, y1:  80.0,
            x2:  90.0, y2: 100.0,
            x:  110.0, y:  120.0,
        },
        PathSegment::SmoothCurveTo {
            abs: true,
            x2: 130.0, y2: 140.0,
            x:  150.0, y:  160.0,
        },
        PathSegment::Quadratic {
            abs: true,
            x1: 170.0, y1: 180.0,
            x:  190.0, y:  200.0,
        },
        PathSegment::SmoothQuadratic { abs: true, x: 210.0, y: 220.0 },
        PathSegment::EllipticalArc {
            abs: true,
            rx: 50.0, ry: 50.0,
            x_axis_rotation: 30.0,
            large_arc: true, sweep: true,
            x: 230.0, y: 240.0
        },
        PathSegment::ClosePath { abs: true }
    );

    test!(all_segments_2, "m 10 20 l 30 40 h 50 v 60 c 70 80 90 100 110 120 s 130 140 150 160
        q 170 180 190 200 t 210 220 a 50 50 30 1 1 230 240 z",
        PathSegment::MoveTo { abs: false, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: false, x: 30.0, y: 40.0 },
        PathSegment::HorizontalLineTo { abs: false, x: 50.0 },
        PathSegment::VerticalLineTo { abs: false, y: 60.0 },
        PathSegment::CurveTo {
            abs: false,
            x1:  70.0, y1:  80.0,
            x2:  90.0, y2: 100.0,
            x:  110.0, y:  120.0,
        },
        PathSegment::SmoothCurveTo {
            abs: false,
            x2: 130.0, y2: 140.0,
            x:  150.0, y:  160.0,
        },
        PathSegment::Quadratic {
            abs: false,
            x1: 170.0, y1: 180.0,
            x:  190.0, y:  200.0,
        },
        PathSegment::SmoothQuadratic { abs: false, x: 210.0, y: 220.0 },
        PathSegment::EllipticalArc {
            abs: false,
            rx: 50.0, ry: 50.0,
            x_axis_rotation: 30.0,
            large_arc: true, sweep: true,
            x: 230.0, y: 240.0
        },
        PathSegment::ClosePath { abs: false }
    );

    test!(close_path_1, "M10 20 L 30 40 ZM 100 200 L 300 400",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: true },
        PathSegment::MoveTo { abs: true, x: 100.0, y: 200.0 },
        PathSegment::LineTo { abs: true, x: 300.0, y: 400.0 }
    );

    test!(close_path_2, "M10 20 L 30 40 zM 100 200 L 300 400",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: false },
        PathSegment::MoveTo { abs: true, x: 100.0, y: 200.0 },
        PathSegment::LineTo { abs: true, x: 300.0, y: 400.0 }
    );

    test!(close_path_3, "M10 20 L 30 40 Z Z Z",
        PathSegment::MoveTo { abs: true, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: true, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: true },
        PathSegment::ClosePath { abs: true },
        PathSegment::ClosePath { abs: true }
    );

    // first token should be EndOfStream
    test!(invalid_1, "M\t.", );

    // ClosePath can't be followed by a number
    test!(invalid_2, "M 0 0 Z 2",
        PathSegment::MoveTo { abs: true, x: 0.0, y: 0.0 },
        PathSegment::ClosePath { abs: true }
    );

    // ClosePath can be followed by any command
    test!(invalid_3, "M 0 0 Z H 10",
        PathSegment::MoveTo { abs: true, x: 0.0, y: 0.0 },
        PathSegment::ClosePath { abs: true },
        PathSegment::HorizontalLineTo { abs: true, x: 10.0 }
    );

    #[test]
    fn test_helper_functions(){
        assert!(PathSegment::MoveTo { abs: true, x: 0.0, y: 0.0 }.is_abs());
        assert!(!PathSegment::MoveTo { abs: false, x: 0.0, y: 0.0 }.is_abs()); // asserting false
        assert_eq!(PathSegment::MoveTo { abs: true, x: 0.0, y: 0.0 }.command(), b'M');
    }
}

/// Representation of a simple path segment.
#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SimplePathSegment {
    MoveTo {
        x: f64,
        y: f64,
    },
    LineTo {
        x: f64,
        y: f64,
    },
    CurveTo {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x: f64,
        y: f64,
    },
    Quadratic {
        x1: f64,
        y1: f64,
        x: f64,
        y: f64,
    },
    ClosePath,
}

/// A simplifying Path Data parser.
///
/// A more high-level Path Data parser on top of [`PathParser`] that provides:
///
/// - Relative to absolute segment coordinates conversion
/// - `ArcTo` to `CurveTo`s conversion
/// - `SmoothCurveTo` and `SmoothQuadratic` conversion
/// - `HorizontalLineTo` and `VerticalLineTo` to `LineTo` conversion
/// - Implicit `MoveTo` after `ClosePath` handling
///
/// In the end, only absolute `MoveTo`, `LineTo`, `CurveTo`, `Quadratic` and `ClosePath` segments
/// will be produced.
#[derive(Clone, Debug)]
pub struct SimplifyingPathParser<'a> {
    parser: PathParser<'a>,
    prev_segment: Option<PathSegment>,
    /// The start of the current subpath.
    start: Point,
    current: Point,
    /// The last control point of the previous curve.
    control: Point,
    buffer: Vec<SimplePathSegment>,
}

impl<'a> From<&'a str> for SimplifyingPathParser<'a> {
    #[inline]
    fn from(v: &'a str) -> Self {
        SimplifyingPathParser {
            parser: PathParser::from(v),
            prev_segment: None,
            start: Point::ZERO,
            current: Point::ZERO,
            control: Point::ZERO,
            buffer: Vec::new(),
        }
    }
}

impl Iterator for SimplifyingPathParser<'_> {
    type Item = Result<SimplePathSegment, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.buffer.is_empty() {
            match self.parser.next()? {
                Ok(segment) => self.push_segment(segment),
                Err(e) => return Some(Err(e)),
            }
        }

        Some(Ok(self.buffer.remove(0)))
    }
}

impl SimplifyingPathParser<'_> {
    fn push_segment(&mut self, segment: PathSegment) {
        let mut push = |segment| self.buffer.push(segment);

        let current = self.current;
        let reflected_control = current + (current - self.control);
        let base = if segment.is_abs() {
            Vec2::ZERO
        } else {
            current.to_vec2()
        };

        let point = |x, y| Point::new(x, y) + base;
        let is_closed = matches!(self.prev_segment, Some(PathSegment::ClosePath { .. }));

        // If a ClosePath segment is followed by any command other than MoveTo or ClosePath
        // then MoveTo is implicit.
        if is_closed
            && !matches!(
                segment,
                PathSegment::MoveTo { .. } | PathSegment::ClosePath { .. }
            )
        {
            push(move_to(self.start));
        }

        self.current = match segment {
            PathSegment::MoveTo { x, y, .. } => {
                self.start = point(x, y);
                push(move_to(self.start));
                self.start
            }
            PathSegment::LineTo { x, y, .. } => {
                push(line_to(point(x, y)));
                point(x, y)
            }
            PathSegment::HorizontalLineTo { x, .. } => {
                let p = Point::new(x + base.x, current.y);
                push(line_to(p));
                p
            }
            PathSegment::VerticalLineTo { y, .. } => {
                let p = Point::new(current.x, y + base.y);
                push(line_to(p));
                p
            }
            PathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
                ..
            } => {
                self.control = point(x2, y2);
                push(curve_to(point(x1, y1), self.control, point(x, y)));
                point(x, y)
            }
            PathSegment::SmoothCurveTo { x2, y2, x, y, .. } => {
                let p1 = match self.prev_segment {
                    Some(PathSegment::CurveTo { .. } | PathSegment::SmoothCurveTo { .. }) => {
                        reflected_control
                    }
                    _ => current,
                };

                self.control = point(x2, y2);
                push(curve_to(p1, self.control, point(x, y)));
                point(x, y)
            }
            PathSegment::Quadratic { x1, y1, x, y, .. } => {
                self.control = point(x1, y1);
                push(quad_to(self.control, point(x, y)));
                point(x, y)
            }
            PathSegment::SmoothQuadratic { x, y, .. } => {
                self.control = match self.prev_segment {
                    Some(PathSegment::Quadratic { .. } | PathSegment::SmoothQuadratic { .. }) => {
                        reflected_control
                    }
                    _ => current,
                };

                push(quad_to(self.control, point(x, y)));
                point(x, y)
            }
            PathSegment::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
                ..
            } => {
                let arc = SvgArc {
                    from: current,
                    to: point(x, y),
                    radii: Vec2::new(rx, ry),
                    x_rotation: x_axis_rotation.to_radians(),
                    large_arc,
                    sweep,
                };

                // An arc with identical end points is omitted. The conversion treats points as
                // identical if their squared distance underflows.
                if current.distance_squared(arc.to) > 1e-100 {
                    if let Some(arc) = Arc::from_svg_arc(&arc) {
                        // The number of curves grows with the ratio of radius and tolerance.
                        let tolerance = (arc.radii.hypot() * 1e-9).max(0.1);
                        arc.to_cubic_beziers(tolerance, |p1, p2, p| push(curve_to(p1, p2, p)));
                    } else {
                        push(line_to(arc.to));
                    }
                }

                arc.to
            }
            PathSegment::ClosePath { .. } => {
                // Repeated ClosePath segments would break the rendering of markers.
                if !is_closed {
                    push(SimplePathSegment::ClosePath);
                }

                self.start
            }
        };

        self.prev_segment = Some(segment);
    }
}

fn move_to(p: Point) -> SimplePathSegment {
    SimplePathSegment::MoveTo { x: p.x, y: p.y }
}

fn line_to(p: Point) -> SimplePathSegment {
    SimplePathSegment::LineTo { x: p.x, y: p.y }
}

fn quad_to(p1: Point, p: Point) -> SimplePathSegment {
    SimplePathSegment::Quadratic {
        x1: p1.x,
        y1: p1.y,
        x: p.x,
        y: p.y,
    }
}

fn curve_to(p1: Point, p2: Point, p: Point) -> SimplePathSegment {
    SimplePathSegment::CurveTo {
        x1: p1.x,
        y1: p1.y,
        x2: p2.x,
        y2: p2.y,
        x: p.x,
        y: p.y,
    }
}

#[rustfmt::skip]
#[cfg(test)]
mod simple_tests {
    use super::*;

    macro_rules! test {
        ($name:ident, $text:expr, $( $seg:expr ),*) => (
            #[test]
            fn $name() {
                let mut s = SimplifyingPathParser::from($text);
                $(
                    assert_eq!(s.next().unwrap().unwrap(), $seg);
                )*

                if let Some(res) = s.next() {
                    assert!(res.is_err());
                }
            }
        )
    }

    test!(ignore_duplicated_close_paths, "M 10 20 L 30 40 Z Z Z Z",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 30.0, y: 40.0 },
        SimplePathSegment::ClosePath
    );

    #[test]
    fn long_run_of_close_paths() {
        let text = alloc::format!("M 10 20 L 30 40 {}", "Z".repeat(100_000));
        assert_eq!(SimplifyingPathParser::from(text.as_str()).count(), 3);
    }

    #[test]
    fn huge_arc() {
        let parser = SimplifyingPathParser::from("M 0 0 A 1 1 0 0 1 1e60 0");
        assert!(parser.count() < 50);
    }

    test!(relative_move_to, "m 30 40 110 120 -20 -130",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::LineTo { x: 140.0, y: 160.0 },
        SimplePathSegment::LineTo { x: 120.0, y: 30.0 }
    );

    test!(smooth_curve_to_after_move_to, "M 30 40 S 171 45 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::CurveTo { x1: 30.0, y1: 40.0, x2: 171.0, y2: 45.0, x: 180.0, y: 155.0 }
    );

    test!(smooth_curve_to_after_curve_to, "M 30 40 C 16 137 171 45 100 90 S 171 45 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::CurveTo { x1: 16.0, y1: 137.0, x2: 171.0, y2: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::CurveTo { x1: 29.0, y1: 135.0, x2: 171.0, y2: 45.0, x: 180.0, y: 155.0 }
    );

    test!(relative_smooth_curve_to_after_arc_to, "M 1 5 A 5 5 0 0 1 3 1 s 3 2 8 2",
        SimplePathSegment::MoveTo { x: 1.0, y: 5.0 },
        SimplePathSegment::CurveTo {
            x1: 1.0, y1: 3.4262134833347355,
            x2: 1.7409707866677877, y2: 1.9442719099991592,
            x: 2.9999999999999996, y: 1.0000000000000004
        },
        SimplePathSegment::CurveTo {
            x1: 3.0, y1: 1.0,
            x2: 6.0, y2: 3.0,
            x: 11.0, y: 3.0
        }
    );

    test!(smooth_quadratic_after_move_to, "M 30 40 T 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 40.0, x: 180.0, y: 155.0 }
    );

    test!(smooth_quadratic_after_quadratic, "M 30 40 Q 171 45 100 90 T 160 180",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 171.0, y1: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::Quadratic { x1: 29.0, y1: 135.0, x: 160.0, y: 180.0 }
    );

    test!(relative_smooth_quadratic_after_quadratic, "M 30 40 Q 171 45 100 90 t 60 80",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 171.0, y1: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::Quadratic { x1: 29.0, y1: 135.0, x: 160.0, y: 170.0 }
    );

    test!(relative_smooth_quadratic_after_relative_quadratic, "M 30 40 q 171 45 50 40 t 60 80",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 201.0, y1: 85.0, x: 80.0, y: 80.0 },
        SimplePathSegment::Quadratic { x1: -41.0, y1: 75.0, x: 140.0, y: 160.0 }
    );

    test!(smooth_quadratic_after_smooth_quadratic, "M 30 30 T 40 140 T 170 30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 50.0, y1: 250.0, x: 170.0, y: 30.0 }
    );

    test!(smooth_quadratic_after_relative_smooth_quadratic, "M 30 30 T 40 140 t 100 -30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 50.0, y1: 250.0, x: 140.0, y: 110.0 }
    );

    test!(smooth_quadratic_after_relative_quadratic, "M 30 30 T 40 140 q 30 100 120 -30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 70.0, y1: 240.0, x: 160.0, y: 110.0 }
    );

    test!(smooth_quadratic_after_relative_smooth_curve_to, "M 30 30 T 40 170 s 90 -20 90 -90",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 170.0 },
        SimplePathSegment::CurveTo { x1: 40.0, y1: 170.0, x2: 130.0, y2: 150.0, x: 130.0, y: 80.0 }
    );

    test!(quadratic_after_smooth_quadratic, "M 30 30 T 40 140 Q 80 180 170 30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 80.0, y1: 180.0, x: 170.0, y: 30.0 }
    );

    test!(relative_smooth_quadratic_to_after_arc_to, "M 1 5 A 5 5 0 0 1 3 1 t 8 2",
        SimplePathSegment::MoveTo { x: 1.0, y: 5.0 },
        SimplePathSegment::CurveTo {
            x1: 1.0, y1: 3.4262134833347355,
            x2: 1.7409707866677877, y2: 1.9442719099991592,
            x: 2.9999999999999996, y: 1.0000000000000004
        },
        SimplePathSegment::Quadratic {
            x1: 3.0, y1: 1.0,
            x: 11.0, y: 3.0
        }
    );

    test!(exponent_without_digits, "M 10 20e",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 }
    );

    test!(implicit_move_to_after_close_path, "M 10 20 L 30 40 Z L 50 60",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 30.0, y: 40.0 },
        SimplePathSegment::ClosePath,
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 50.0, y: 60.0 }
    );

    test!(arc_to_identical_point, "M 10 20 A 5 5 0 0 1 10 20 h 5",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 15.0, y: 20.0 }
    );

    test!(arc_to_almost_identical_point, "M 0 0 A 1 1 0 0 1 1e-200 0",
        SimplePathSegment::MoveTo { x: 0.0, y: 0.0 }
    );

    #[test]
    fn arc_to() {
        let mut s = SimplifyingPathParser::from("M 30 40 A 40 30 20 1 1 150 100");
        assert_eq!(s.next().unwrap().unwrap(), SimplePathSegment::MoveTo { x: 30.0, y: 40.0 });
        let curve1 = s.next().unwrap().unwrap();
        let curve2 = s.next().unwrap().unwrap();
        if let Some(res) = s.next() {
            assert!(res.is_err());
        }

        if let SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y } = curve1 {
            assert_eq!(x1.round(), 45.0);
            assert_eq!(y1.round(), 16.0);
            assert_eq!(x2.round(), 84.0);
            assert_eq!(y2.round(), 10.0);
            assert_eq!(x.round(), 117.0);
            assert_eq!(y.round(), 27.0);
        } else {
            panic!("invalid type");
        }

        if let SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y } = curve2 {
            assert_eq!(x1.round(), 150.0);
            assert_eq!(y1.round(), 43.0);
            assert_eq!(x2.round(), 165.0);
            assert_eq!(y2.round(), 76.0);
            assert_eq!(x.round(), 150.0);
            assert_eq!(y.round(), 100.0);
        } else {
            panic!("invalid type");
        }
    }
}
