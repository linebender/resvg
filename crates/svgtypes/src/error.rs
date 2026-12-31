// Copyright 2018 the SVG Types Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

/// A parsing error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The text ends too early.
    UnexpectedEnd,
    /// Unexpected data at the byte offset.
    UnexpectedData(usize),
    /// An invalid number at the byte offset.
    InvalidNumber(usize),
    /// An invalid value.
    InvalidValue,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnexpectedEnd => f.write_str("unexpected end"),
            Self::UnexpectedData(pos) => write!(f, "unexpected data at position {pos}"),
            Self::InvalidNumber(pos) => write!(f, "invalid number at position {pos}"),
            Self::InvalidValue => f.write_str("invalid value"),
        }
    }
}

impl core::error::Error for Error {}
