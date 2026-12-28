// Copyright 2021 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Error, Stream, colors};

#[cfg(not(feature = "std"))]
use kurbo::common::FloatFuncs;

/// Representation of the [`<color>`] type.
///
/// [`<color>`]: https://www.w3.org/TR/css-color-3/
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    /// Constructs a new `Color` from RGB values.
    #[inline]
    pub fn new_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    /// Constructs a new `Color` from RGB values in the range 0..1.
    fn new_rgb_f32(rgb: [f32; 3]) -> Self {
        let [red, green, blue] = rgb.map(|c| (c * 255.0).round() as u8);
        Self::new_rgb(red, green, blue)
    }

    /// Constructs a new `Color` from RGBA values.
    #[inline]
    pub fn new_rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// Constructs a new `Color` set to black.
    #[inline]
    pub fn black() -> Self {
        Self::new_rgb(0, 0, 0)
    }

    /// Constructs a new `Color` set to white.
    #[inline]
    pub fn white() -> Self {
        Self::new_rgb(255, 255, 255)
    }
}

impl core::str::FromStr for Color {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        Stream::parse_all(text, Stream::parse_color)
    }
}

impl Stream<'_> {
    /// Tries to parse a color, but doesn't advance on error.
    pub(crate) fn try_parse_color(&mut self) -> Option<Color> {
        let mut s = *self;
        if let Ok(color) = s.parse_color() {
            *self = s;
            Some(color)
        } else {
            None
        }
    }

    /// Parses a color.
    fn parse_color(&mut self) -> Result<Color, Error> {
        if self.eat("#") {
            return self.parse_hex_color();
        }

        let name = self.consume_ascii_ident().to_ascii_lowercase();

        if name == "transparent" {
            return Ok(Color::new_rgba(0, 0, 0, 0));
        }

        if !self.eat("(") {
            return colors::from_name(&name).ok_or(Error::InvalidValue);
        }

        let mut color = match name.as_str() {
            "rgb" | "rgba" => self.parse_rgb()?,
            "hsl" | "hsla" => self.parse_hsl()?,
            "hwb" => self.parse_hwb()?,
            _ => return Err(Error::InvalidValue),
        };

        self.skip_spaces();

        // Only `hwb()` requires the slash, because it has no syntax with commas.
        if self.eat("/") || (name != "hwb" && self.peek() != Some(b')')) {
            color.alpha = (self.parse_number_or_percent()? * 255.0).round() as u8;
            self.skip_spaces();
        }

        self.expect(")")?;
        Ok(color)
    }

    /// <https://www.w3.org/TR/css-color-4/#hex-notation>
    fn parse_hex_color(&mut self) -> Result<Color, Error> {
        let hex = self.take_while(|c| c.is_ascii_hexdigit()).as_bytes();
        let digit = |i: usize| (hex[i] as char).to_digit(16).unwrap() as u8;
        let short = |i: usize| digit(i) * 17;
        let long = |i: usize| digit(2 * i) * 16 + digit(2 * i + 1);

        match hex.len() {
            3 => Ok(Color::new_rgb(short(0), short(1), short(2))),
            4 => Ok(Color::new_rgba(short(0), short(1), short(2), short(3))),
            6 => Ok(Color::new_rgb(long(0), long(1), long(2))),
            8 => Ok(Color::new_rgba(long(0), long(1), long(2), long(3))),
            _ => Err(Error::InvalidValue),
        }
    }

    fn parse_rgb(&mut self) -> Result<Color, Error> {
        let mut rgb = [0; 3];
        let mut percentages = 0;
        let mut commas = 0;

        for component in &mut rgb {
            let mut value = self.parse_number()?;

            if self.eat("%") {
                value = value / 100.0 * 255.0;
                percentages += 1;
            }

            *component = value.round() as u8;
            self.skip_spaces();

            if self.eat(",") {
                commas += 1;
            }
        }

        // Only the syntax without commas allows mixing numbers and percentages.
        if commas > 0 && !matches!(percentages, 0 | 3) {
            return Err(Error::InvalidValue);
        }

        let [red, green, blue] = rgb;
        Ok(Color::new_rgb(red, green, blue))
    }

    fn parse_hsl(&mut self) -> Result<Color, Error> {
        let hue = self.parse_hue()?;
        self.skip_separator();
        let saturation = self.parse_number_or_percent()?.clamp(0.0, 1.0) as f32;
        self.skip_separator();
        let lightness = self.parse_number_or_percent()?.clamp(0.0, 1.0) as f32;
        self.skip_separator();

        Ok(Color::new_rgb_f32(hsl_to_rgb(hue, saturation, lightness)))
    }

    /// <https://www.w3.org/TR/css-color-4/#hwb-to-rgb>
    fn parse_hwb(&mut self) -> Result<Color, Error> {
        let hue = self.parse_hue()?;
        let white = self.parse_hwb_component()?;
        let black = self.parse_hwb_component()?;

        if white + black >= 1.0 {
            return Ok(Color::new_rgb_f32([white / (white + black); 3]));
        }

        let factor = 1.0 - white - black;
        let rgb = hsl_to_rgb(hue, 1.0, 0.5).map(|c| c * factor + white);
        Ok(Color::new_rgb_f32(rgb))
    }

    /// Parses an angle and maps it to the range 0..6.
    fn parse_hue(&mut self) -> Result<f32, Error> {
        let degrees = self.parse_angle()?.to_degrees();
        Ok(((degrees % 360.0 + 360.0) % 360.0) as f32 / 60.0)
    }

    fn parse_hwb_component(&mut self) -> Result<f32, Error> {
        let n = self.parse_number()?;
        self.eat("%");
        Ok((n / 100.0).clamp(0.0, 1.0) as f32)
    }
}

