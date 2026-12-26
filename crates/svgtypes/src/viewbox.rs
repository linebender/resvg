// Copyright 2018 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Error, Stream};

/// Representation of the [`<viewBox>`] type.
///
/// [`<viewBox>`]: https://www.w3.org/TR/SVG2/coords.html#ViewBoxAttribute
#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ViewBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl ViewBox {
    /// Creates a new `ViewBox`.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
}

impl core::str::FromStr for ViewBox {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        Stream::parse_all(text, |s| {
            let x = s.parse_list_number()?;
            let y = s.parse_list_number()?;
            let w = s.parse_list_number()?;
            let h = s.parse_number()?;

            if w <= 0.0 || h <= 0.0 {
                return Err(Error::InvalidValue);
            }

            Ok(Self::new(x, y, w, h))
        })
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
                let v = ViewBox::from_str($text).unwrap();
                assert_eq!(v, $result);
            }
        )
    }

    test!(parse_1, "-20 30 100 500", ViewBox::new(-20.0, 30.0, 100.0, 500.0));

    test!(parse_2, "0, 0, 20, 30 \t\n", ViewBox::new(0.0, 0.0, 20.0, 30.0));

    macro_rules! test_err {
        ($name:ident, $text:expr, $result:expr) => (
            #[test]
            fn $name() {
                assert_eq!(ViewBox::from_str($text).unwrap_err(), $result);
            }
        )
    }

    test_err!(parse_err_1, "qwe", Error::InvalidNumber(0));
    test_err!(parse_err_2, "10 20 30 0", Error::InvalidValue);
    test_err!(parse_err_3, "10 20 0 40", Error::InvalidValue);
    test_err!(parse_err_4, "10 20 0 0", Error::InvalidValue);
    test_err!(parse_err_5, "10 20 -30 0", Error::InvalidValue);
    test_err!(parse_err_6, "10 20 30 -40", Error::InvalidValue);
    test_err!(parse_err_7, "10 20 -30 -40", Error::InvalidValue);
    test_err!(parse_err_8, "10 20 30 40 50", Error::UnexpectedData(12));
    test_err!(parse_err_9, "10 20 30 40,", Error::UnexpectedData(11));
    test_err!(parse_err_10, "0 0 20 30px", Error::UnexpectedData(9));
}
