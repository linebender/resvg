// Copyright 2026 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::Error;

/// [Percent-decodes] a URL string.
///
/// A `%` that is not followed by two hex digits is kept as is.
///
/// Returns [`Error::InvalidValue`] when the decoded bytes are not valid UTF-8.
///
/// [Percent-decodes]: https://url.spec.whatwg.org/#percent-decode
pub fn percent_decode(text: &str) -> Result<Cow<'_, str>, Error> {
    if !text.contains('%') {
        return Ok(Cow::Borrowed(text));
    }

    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);

    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            ) {
                decoded.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }

        decoded.push(bytes[i]);
        i += 1;
    }

    String::from_utf8(decoded)
        .map(Cow::Owned)
        .map_err(|_| Error::InvalidValue)
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! test {
        ($name:ident, $text:expr, $result:expr) => {
            #[test]
            fn $name() {
                assert_eq!(percent_decode($text).as_deref(), $result);
            }
        };
    }

    test!(no_escapes, "image.png", Ok("image.png"));
    test!(space, "my%20image.png", Ok("my image.png"));
    test!(utf8, "%E7%BB%86%E8%8A%82.png", Ok("细节.png"));
    test!(lowercase_hex, "%c3%a9.png", Ok("é.png"));
    test!(lone_percent, "100%.png", Ok("100%.png"));
    test!(invalid_hex, "%zz%2", Ok("%zz%2"));
    test!(trailing_percent, "a%", Ok("a%"));
    test!(invalid_utf8, "%FF.png", Err(&Error::InvalidValue));
}