// `hue` is in a 0..6 range, while `saturation` and `lightness` are in a 0..1 range.
// Based on https://www.w3.org/TR/css-color-3/#hsl-color
fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let t2 = if lightness <= 0.5 {
        lightness * (saturation + 1.0)
    } else {
        lightness + saturation - (lightness * saturation)
    };

    let t1 = lightness * 2.0 - t2;

    [hue + 2.0, hue, hue + 4.0].map(|hue| match hue % 6.0 {
        hue if hue < 1.0 => (t2 - t1) * hue + t1,
        hue if hue < 3.0 => t2,
        hue if hue < 4.0 => (t2 - t1) * (4.0 - hue) + t1,
        _ => t1,
    })
}

#[rustfmt::skip]
#[cfg(test)]
mod tests {
    use core::str::FromStr;
    use crate::{Color, Error};

    macro_rules! test {
        ($name:ident, $text:expr, $color:expr) => {
            #[test]
            fn $name() {
                assert_eq!(Color::from_str($text).unwrap(), $color);
            }
        };
    }

    test!(
        rrggbb,
        "#ff0000",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        rrggbb_upper,
        "#FF0000",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        rgb_hex,
        "#f00",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        rrggbbaa,
        "#ff0000ff",
        Color::new_rgba(255, 0, 0, 255)
    );

    test!(
        rrggbbaa_upper,
        "#FF0000FF",
        Color::new_rgba(255, 0, 0, 255)
    );

    test!(
        rgba_hex,
        "#f00f",
        Color::new_rgba(255, 0, 0, 255)
    );

    test!(
        rrggbb_spaced,
        "  #ff0000  ",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        rgb_numeric,
        "rgb(254, 203, 231)",
        Color::new_rgb(254, 203, 231)
    );

    test!(
        rgb_numeric_spaced,
        " rgb( 77 , 77 , 77 ) ",
        Color::new_rgb(77, 77, 77)
    );

    test!(
        rgb_percentage,
        "rgb(50%, 50%, 50%)",
        Color::new_rgb(128, 128, 128)
    );

    test!(
        rgb_percentage_overflow,
        "rgb(140%, -10%, 130%)",
        Color::new_rgb(255, 0, 255)
    );

    test!(
        rgb_mixed_percentages_and_numbers,
        "rgb(50% 50 20%)",
        Color::new_rgb(128, 50, 51)
    );

    test!(
        rgb_percentage_float,
        "rgb(33.333%,46.666%,93.333%)",
        Color::new_rgb(85, 119, 238)
    );

    test!(
        rgb_numeric_upper_case,
        "RGB(254, 203, 231)",
        Color::new_rgb(254, 203, 231)
    );

