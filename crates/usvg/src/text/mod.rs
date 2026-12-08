// Copyright 2024 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::sync::Arc;

use crate::{Cache, Font, Text};

pub(crate) mod cache;
pub(crate) mod flatten;

mod colr;
#[cfg(feature = "fontdb")]
mod fontdb;
/// Provides access to the layout of a text node.
pub mod layout;

#[cfg(feature = "fontdb")]
pub use self::fontdb::FontdbResolver;

/// The ID of a glyph within a font
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GlyphId(pub u32);

impl From<GlyphId> for skrifa::raw::types::GlyphId {
    fn from(value: GlyphId) -> Self {
        Self::new(value.0)
    }
}

/// Identifies a font face within a [`FontResolver`].
///
/// Keys are chosen by the resolver. A key must refer to the same face for as
/// long as the resolver is used.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontKey(pub u64);

/// The data of a font face.
#[derive(Clone)]
pub struct FontData {
    /// The font file.
    pub data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    /// The index of the face within a font collection, or 0.
    pub index: u32,
}

impl FontData {
    /// Creates font data from a font file and the index of a face in it.
    pub fn new(data: impl AsRef<[u8]> + Send + Sync + 'static, index: u32) -> Self {
        Self {
            data: Arc::new(data),
            index,
        }
    }

    /// Returns the font file.
    pub fn as_bytes(&self) -> &[u8] {
        (*self.data).as_ref()
    }
}

impl std::fmt::Debug for FontData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontData")
            .field("len", &self.as_bytes().len())
            .field("index", &self.index)
            .finish()
    }
}

/// Selects and loads the fonts used by `<text>` elements.
///
/// Fonts are only requested once text needs them, so a resolver can defer
/// expensive work like loading system fonts until then.
pub trait FontResolver {
    /// Selects the face to use for a font specification.
    ///
    /// If this returns `None`, text using `font` is not rendered.
    fn select_font(&self, font: &Font) -> Option<FontKey>;

    /// Selects a face to fall back to for a character cluster of `font` that
    /// none of the faces in `used` fully supports.
    ///
    /// `c` is the first character of the cluster that is missing from the face
    /// in `used` that supports most of the cluster. `used` lists the faces
    /// already tried for `font`, starting with the face [`select_font`]
    /// returned for it. The returned face should support `c` and match the
    /// style of that first face as closely as possible. Returning `None` or a
    /// face from `used` renders the cluster with the face from `used` that
    /// supports most of it.
    ///
    /// The returned face is also tried for later clusters of `font`. This is
    /// called at most once per `font` and `c` for each parsed tree.
    ///
    /// [`select_font`]: Self::select_font
    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey>;

    /// Returns the data of a face returned by one of the selection methods.
    ///
    /// This is called at most once per face for each parsed tree. If this
    /// returns `None`, the face is not used.
    fn load(&self, key: FontKey) -> Option<FontData>;
}

impl std::fmt::Debug for dyn FontResolver + '_ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FontResolver { .. }")
    }
}

/// Convert a text into its paths. This is done in two steps:
/// 1. We convert the text into glyphs and position them according to the rules specified
///    in the SVG specification. While doing so, we also calculate the text bbox (which
///    is not based on the outlines of a glyph, but instead the glyph metrics as well
///    as decoration spans).
/// 2. We convert all of the positioned glyphs into outlines.
pub(crate) fn convert(
    text: &mut Text,
    resolver: &dyn FontResolver,
    cache: &mut Cache,
) -> Option<()> {
    let (text_fragments, bbox) =
        layout::layout_text(text, resolver, &mut cache.fonts, &mut cache.shaping)?;
    for glyph in text_fragments
        .iter()
        .flat_map(|span| &span.positioned_glyphs)
    {
        cache.fonts.mark_used(glyph.font);
    }
    text.layouted = text_fragments;
    text.bounding_box = bbox.to_rect();
    text.abs_bounding_box = bbox.transform(text.abs_transform)?.to_rect();

    let (group, stroke_bbox) = flatten::flatten(text, &mut cache.fonts)?;
    text.flattened = Box::new(group);
    text.stroke_bounding_box = stroke_bbox.to_rect();
    text.abs_stroke_bounding_box = stroke_bbox.transform(text.abs_transform)?.to_rect();

    Some(())
}
