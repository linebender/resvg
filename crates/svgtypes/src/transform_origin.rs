// Copyright 2023 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::directional_position::DirectionalPosition;
use crate::stream::Stream;
use crate::{Error, Length, LengthUnit};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Position {
    Length(Length),
    DirectionalPosition(DirectionalPosition),
}

impl Position {
    fn is_vertical(&self) -> bool {
        match self {
            Self::Length(_) => true,
            Self::DirectionalPosition(dp) => dp.is_vertical(),
        }
    }

    fn is_horizontal(&self) -> bool {
        match self {
            Self::Length(_) => true,
            Self::DirectionalPosition(dp) => dp.is_horizontal(),
        }
    }
}

impl From<Position> for Length {
    fn from(value: Position) -> Self {
        match value {
            Position::Length(l) => l,
            Position::DirectionalPosition(dp) => dp.into(),
        }
    }
}

/// Representation of the [`<transform-origin>`] type.
///
/// [`<transform-origin>`]: https://drafts.csswg.org/css-transforms/#transform-origin-property
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TransformOrigin {
    /// The x offset of the transform origin.
    pub x_offset: Length,
    /// The y offset of the transform origin.
    pub y_offset: Length,
    /// The z offset of the transform origin.
    pub z_offset: Length,
}

impl TransformOrigin {
    /// Constructs a new transform origin.
    #[inline]
    pub fn new(x_offset: Length, y_offset: Length, z_offset: Length) -> Self {
        Self {
            x_offset,
            y_offset,
            z_offset,
        }
    }
}

impl core::str::FromStr for TransformOrigin {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let mut stream = Stream::from(text);
        stream.skip_spaces();

        if stream.at_end() {
            return Err(Error::UnexpectedEnd);
        }

        let parse_part = |stream: &mut Stream<'_>| {
            if let Ok(dp) = stream.parse_directional_position() {
                Some(Position::DirectionalPosition(dp))
            } else if let Ok(l) = stream.parse_length() {
                Some(Position::Length(l))
            } else {
                None
            }
        };

        let p1 = parse_part(&mut stream).ok_or(Error::InvalidValue)?;
        let mut second_arg = None;
        let mut third_arg = None;

        stream.skip_spaces();

        if !stream.at_end() {
            stream.eat(",");
            second_arg = Some(parse_part(&mut stream).ok_or(Error::InvalidValue)?);
        }

        stream.skip_spaces();

        if !stream.at_end() {
            stream.eat(",");
            third_arg = Some(stream.parse_length().map_err(|_| Error::InvalidValue)?);
        }

        stream.skip_spaces();

        if !stream.at_end() {
            return Err(Error::InvalidValue);
        }

        let result = match (second_arg, third_arg) {
            (None, _) => {
                let (x_offset, y_offset) = if p1.is_horizontal() {
                    (p1.into(), DirectionalPosition::Center.into())
                } else {
                    (DirectionalPosition::Center.into(), p1.into())
                };

                Self::new(x_offset, y_offset, Length::new(0.0, LengthUnit::Px))
            }
            (Some(p2), length) => {
                if let Some(length) = length {
                    if length.unit == LengthUnit::Percent {
                        return Err(Error::InvalidValue);
                    }
                }

                let length = length.unwrap_or(Length::new(0.0, LengthUnit::Px));

                let check = |pos| match pos {
                    Position::Length(_) => true,
                    Position::DirectionalPosition(dp) => dp == DirectionalPosition::Center,
                };

                let only_keyword_is_center = check(p1) && check(p2);

                if only_keyword_is_center {
                    Self::new(p1.into(), p2.into(), length)
                } else {
                    // There is at least one of `left`, `right`, `top`, or `bottom`
                    if p1.is_horizontal() && p2.is_vertical() {
                        Self::new(p1.into(), p2.into(), length)
                    } else if p1.is_vertical() && p2.is_horizontal() {
                        Self::new(p2.into(), p1.into(), length)
                    } else {
                        return Err(Error::InvalidValue);
                    }
                }
            }
        };

        Ok(result)
    }
}

#[rustfmt::skip]
#[cfg(test)]
mod tests {
    use super::*;
    use core::str::FromStr;

    macro_rules! test {
        ($name:ident, $text:expr, $result:expr) => (
            #[test]
            fn $name() {
                let v = TransformOrigin::from_str($text).unwrap();
                assert_eq!(v, $result);
            }
        )
    }

    test!(parse_1, "center", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_2, "left", TransformOrigin::new(Length::new(0.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_3, "right", TransformOrigin::new(Length::new(100.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_4, "top", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_5, "bottom", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(100.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_6, "30px", TransformOrigin::new(Length::new(30.0, LengthUnit::Px), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));

    test!(parse_7, "center left", TransformOrigin::new(Length::new(0.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_8, "left center", TransformOrigin::new(Length::new(0.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_9, "center bottom", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(100.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_10, "bottom center", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(100.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_11, "30%, center", TransformOrigin::new(Length::new(30.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_12, " center, 30%", TransformOrigin::new(Length::new(50.0, LengthUnit::Percent), Length::new(30.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));
    test!(parse_13, "left top", TransformOrigin::new(Length::new(0.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Percent), Length::new(0.0, LengthUnit::Px)));

    test!(trailing_space_1, "center ", TransformOrigin::from_str("center").unwrap());
    test!(trailing_space_2, "left top ", TransformOrigin::from_str("left top").unwrap());

    test!(parse_14, "center right 3px", TransformOrigin::new(Length::new(100.0, LengthUnit::Percent), Length::new(50.0, LengthUnit::Percent), Length::new(3.0, LengthUnit::Px)));

    macro_rules! test_err {
        ($name:ident, $text:expr, $result:expr) => (
            #[test]
            fn $name() {
                assert_eq!(TransformOrigin::from_str($text).unwrap_err(), $result);
            }
        )
    }

    test_err!(parse_err_1, "", Error::UnexpectedEnd);
    test_err!(parse_err_2, "some", Error::InvalidValue);
    test_err!(parse_err_3, "center some", Error::InvalidValue);
    test_err!(parse_err_4, "left right", Error::InvalidValue);
    test_err!(parse_err_5, "left top 3%", Error::InvalidValue);
    test_err!(parse_err_6, " ", Error::UnexpectedEnd);
    test_err!(parse_err_7, "-", Error::InvalidValue);
}
