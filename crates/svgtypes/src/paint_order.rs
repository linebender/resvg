// Copyright 2022 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Error;

/// [`paint-order`] property variants.
///
/// [`paint-order`]: https://www.w3.org/TR/SVG2/painting.html#PaintOrder
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum PaintOrderKind {
    Fill,
    Stroke,
    Markers,
}

/// Representation of the [`paint-order`] property.
///
/// [`paint-order`]: https://www.w3.org/TR/SVG2/painting.html#PaintOrder
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PaintOrder {
    /// The order.
    ///
    /// Guarantee to not have duplicates.
    pub order: [PaintOrderKind; 3],
}

impl Default for PaintOrder {
    #[inline]
    fn default() -> Self {
        Self {
            order: [
                PaintOrderKind::Fill,
                PaintOrderKind::Stroke,
                PaintOrderKind::Markers,
            ],
        }
    }
}

impl From<[PaintOrderKind; 3]> for PaintOrder {
    #[inline]
    fn from(order: [PaintOrderKind; 3]) -> Self {
        Self { order }
    }
}

impl core::str::FromStr for PaintOrder {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let mut order = Self::default().order;

        match text.trim() {
            "normal" => return Ok(Self { order }),
            "" => return Err(Error::InvalidValue),
            _ => {}
        }

        for (i, keyword) in text.split_ascii_whitespace().enumerate() {
            let kind = match keyword {
                "fill" => PaintOrderKind::Fill,
                "stroke" => PaintOrderKind::Stroke,
                "markers" => PaintOrderKind::Markers,
                _ => return Err(Error::InvalidValue),
            };

            let index = (i..3)
                .find(|index| order[*index] == kind)
                .ok_or(Error::InvalidValue)?;
            order[i..=index].rotate_right(1);
        }

        Ok(Self { order })
    }
}

#[rustfmt::skip]
#[cfg(test)]
mod tests {
    use super::*;
    use core::str::FromStr;

    #[test]
    fn parse_1() {
        assert_eq!(PaintOrder::from_str("normal").unwrap(), PaintOrder::default());
    }

    #[test]
    fn parse_2() {
        assert_eq!(PaintOrder::from_str("qwe"), Err(Error::InvalidValue));
    }

    #[test]
    fn parse_3() {
        assert_eq!(PaintOrder::from_str(""), Err(Error::InvalidValue));
    }

    #[test]
    fn parse_4() {
        assert_eq!(PaintOrder::from_str("stroke qwe"), Err(Error::InvalidValue));
    }

    #[test]
    fn parse_5() {
        assert_eq!(PaintOrder::from_str("stroke stroke"), Err(Error::InvalidValue));
    }

    #[test]
    fn parse_6() {
        assert_eq!(PaintOrder::from_str("stroke").unwrap(), PaintOrder::from([
            PaintOrderKind::Stroke, PaintOrderKind::Fill, PaintOrderKind::Markers
        ]));
    }

    #[test]
    fn parse_7() {
        assert_eq!(PaintOrder::from_str("stroke markers").unwrap(), PaintOrder::from([
            PaintOrderKind::Stroke, PaintOrderKind::Markers, PaintOrderKind::Fill
        ]));
    }

    #[test]
    fn parse_8() {
        assert_eq!(PaintOrder::from_str("stroke markers fill").unwrap(), PaintOrder::from([
            PaintOrderKind::Stroke, PaintOrderKind::Markers, PaintOrderKind::Fill
        ]));
    }

    #[test]
    fn parse_9() {
        assert_eq!(PaintOrder::from_str("markers").unwrap(), PaintOrder::from([
            PaintOrderKind::Markers, PaintOrderKind::Fill, PaintOrderKind::Stroke
        ]));
    }

    #[test]
    fn parse_10() {
        assert_eq!(PaintOrder::from_str("  stroke\n").unwrap(), PaintOrder::from([
            PaintOrderKind::Stroke, PaintOrderKind::Fill, PaintOrderKind::Markers
        ]));
    }

    #[test]
    fn parse_11() {
        assert_eq!(PaintOrder::from_str("stroke stroke stroke stroke"), Err(Error::InvalidValue));
    }

    #[test]
    fn parse_12() {
        assert_eq!(PaintOrder::from_str("stroke stroke markers"), Err(Error::InvalidValue));
    }

    #[test]
    fn test_all_paint_order_combinations() {
        let tests_combinations = [
            (
                "fill stroke markers",
                [PaintOrderKind::Fill, PaintOrderKind::Stroke, PaintOrderKind::Markers],
            ),
            (
                "fill markers stroke",
                [PaintOrderKind::Fill, PaintOrderKind::Markers, PaintOrderKind::Stroke],
            ),
            (
                "stroke fill markers",
                [PaintOrderKind::Stroke, PaintOrderKind::Fill, PaintOrderKind::Markers],
            ),
            (
                "stroke markers fill",
                [PaintOrderKind::Stroke, PaintOrderKind::Markers, PaintOrderKind::Fill],
            ),
            (
                "markers fill stroke",
                [PaintOrderKind::Markers, PaintOrderKind::Fill, PaintOrderKind::Stroke],
            ),
            (
                "markers stroke fill",
                [PaintOrderKind::Markers, PaintOrderKind::Stroke, PaintOrderKind::Fill],
            )
        ];

        for (str_combination, expected_order) in tests_combinations {
            let actual = PaintOrder::from_str(str_combination).unwrap();
            let expected = PaintOrder::from(expected_order);
            assert_eq!(actual, expected);
        }
    }
}