    test!(
        rgb_numeric_mixed_case,
        "RgB(254, 203, 231)",
        Color::new_rgb(254, 203, 231)
    );

    test!(
        rgb_numeric_red_float,
        "rgb(3.141592653, 110, 201)",
        Color::new_rgb(3, 110, 201)
    );

    test!(
        rgb_numeric_green_float,
        "rgb(254, 150.829521289232389, 210)",
        Color::new_rgb(254, 151, 210)
    );

    test!(
        rgb_numeric_blue_float,
        "rgb(96, 255, 0.2)",
        Color::new_rgb(96, 255, 0)
    );

    test!(
        rgb_numeric_all_float,
        "rgb(0.0, 129.82, 231.092)",
        Color::new_rgb(0, 130, 231)
    );

    test!(
        rgb_numeric_all_float_with_alpha,
        "rgb(0.0, 129.82, 231.092, 0.5)",
        Color::new_rgba(0, 130, 231, 128)
    );

    test!(
        rgb_numeric_all_float_overflow,
        "rgb(290.2, 255.9, 300.0)",
        Color::new_rgb(255, 255, 255)
    );

    test!(
        name_red,
        "red",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        name_red_spaced,
        " red ",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        name_red_upper_case,
        "RED",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        name_red_mixed_case,
        "ReD",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        name_cornflowerblue,
        "cornflowerblue",
        Color::new_rgb(100, 149, 237)
    );

    test!(
        transparent,
        "transparent",
        Color::new_rgba(0, 0, 0, 0)
    );

    test!(
        rgba_half,
        "rgba(10, 20, 30, 0.5)",
        Color::new_rgba(10, 20, 30, 128)
    );

    test!(
        rgba_half_no_comma,
        "rgba(10 20 30 0.5)",
        Color::new_rgba(10, 20, 30, 128)
    );

    test!(
        rgba_half_slash,
        "rgba(10 20 30 / 0.5)",
        Color::new_rgba(10, 20, 30, 128)
    );

    test!(
        rgba_with_percent_alpha,
        "rgba(10, 20, 30, 5%)",
        Color::new_rgba(10, 20, 30, 13)
    );

    test!(
        rgb_with_percent_alpha,
        "rgb(10 20 30 / 50%)",
        Color::new_rgba(10, 20, 30, 128)
    );

    test!(
        rgb_percent_alpha_clamped,
        "rgb(100% 0% 0% / 150%)",
        Color::new_rgb(255, 0, 0)
    );

    test!(
        rgba_numeric_red_float,
        "rgba(3.141592653, 110, 201, 1.0)",
        Color::new_rgba(3, 110, 201, 255)
    );

    test!(
        rgba_numeric_all_float,
        "rgba(0.0, 129.82, 231.092, 1.5)",
        Color::new_rgba(0, 130, 231, 255)
    );

    test!(
        rgba_negative,
        "rgba(10, 20, 30, -2)",
        Color::new_rgba(10, 20, 30, 0)
    );

    test!(
        rgba_large_alpha,
        "rgba(10, 20, 30, 2)",
        Color::new_rgba(10, 20, 30, 255)
    );

    test!(
        rgb_with_alpha,
        "rgb(10, 20, 30, 0.5)",
        Color::new_rgba(10, 20, 30, 128)
    );

    test!(
        hsl_green,
        "hsl(120, 100%, 75%)",
        Color::new_rgba(128, 255, 128, 255)
    );

    test!(
        hsl_yellow,
        "hsl(60, 100%, 50%)",
        Color::new_rgba(255, 255, 0, 255)
    );

    test!(
        hsl_hue_360,
        "hsl(360, 100%, 100%)",
        Color::new_rgba(255, 255, 255, 255)
    );

    test!(
        hsl_out_of_bounds,
        "hsl(800, 150%, -50%)",
        Color::new_rgba(0, 0, 0, 255)
    );

    test!(
        hsla_green,
        "hsla(120, 100%, 75%, 0.5)",
        Color::new_rgba(128, 255, 128, 128)
    );

    test!(
        hsl_with_alpha,
        "hsl(120, 100%, 75%, 0.5)",
        Color::new_rgba(128, 255, 128, 128)
    );

