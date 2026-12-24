// Copyright 2018 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Error;
use alloc::string::ToString;
use alloc::vec;

fn is_name_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic() || is_non_ascii_ident(c)
}

fn is_name_char(c: char) -> bool {
    c == '-' || c.is_ascii_digit() || is_name_start(c)
}

/// <https://www.w3.org/TR/css-syntax-3/#non-ascii-ident-code-point>
fn is_non_ascii_ident(c: char) -> bool {
    matches!(
        c,
        '\u{B7}'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{203F}'
            | '\u{2040}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..
    )
}

/// A streaming text parsing interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stream<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> From<&'a str> for Stream<'a> {
    #[inline]
    fn from(text: &'a str) -> Self {
        Stream { text, pos: 0 }
    }
}

impl<'a> Stream<'a> {
    /// Parses the whole text with `f`, except for white space around the value.
    pub fn parse_all<T>(
        text: &'a str,
        f: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut s = Self::from(text);
        s.skip_spaces();
        let value = f(&mut s)?;
        s.skip_spaces();

        if !s.at_end() {
            return Err(Error::UnexpectedData(s.calc_char_pos()));
        }

        Ok(value)
    }

    /// Returns the current position in bytes.
    #[inline]
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Calculates the current position in chars.
    pub fn calc_char_pos(&self) -> usize {
        self.calc_char_pos_at(self.pos)
    }

    /// Calculates the current position in chars.
    pub fn calc_char_pos_at(&self, byte_pos: usize) -> usize {
        let mut pos = 1;
        for (idx, _) in self.text.char_indices() {
            if idx >= byte_pos {
                break;
            }

            pos += 1;
        }

        pos
    }

    /// Sets current position equal to the end.
    ///
    /// Used to indicate end of parsing on error.
    #[inline]
    pub fn jump_to_end(&mut self) {
        self.pos = self.text.len();
    }

    /// Checks if the stream is reached the end.
    #[inline]
    pub fn at_end(&self) -> bool {
        self.pos == self.text.len()
    }

    /// Returns the text from the current position to the end.
    #[inline]
    pub fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    /// Returns the text from `pos` to the current position.
    #[inline]
    pub fn slice_back(&self, pos: usize) -> &'a str {
        &self.text[pos..self.pos]
    }

    /// Returns the byte at the current position.
    #[inline]
    pub fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    /// Advances by `n` bytes.
    #[inline]
    pub fn advance(&mut self, n: usize) {
        self.pos += n;
    }

    /// Skips `text` if the stream continues with it.
    #[inline]
    pub fn eat(&mut self, text: &str) -> bool {
        let found = self.text.as_bytes()[self.pos..].starts_with(text.as_bytes());

        if found {
            self.advance(text.len());
        }

        found
    }

    /// Skips `text`, which has to be next.
    pub fn expect(&mut self, text: &str) -> Result<(), Error> {
        if self.at_end() {
            return Err(Error::UnexpectedEndOfStream);
        }

        if !self.eat(text) {
            let actual = self.rest().chars().take(text.len()).collect();

            return Err(Error::InvalidString(
                vec![actual, text.to_string()],
                self.calc_char_pos(),
            ));
        }

        Ok(())
    }

    /// Consumes bytes as long as `f` returns `true`.
    ///
    /// To end at a char boundary, `f` may only return `false` for ASCII bytes
    /// or the first byte of a char.
    #[inline]
    pub fn take_while(&mut self, mut f: impl FnMut(u8) -> bool) -> &'a str {
        let start = self.pos;

        while self.peek().is_some_and(&mut f) {
            self.advance(1);
        }

        self.slice_back(start)
    }

    /// Skips white space.
    #[inline]
    pub fn skip_spaces(&mut self) {
        self.take_while(|c| c.is_ascii_whitespace());
    }

    /// Skips the separator between two values of a list, which is white space and/or a comma.
    #[inline]
    pub fn skip_separator(&mut self) {
        self.skip_spaces();
        self.eat(",");
    }

    /// Parses a single [ident](https://drafts.csswg.org/css-syntax-3/#typedef-ident-token).
    ///
    /// # Errors
    ///
    /// - `InvalidIdent`
    pub fn parse_ident(&mut self) -> Result<&'a str, Error> {
        let rest = self.rest();
        let name = rest.strip_prefix('-').unwrap_or(rest);

        if !name.starts_with(|c| c == '-' || is_name_start(c)) {
            return Err(Error::InvalidIdent);
        }

        let len = rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
        self.advance(len);
        Ok(&rest[..len])
    }

    /// Consumes a single ident consisting of ASCII characters, if available.
    pub fn consume_ascii_ident(&mut self) -> &'a str {
        self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    }

    /// Parses a single [quoted string](https://drafts.csswg.org/css-syntax-3/#typedef-string-token)
    ///
    /// # Errors
    ///
    /// - `UnexpectedEndOfStream`
    /// - `InvalidValue`
    pub fn parse_quoted_string(&mut self) -> Result<&'a str, Error> {
        let quote = match self.peek() {
            Some(c @ (b'\'' | b'"')) => c,
            Some(_) => return Err(Error::InvalidValue),
            None => return Err(Error::UnexpectedEndOfStream),
        };
        self.advance(1);

        let mut prev = quote;
        let value = self.take_while(|c| {
            let is_end = c == quote && prev != b'\\';
            prev = c;
            !is_end
        });

        if self.at_end() {
            return Err(Error::UnexpectedEndOfStream);
        }

        self.advance(1);
        Ok(value)
    }

    /// Parses number or percent from the stream.
    ///
    /// Percent value will be normalized.
    pub fn parse_number_or_percent(&mut self) -> Result<f64, Error> {
        let n = self.parse_number()?;
        Ok(if self.eat("%") { n / 100.0 } else { n })
    }

    /// Parses number or percent from a list of numbers and/or percents.
    pub fn parse_list_number_or_percent(&mut self) -> Result<f64, Error> {
        if self.at_end() {
            return Err(Error::UnexpectedEndOfStream);
        }

        let l = self.parse_number_or_percent()?;
        self.skip_separator();
        Ok(l)
    }
}
