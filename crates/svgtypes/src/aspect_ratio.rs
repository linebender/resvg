// Copyright 2018 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Error, Stream};

/// Representation of the `align` value of the [`preserveAspectRatio`] attribute.
///
/// [`preserveAspectRatio`]: https://www.w3.org/TR/SVG2/coords.html#PreserveAspectRatioAttribute
#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    None,
    XMinYMin,
    XMidYMin,
    XMaxYMin,
    XMinYMid,
    XMidYMid,
    XMaxYMid,
    XMinYMax,
    XMidYMax,
    XMaxYMax,
}

/// Representation of the [`preserveAspectRatio`] attribute.
///
/// [`preserveAspectRatio`]: https://www.w3.org/TR/SVG2/coords.html#PreserveAspectRatioAttribute
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AspectRatio {
    /// `<align>` value.
    pub align: Align,
    /// `<meetOrSlice>` value.
    ///
    /// - Set to `true` when `slice` value is present.
    /// - Set to `false` when `meet` value is present or value is not set at all.
    pub slice: bool,
}

impl core::str::FromStr for AspectRatio {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        Stream::parse_all(text, |s| {
            let start = s.pos();
            let align = match s.consume_ascii_ident() {
                "none" => Align::None,
                "xMinYMin" => Align::XMinYMin,
                "xMidYMin" => Align::XMidYMin,
                "xMaxYMin" => Align::XMaxYMin,
                "xMinYMid" => Align::XMinYMid,
                "xMidYMid" => Align::XMidYMid,
                "xMaxYMid" => Align::XMaxYMid,
                "xMinYMax" => Align::XMinYMax,
                "xMidYMax" => Align::XMidYMax,
                "xMaxYMax" => Align::XMaxYMax,
                _ => return Err(Error::UnexpectedData(s.calc_char_pos_at(start))),
            };

            s.skip_spaces();
            let start = s.pos();
            let slice = match s.consume_ascii_ident() {
                "" | "meet" => false,
                "slice" => true,
                _ => return Err(Error::UnexpectedData(s.calc_char_pos_at(start))),
            };

            Ok(Self { align, slice })
        })
    }
}

impl Default for AspectRatio {
    #[inline]
    fn default() -> Self {
        Self {
            align: Align::XMidYMid,
            slice: false,
        }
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
                let v = AspectRatio::from_str($text).unwrap();
                assert_eq!(v, $result);
            }
        )
    }

    test!(parse_1, "none", AspectRatio {
        align: Align::None,
        slice: false,
    });

    test!(parse_2, "xMinYMid", AspectRatio {
        align: Align::XMinYMid,
        slice: false,
    });

    test!(parse_3, "xMinYMid slice", AspectRatio {
        align: Align::XMinYMid,
        slice: true,
    });

    test!(parse_4, "xMinYMid meet", AspectRatio {
        align: Align::XMinYMid,
        slice: false,
    });

    #[test]
    fn trailing_data() {
        assert_eq!(AspectRatio::from_str("xMinYMid slice foo"), Err(Error::UnexpectedData(16)));
        assert_eq!(AspectRatio::from_str("xMinYMid , slice"), Err(Error::UnexpectedData(10)));
    }
}