    test!(
        hsl_with_alpha_slash,
        "hsl(120 100% 75% / 0.5)",
        Color::new_rgba(128, 255, 128, 128)
    );

    test!(
        hsl_to_rgb_red_round_up,
        "hsl(230, 57%, 54%)",
        Color::new_rgba(71, 93, 205, 255)
    );

    test!(
        hsl_with_hue_float,
        "hsl(120.152, 100%, 75%)",
        Color::new_rgba(128, 255, 128, 255)
    );

    test!(
        hsla_with_hue_float,
        "hsla(120.152, 100%, 75%, 0.5)",
        Color::new_rgba(128, 255, 128, 128)
    );

    test!(
        hsl_hue_1turn,
        "hsl(1turn, 100%, 100%)",
        Color::new_rgba(255, 255, 255, 255)
    );

    test!(
        hsl_with_hue_turn_and_percentages,
        "hsl(0.25turn, 100%, 50%)",
        Color::new_rgba(128, 255, 0, 255)
    );

    test!(
        hsl_with_hue_deg_and_percentages,
        "hsl(90deg, 100%, 50%)",
        Color::new_rgba(128, 255, 0, 255)
    );

    test!(
        hsl_with_hue_deg_and_numbers,
        "hsl(90deg, 1, 0.5)",
        Color::new_rgba(128, 255, 0, 255)
    );

    test!(
        hsla_with_hue_deg_percentages,
        "hsla(120deg, 75%, 75%, 100%)",
        Color::new_rgba(143, 239, 143, 255)
    );

    test!(
        hsla_with_hue_deg_above_360,
        "hsla(480deg, 75%, 75%, 100%)",
        Color::new_rgba(143, 239, 143, 255)
    );

    // Examples from https://www.w3.org/TR/css-color-4/#the-hwb-notation
    test!(
        hwb_doc_example_22,
        "hwb(150 20% 10%)",
        Color::new_rgba(51, 230, 140, 255)
    );
    test!(
        hwb_doc_example_22_alpha,
        "hwb(150 20% 10% / 0.2)",
        Color::new_rgba(51, 230, 140, 51)
    );
    test!(
        hwb_doc_example_23,
        "hwb(45 40% 80%)",
        Color::new_rgba(85, 85, 85, 255)
    );
    test!(
        hwb_doc_example_23_alpha,
        "hwb(45 40% 80% / 0.9)",
        Color::new_rgba(85, 85, 85, 230)
    );

    // Random examples generated with
    // https://www.w3schools.com/colors/colors_hwb.asp
    test!(
        hwb_generated_1,
        "hwb(360 82% 2%)",
        Color::new_rgba(250, 209, 209, 255)
    );
    test!(
        hwb_generated_2,
        "hwb(74 9% 13%)",
        Color::new_rgba(175, 222, 23, 255)
    );

    test!(
        hwb_with_numbers,
        "hwb(150 20 10)",
        Color::new_rgba(51, 230, 140, 255)
    );

    macro_rules! test_err {
        ($name:ident, $text:expr, $err:expr) => {
            #[test]
            fn $name() {
                assert_eq!(Color::from_str($text).unwrap_err(), $err);
            }
        };
    }

    test_err!(
        not_a_color_1,
        "text",
        Error::InvalidValue
    );

    test_err!(
        icc_color_not_supported_1,
        "#CD853F icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)",
        Error::UnexpectedData(8)
    );

    test_err!(
        icc_color_not_supported_2,
        "red icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)",
        Error::UnexpectedData(4)
    );

    test_err!(
        invalid_input_1,
        "rgb(-0\x0d",
        Error::InvalidNumber(7)
    );

    test_err!(
        invalid_input_2,
        "#9ߞpx! ;",
        Error::InvalidValue
    );

    test_err!(
        rgb_mixed_percentages_and_numbers_with_commas,
        "rgb(50%, 50, 20%)",
        Error::InvalidValue
    );

    test_err!(
        rgb_mixed_units,
        "rgb(140%, -10mm, 130pt)",
        Error::InvalidNumber(13)
    );

    test_err!(
        hwb_with_commas,
        "hwb(150, 20%, 10%)",
        Error::InvalidNumber(7)
    );
}
