// Copyright 2022 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::num::NonZeroU16;
use std::sync::Arc;

use kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv};
use strict_num::NonZeroPositiveF32;
use tiny_skia_path::{NonZeroRect, Transform};
use unicode_script::UnicodeScript;

use super::cache::{FontCache, with_optical_sizing};
use crate::tree::{BBox, BidiEvent, BidiEventKind, BidiScope, IsValidLength, UnicodeBidi};
use crate::{
    AlignmentBaseline, ApproxZeroUlps, BaselineShift, Direction, DominantBaseline, Fill, FillRule,
    Font, FontKey, FontResolver, GlyphId, LengthAdjust, PaintOrder, Path, ShapeRendering, Stroke,
    Text, TextAnchor, TextChunk, TextDecorationStyle, TextFlow, TextPath, TextSpan, WritingMode,
};

/// A glyph that has already been positioned correctly.
///
/// Note that the transform already takes the font size into consideration, so applying the
/// transform to the outline of the glyphs is all that is necessary to display it correctly.
#[derive(Clone, Debug)]
pub struct PositionedGlyph {
    /// Returns the transform of the glyph itself within the cluster. For example,
    /// for zalgo text, it contains the transform to position the glyphs above/below
    /// the main glyph.
    glyph_ts: Transform,
    /// Returns the transform of the whole cluster that the glyph is part of.
    cluster_ts: Transform,
    /// Returns the transform of the span that the glyph is a part of.
    span_ts: Transform,
    /// The units per em of the font the glyph belongs to.
    units_per_em: u16,
    /// The font size the glyph should be scaled to.
    font_size: f32,
    /// The ID of the glyph.
    pub id: GlyphId,
    /// The text from the original string that corresponds to that glyph.
    pub text: String,
    /// The font the glyph should be taken from. Its data is available via
    /// [`Tree::font`](crate::Tree::font).
    pub font: FontKey,
}

impl PositionedGlyph {
    /// Returns the font size for this glyph.
    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    /// Returns the transform of glyph.
    pub fn transform(&self) -> Transform {
        let sx = self.font_size / self.units_per_em as f32;

        self.span_ts
            .pre_concat(self.cluster_ts)
            .pre_concat(self.glyph_ts)
            .pre_concat(Transform::from_scale(sx, sx))
    }

    /// Returns the transform of glyph, assuming that an outline
    /// glyph is being used (i.e. from the `glyf` or `CFF/CFF2` table).
    pub fn outline_transform(&self) -> Transform {
        // Outlines are mirrored by default.
        self.transform()
            .pre_concat(Transform::from_scale(1.0, -1.0))
    }

    /// Returns the transform for the glyph, assuming that a CBTD-based raster glyph
    /// is being used.
    pub fn cbdt_transform(&self, x: f32, y: f32, pixels_per_em: f32) -> Transform {
        self.transform()
            .pre_concat(Transform::from_scale(
                self.units_per_em as f32 / pixels_per_em,
                self.units_per_em as f32 / pixels_per_em,
            ))
            // Right now, the top-left corner of the image would be placed in
            // on the "text cursor", but we want the bottom-left corner to be there,
            // so we need to shift it up and also apply the x/y offset.
            .pre_translate(x, -y)
    }

    /// Returns the transform for the glyph, assuming that a sbix-based raster glyph
    /// is being used.
    pub fn sbix_transform(
        &self,
        x: f32,
        y: f32,
        bearing_x: f32,
        bearing_y: f32,
        pixels_per_em: f32,
        height: f32,
    ) -> Transform {
        self.transform()
            .pre_translate(bearing_x, -bearing_y)
            .pre_concat(Transform::from_scale(
                self.units_per_em as f32 / pixels_per_em,
                self.units_per_em as f32 / pixels_per_em,
            ))
            // Right now, the top-left corner of the image would be placed in
            // on the "text cursor", but we want the bottom-left corner to be there,
            // so we need to shift it up and also apply the x/y offset.
            .pre_translate(x, -height - y)
    }

    /// Returns the transform for the glyph, assuming that an SVG glyph is
    /// being used.
    pub fn svg_transform(&self) -> Transform {
        self.transform()
    }

    /// Returns the transform for the glyph, assuming that a COLR glyph is
    /// being used.
    pub fn colr_transform(&self) -> Transform {
        self.outline_transform()
    }
}

/// A span contains a number of layouted glyphs that share the same fill, stroke, paint order and
/// visibility.
#[derive(Clone, Debug)]
pub struct Span {
    /// The fill of the span.
    pub fill: Option<Fill>,
    /// The stroke of the span.
    pub stroke: Option<Stroke>,
    /// The paint order of the span.
    pub paint_order: PaintOrder,
    /// The font size of the span.
    pub font_size: NonZeroPositiveF32,
    /// Font variation settings for variable fonts.
    pub variations: Vec<crate::FontVariation>,
    /// Font optical sizing mode.
    pub font_optical_sizing: crate::FontOpticalSizing,
    /// The visibility of the span.
    pub visible: bool,
    /// The glyphs that make up the span.
    pub positioned_glyphs: Vec<PositionedGlyph>,
    /// An underline text decoration of the span.
    /// Needs to be rendered before all glyphs.
    pub underline: Option<Box<Path>>,
    /// An overline text decoration of the span.
    /// Needs to be rendered before all glyphs.
    pub overline: Option<Box<Path>>,
    /// A line-through text decoration of the span.
    /// Needs to be rendered after all glyphs.
    pub line_through: Option<Box<Path>>,
}

#[derive(Clone, Debug)]
struct GlyphCluster {
    char_idx: usize,
    span_idx: usize,
    codepoint: char,
    width: f32,
    advance: f32,
    text_length_spacing: f32,
    ascent: f32,
    descent: f32,
    has_relative_shift: bool,
    glyphs: Vec<PositionedGlyph>,
    transform: Transform,
    path_transform: Transform,
    visible: bool,
}

impl GlyphCluster {
    pub(crate) fn height(&self) -> f32 {
        self.ascent - self.descent
    }

    pub(crate) fn transform(&self) -> Transform {
        self.path_transform.post_concat(self.transform)
    }
}

pub(crate) fn layout_text(
    text_node: &Text,
    resolver: &dyn FontResolver,
    fonts: &mut FontCache,
    shaping: &mut ShapingContext,
) -> Option<(Vec<Span>, NonZeroRect)> {
    for chunk in &text_node.chunks {
        for span in &chunk.spans {
            if !fonts.resolved.contains_key(&span.font) {
                let Some(key) = resolver.select_font(&span.font) else {
                    log::warn!(
                        "No match for '{}' font-family.",
                        span.font
                            .families
                            .iter()
                            .map(|f| f.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    continue;
                };

                if let Some(font) = resolve_font(key, &span.font.variations, resolver, fonts) {
                    fonts.resolved.insert(span.font.clone(), Arc::new(font));
                }
            }
        }
    }

    let mut spans = Vec::with_capacity(text_node.chunks.iter().map(|c| c.spans.len()).sum());
    let mut char_offset = 0;
    let mut last_x = 0.0;
    let mut last_y = 0.0;
    let mut bbox = BBox::default();
    for chunk in &text_node.chunks {
        let (x, y) = match chunk.text_flow {
            TextFlow::Linear => (chunk.x.unwrap_or(last_x), chunk.y.unwrap_or(last_y)),
            TextFlow::Path(_) => (0.0, 0.0),
        };

        let mut clusters = process_chunk(chunk, resolver, fonts, shaping, text_node);
        if clusters.is_empty() {
            char_offset += chunk.text.chars().count();
            continue;
        }

        apply_writing_mode(text_node.writing_mode, &mut clusters);
        apply_letter_spacing(chunk, &mut clusters);
        apply_word_spacing(chunk, &mut clusters);

        apply_length_adjust(chunk, &mut clusters);
        let mut curr_pos = resolve_clusters_positions(
            text_node,
            chunk,
            char_offset,
            text_node.writing_mode,
            &fonts.resolved,
            &mut clusters,
        );

        let mut text_ts = Transform::default();
        if text_node.writing_mode == WritingMode::TopToBottom {
            if let TextFlow::Linear = chunk.text_flow {
                text_ts = text_ts.pre_rotate_at(90.0, x, y);
            }
        }

        for (span_idx, span) in chunk.spans.iter().enumerate() {
            let font = match fonts.resolved.get(&span.font) {
                Some(v) => v,
                None => continue,
            };

            let decoration_spans = collect_decoration_spans(span_idx, &clusters);

            let mut span_ts = text_ts;
            span_ts = span_ts.pre_translate(x, y);
            if let TextFlow::Linear = chunk.text_flow {
                let shift = resolve_baseline(span, font, text_node.writing_mode);

                // In case of a horizontal flow, shift transform and not clusters,
                // because clusters can be rotated and an additional shift will lead
                // to invalid results.
                span_ts = span_ts.pre_translate(0.0, shift);
            }

            let mut underline = None;
            let mut overline = None;
            let mut line_through = None;

            if let Some(decoration) = span.decoration.underline.clone() {
                // TODO: No idea what offset should be used for top-to-bottom layout.
                // There is
                // https://www.w3.org/TR/css-text-decor-3/#text-underline-position-property
                // but it doesn't go into details.
                let offset = match text_node.writing_mode {
                    WritingMode::LeftToRight => -font.underline_position(span.font_size.get()),
                    WritingMode::TopToBottom => font.height(span.font_size.get()) / 2.0,
                };

                if let Some(path) =
                    convert_decoration(offset, span, font, decoration, &decoration_spans, span_ts)
                {
                    bbox = bbox.expand(path.data.bounds());
                    underline = Some(Box::new(path));
                }
            }

            if let Some(decoration) = span.decoration.overline.clone() {
                let offset = match text_node.writing_mode {
                    WritingMode::LeftToRight => -font.ascent(span.font_size.get()),
                    WritingMode::TopToBottom => -font.height(span.font_size.get()) / 2.0,
                };

                if let Some(path) =
                    convert_decoration(offset, span, font, decoration, &decoration_spans, span_ts)
                {
                    bbox = bbox.expand(path.data.bounds());
                    overline = Some(Box::new(path));
                }
            }

            if let Some(decoration) = span.decoration.line_through.clone() {
                let offset = match text_node.writing_mode {
                    WritingMode::LeftToRight => -font.line_through_position(span.font_size.get()),
                    WritingMode::TopToBottom => 0.0,
                };

                if let Some(path) =
                    convert_decoration(offset, span, font, decoration, &decoration_spans, span_ts)
                {
                    bbox = bbox.expand(path.data.bounds());
                    line_through = Some(Box::new(path));
                }
            }

            let mut fill = span.fill.clone();
            if let Some(ref mut fill) = fill {
                // The `fill-rule` should be ignored.
                // https://www.w3.org/TR/SVG2/text.html#TextRenderingOrder
                //
                // 'Since the fill-rule property does not apply to SVG text elements,
                // the specific order of the subpaths within the equivalent path does not matter.'
                fill.rule = FillRule::NonZero;
            }

            if let Some((span_fragments, span_bbox)) = convert_span(span_idx, &clusters, span_ts) {
                bbox = bbox.expand(span_bbox);

                let positioned_glyphs = span_fragments
                    .into_iter()
                    .flat_map(|mut gc| {
                        let cluster_ts = gc.transform();
                        gc.glyphs.iter_mut().for_each(|pg| {
                            pg.cluster_ts = cluster_ts;
                            pg.span_ts = span_ts;
                        });
                        gc.glyphs
                    })
                    .collect();

                spans.push(Span {
                    fill,
                    stroke: span.stroke.clone(),
                    paint_order: span.paint_order,
                    font_size: span.font_size,
                    variations: span.font.variations.clone(),
                    font_optical_sizing: span.font_optical_sizing,
                    visible: span.visible,
                    positioned_glyphs,
                    underline,
                    overline,
                    line_through,
                });
            }
        }

        char_offset += chunk.text.chars().count();

        if text_node.writing_mode == WritingMode::TopToBottom {
            if let TextFlow::Linear = chunk.text_flow {
                std::mem::swap(&mut curr_pos.0, &mut curr_pos.1);
            }
        }

        last_x = x + curr_pos.0;
        last_y = y + curr_pos.1;
    }

    let bbox = bbox.to_non_zero_rect()?;

    Some((spans, bbox))
}

fn convert_span(
    span_idx: usize,
    clusters: &[GlyphCluster],
    text_ts: Transform,
) -> Option<(Vec<GlyphCluster>, NonZeroRect)> {
    let mut span_clusters = vec![];
    let mut bboxes_builder = tiny_skia_path::PathBuilder::new();

    for cluster in clusters {
        if !cluster.visible || cluster.span_idx != span_idx {
            continue;
        }

        span_clusters.push(cluster.clone());

        let mut advance = cluster.advance;
        if advance <= 0.0 {
            advance = 1.0;
        }

        // We have to calculate text bbox using font metrics and not glyph shape.
        if let Some(r) = NonZeroRect::from_xywh(0.0, -cluster.ascent, advance, cluster.height()) {
            if let Some(r) = r.transform(cluster.transform()) {
                bboxes_builder.push_rect(r.to_rect());
            }
        }
    }

    let mut bboxes = bboxes_builder.finish()?;
    bboxes = bboxes.transform(text_ts)?;
    let bbox = bboxes.compute_tight_bounds()?.to_non_zero_rect()?;

    Some((span_clusters, bbox))
}

fn collect_decoration_spans(span_idx: usize, clusters: &[GlyphCluster]) -> Vec<DecorationSpan> {
    let mut spans = Vec::new();

    let mut started = false;
    let mut width = 0.0;
    let mut transform = Transform::default();

    for cluster in clusters {
        if cluster.span_idx == span_idx {
            if started && cluster.has_relative_shift {
                started = false;
                spans.push(DecorationSpan { width, transform });
            }

            if !started {
                width = cluster.advance;
                started = true;
                transform = cluster.transform;
            } else {
                width += cluster.advance;
            }
        } else if started {
            spans.push(DecorationSpan { width, transform });
            started = false;
        }
    }

    if started {
        spans.push(DecorationSpan { width, transform });
    }

    spans
}

pub(crate) fn convert_decoration(
    dy: f32,
    span: &TextSpan,
    font: &ResolvedFont,
    mut decoration: TextDecorationStyle,
    decoration_spans: &[DecorationSpan],
    transform: Transform,
) -> Option<Path> {
    debug_assert!(!decoration_spans.is_empty());

    let thickness = font.underline_thickness(span.font_size.get());

    let mut builder = tiny_skia_path::PathBuilder::new();
    for dec_span in decoration_spans {
        let rect = match NonZeroRect::from_xywh(0.0, -thickness / 2.0, dec_span.width, thickness) {
            Some(v) => v,
            None => {
                log::warn!("a decoration span has a malformed bbox");
                continue;
            }
        };

        let ts = dec_span.transform.pre_translate(0.0, dy);

        let mut path = tiny_skia_path::PathBuilder::from_rect(rect.to_rect());
        path = match path.transform(ts) {
            Some(v) => v,
            None => continue,
        };

        builder.push_path(&path);
    }

    let mut path_data = builder.finish()?;
    path_data = path_data.transform(transform)?;

    Some(Path::new(
        Box::default(),
        span.visible,
        decoration.fill.take(),
        decoration.stroke.take(),
        decoration.paint_order,
        ShapeRendering::default(),
        Arc::new(path_data),
        Transform::default(),
    ))
}

/// A text decoration span.
///
/// Basically a horizontal line, that will be used for underline, overline and line-through.
/// It doesn't have a height, since it depends on the Font metrics.
#[derive(Clone, Copy)]
pub(crate) struct DecorationSpan {
    pub(crate) width: f32,
    pub(crate) transform: Transform,
}

/// Resolves clusters positions.
///
/// Mainly sets the `transform` property.
///
/// Returns the last text position. The next text chunk should start from that position.
fn resolve_clusters_positions(
    text: &Text,
    chunk: &TextChunk,
    char_offset: usize,
    writing_mode: WritingMode,
    fonts_cache: &FontsCache,
    clusters: &mut [GlyphCluster],
) -> (f32, f32) {
    match chunk.text_flow {
        TextFlow::Linear => {
            resolve_clusters_positions_horizontal(text, chunk, char_offset, writing_mode, clusters)
        }
        TextFlow::Path(ref path) => resolve_clusters_positions_path(
            text,
            chunk,
            char_offset,
            path,
            writing_mode,
            fonts_cache,
            clusters,
        ),
    }
}

fn clusters_length(clusters: &[GlyphCluster]) -> f32 {
    clusters.iter().fold(0.0, |w, cluster| w + cluster.advance)
}

fn resolve_relative_shifts(
    text: &Text,
    offset: usize,
    clusters: &[GlyphCluster],
) -> (Vec<(f32, f32)>, Vec<usize>) {
    // `dx` and `dy` shift a character and all the characters after it in logical order,
    // while the clusters are in visual order, which differs in right-to-left text.
    let mut logical_order: Vec<usize> = (0..clusters.len()).collect();
    logical_order.sort_by_key(|&i| clusters[i].char_idx);

    let mut shifts = vec![(0.0, 0.0); clusters.len()];
    let (mut shift_x, mut shift_y) = (0.0, 0.0);
    for &i in &logical_order {
        let cp = offset + clusters[i].char_idx;
        shift_x += text.dx.get(cp).cloned().unwrap_or(0.0);
        shift_y += text.dy.get(cp).cloned().unwrap_or(0.0);
        shifts[i] = (shift_x, shift_y);
    }

    (shifts, logical_order)
}

fn resolve_clusters_positions_horizontal(
    text: &Text,
    chunk: &TextChunk,
    offset: usize,
    writing_mode: WritingMode,
    clusters: &mut [GlyphCluster],
) -> (f32, f32) {
    let (mut shifts, logical_order) = resolve_relative_shifts(text, offset, clusters);
    let first = logical_order[0];
    let last = logical_order[logical_order.len() - 1];

    // Vertical text is laid out horizontally and rotated by 90 degrees afterwards.
    if writing_mode == WritingMode::TopToBottom {
        for shift in &mut shifts {
            *shift = (shift.1, -shift.0);
        }
    }

    for i in 1..clusters.len() {
        if shifts[i] != shifts[i - 1] {
            clusters[i].has_relative_shift = true;
        }
    }

    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut advance = 0.0;
    for (cluster, (shift_x, _)) in clusters.iter().zip(&shifts) {
        let start = advance + shift_x;
        let end = start + cluster.advance - cluster.text_length_spacing;
        left = left.min(start).min(end);
        right = right.max(start).max(end);
        advance += cluster.advance;
    }

    // The chunk is placed by its own anchor and direction.
    let direction = chunk_direction(chunk, writing_mode);
    let mut x = shifts[first].0 - left + process_anchor(chunk.anchor, direction, right - left);

    // The text position the next chunk continues from does not depend on the anchor or direction of this
    // chunk: it is where the text would end if it were anchored at its natural start and ran in the
    // direction of the paragraph.
    let flow = match writing_mode {
        WritingMode::LeftToRight => text.direction,
        WritingMode::TopToBottom => Direction::LeftToRight,
    };
    let natural_start =
        shifts[first].0 - left + process_anchor(TextAnchor::Start, flow, right - left);

    for (cluster, (shift_x, shift_y)) in clusters.iter_mut().zip(&shifts) {
        let cp = offset + cluster.char_idx;

        cluster.transform = cluster.transform.pre_translate(x + shift_x, *shift_y);

        if let Some(angle) = text.rotate.get(cp).cloned() {
            if !angle.approx_zero_ulps(4) {
                cluster.transform = cluster.transform.pre_rotate(angle);
                cluster.has_relative_shift = true;
            }
        }

        x += cluster.advance;
    }

    let end_x = match (flow, direction) {
        // Left-to-right text keeps continuing from the end of the anchored chunk. Browsers continue from the
        // end of the unanchored one, which differs for the `middle` and `end` anchors.
        (Direction::LeftToRight, Direction::LeftToRight) => x,
        (Direction::LeftToRight, _) => natural_start + clusters_length(clusters),
        (Direction::RightToLeft, _) => natural_start,
    };
    (end_x + shifts[last].0, shifts[last].1)
}

// Baseline resolving in SVG is a mess.
// Not only it's poorly documented, but as soon as you start mixing
// `dominant-baseline` and `alignment-baseline` each application/browser will produce
// different results.
//
// For now, resvg simply tries to match Chrome's output and not the mythical SVG spec output.
//
// See `alignment_baseline_shift` method comment for more details.
pub(crate) fn resolve_baseline(
    span: &TextSpan,
    font: &ResolvedFont,
    writing_mode: WritingMode,
) -> f32 {
    let mut shift = -resolve_baseline_shift(&span.baseline_shift, font, span.font_size.get());

    // TODO: support vertical layout as well
    if writing_mode == WritingMode::LeftToRight {
        if span.alignment_baseline == AlignmentBaseline::Auto
            || span.alignment_baseline == AlignmentBaseline::Baseline
        {
            shift += font.dominant_baseline_shift(span.dominant_baseline, span.font_size.get());
        } else {
            shift += font.alignment_baseline_shift(span.alignment_baseline, span.font_size.get());
        }
    }

    shift
}

fn resolve_baseline_shift(baselines: &[BaselineShift], font: &ResolvedFont, font_size: f32) -> f32 {
    let mut shift = 0.0;
    for baseline in baselines.iter().rev() {
        match baseline {
            BaselineShift::Baseline => {}
            BaselineShift::Subscript => shift -= font.subscript_offset(font_size),
            BaselineShift::Superscript => shift += font.superscript_offset(font_size),
            BaselineShift::Number(n) => shift += n,
        }
    }

    shift
}

fn resolve_clusters_positions_path(
    text: &Text,
    chunk: &TextChunk,
    char_offset: usize,
    path: &TextPath,
    writing_mode: WritingMode,
    fonts_cache: &FontsCache,
    clusters: &mut [GlyphCluster],
) -> (f32, f32) {
    let mut last_x = 0.0;
    let mut last_y = 0.0;

    let (shifts, _) = resolve_relative_shifts(text, char_offset, clusters);

    // In the text path mode, chunk's x/y coordinates provide an additional offset along the path.
    // The X coordinate is used in a horizontal mode, and Y in vertical.
    let chunk_offset = match writing_mode {
        WritingMode::LeftToRight => chunk.x.unwrap_or(0.0),
        WritingMode::TopToBottom => chunk.y.unwrap_or(0.0),
    };

    let start_offset = chunk_offset
        + path.start_offset
        + process_anchor(
            chunk.anchor,
            chunk_direction(chunk, writing_mode),
            clusters_length(clusters),
        );

    let normals = collect_normals(text, clusters, &shifts, &path.path, start_offset);
    for ((cluster, normal), (_, dy)) in clusters.iter_mut().zip(normals).zip(shifts) {
        let (x, y, angle) = match normal {
            Some(normal) => (normal.x, normal.y, normal.angle),
            None => {
                // Hide clusters that are outside the text path.
                cluster.visible = false;
                continue;
            }
        };

        // We have to break a decoration line for each cluster during text-on-path.
        cluster.has_relative_shift = true;

        let orig_ts = cluster.transform;

        // Clusters should be rotated by the x-midpoint x baseline position.
        let half_width = cluster.width / 2.0;
        cluster.transform = Transform::default();
        cluster.transform = cluster.transform.pre_translate(x - half_width, y);
        cluster.transform = cluster.transform.pre_rotate_at(angle, half_width, 0.0);

        let cp = char_offset + cluster.char_idx;

        let span = &chunk.spans[cluster.span_idx];
        let baseline_shift = fonts_cache
            .get(&span.font)
            .map_or(0.0, |font| -resolve_baseline(span, font, writing_mode));

        // Shift only by `dy` since we already applied `dx`
        // during offset along the path calculation.
        if !dy.approx_zero_ulps(4) || !baseline_shift.approx_zero_ulps(4) {
            let shift = kurbo::Vec2::new(0.0, (dy - baseline_shift) as f64);
            cluster.transform = cluster
                .transform
                .pre_translate(shift.x as f32, shift.y as f32);
        }

        if let Some(angle) = text.rotate.get(cp).cloned() {
            if !angle.approx_zero_ulps(4) {
                cluster.transform = cluster.transform.pre_rotate(angle);
            }
        }

        // The possible `lengthAdjust` transform should be applied after text-on-path positioning.
        cluster.transform = cluster.transform.pre_concat(orig_ts);

        last_x = x + cluster.advance;
        last_y = y;
    }

    (last_x, last_y)
}

/// The shift from the chunk position to the start of the text.
///
/// `start` and `end` follow the direction of the chunk: right-to-left text ends at a `start` anchor.
pub(crate) fn process_anchor(a: TextAnchor, direction: Direction, text_width: f32) -> f32 {
    match (a, direction) {
        (TextAnchor::Start, Direction::LeftToRight) | (TextAnchor::End, Direction::RightToLeft) => {
            0.0 // Nothing.
        }
        (TextAnchor::Middle, _) => -text_width / 2.0,
        (TextAnchor::End, Direction::LeftToRight) | (TextAnchor::Start, Direction::RightToLeft) => {
            -text_width
        }
    }
}

/// The direction of a chunk: `direction` does not apply to a vertical writing mode.
fn chunk_direction(chunk: &TextChunk, writing_mode: WritingMode) -> Direction {
    match writing_mode {
        WritingMode::LeftToRight => chunk.direction,
        WritingMode::TopToBottom => Direction::LeftToRight,
    }
}

pub(crate) struct PathNormal {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) angle: f32,
}

fn collect_normals(
    text: &Text,
    clusters: &[GlyphCluster],
    shifts: &[(f32, f32)],
    path: &tiny_skia_path::Path,
    offset: f32,
) -> Vec<Option<PathNormal>> {
    let mut offsets = Vec::with_capacity(clusters.len());
    let mut normals = Vec::with_capacity(clusters.len());
    {
        let mut advance = offset;
        for (cluster, (shift_x, _)) in clusters.iter().zip(shifts) {
            // Clusters should be rotated by the x-midpoint x baseline position.
            let half_width = cluster.width / 2.0;

            let offset = advance + shift_x + half_width;

            // Clusters outside the path have no normals.
            if offset < 0.0 {
                normals.push(None);
            }

            offsets.push(offset as f64);
            advance += cluster.advance;
        }
    }

    let mut prev_mx = path.points()[0].x;
    let mut prev_my = path.points()[0].y;
    let mut prev_x = prev_mx;
    let mut prev_y = prev_my;

    fn create_curve_from_line(px: f32, py: f32, x: f32, y: f32) -> kurbo::CubicBez {
        let line = kurbo::Line::new(
            kurbo::Point::new(px as f64, py as f64),
            kurbo::Point::new(x as f64, y as f64),
        );
        let p1 = line.eval(0.33);
        let p2 = line.eval(0.66);
        kurbo::CubicBez {
            p0: line.p0,
            p1,
            p2,
            p3: line.p1,
        }
    }

    let mut length: f64 = 0.0;
    for seg in path.segments() {
        let curve = match seg {
            tiny_skia_path::PathSegment::MoveTo(p) => {
                prev_mx = p.x;
                prev_my = p.y;
                prev_x = p.x;
                prev_y = p.y;
                continue;
            }
            tiny_skia_path::PathSegment::LineTo(p) => {
                create_curve_from_line(prev_x, prev_y, p.x, p.y)
            }
            tiny_skia_path::PathSegment::QuadTo(p1, p) => kurbo::QuadBez {
                p0: kurbo::Point::new(prev_x as f64, prev_y as f64),
                p1: kurbo::Point::new(p1.x as f64, p1.y as f64),
                p2: kurbo::Point::new(p.x as f64, p.y as f64),
            }
            .raise(),
            tiny_skia_path::PathSegment::CubicTo(p1, p2, p) => kurbo::CubicBez {
                p0: kurbo::Point::new(prev_x as f64, prev_y as f64),
                p1: kurbo::Point::new(p1.x as f64, p1.y as f64),
                p2: kurbo::Point::new(p2.x as f64, p2.y as f64),
                p3: kurbo::Point::new(p.x as f64, p.y as f64),
            },
            tiny_skia_path::PathSegment::Close => {
                create_curve_from_line(prev_x, prev_y, prev_mx, prev_my)
            }
        };

        let arclen_accuracy = {
            let base_arclen_accuracy = 0.05;
            // Accuracy depends on a current scale.
            // When we have a tiny path scaled by a large value,
            // we have to increase out accuracy accordingly.
            let (sx, sy) = text.abs_transform.get_scale();
            // 1.0 acts as a threshold to prevent division by 0 and/or low accuracy.
            base_arclen_accuracy / (sx * sy).sqrt().clamp(1.0, 1e6)
        };

        let curve_len = curve.arclen(arclen_accuracy as f64);

        for offset in &offsets[normals.len()..] {
            if *offset >= length && *offset <= length + curve_len {
                let mut offset = curve.inv_arclen(offset - length, arclen_accuracy as f64);
                // some rounding error may occur, so we give offset a little tolerance
                debug_assert!((-1.0e-3..=1.0 + 1.0e-3).contains(&offset));
                offset = offset.clamp(0.0, 1.0);

                let pos = curve.eval(offset);
                let d = curve.deriv().eval(offset);
                let d = kurbo::Vec2::new(-d.y, d.x); // tangent
                let angle = d.atan2().to_degrees() - 90.0;

                normals.push(Some(PathNormal {
                    x: pos.x as f32,
                    y: pos.y as f32,
                    angle: angle as f32,
                }));

                if normals.len() == offsets.len() {
                    break;
                }
            }
        }

        length += curve_len;
        prev_x = curve.p3.x as f32;
        prev_y = curve.p3.y as f32;
    }

    // If path ended and we still have unresolved normals - set them to `None`.
    for _ in 0..(offsets.len() - normals.len()) {
        normals.push(None);
    }

    normals
}

#[derive(Default)]
pub(crate) struct ShapingContext {
    analyzer: parley_engine::Analyzer,
    analysis: parley_engine::Analysis,
    shaper: parley_engine::Shaper,
    shaped: parley_engine::ShapedText,
}

#[derive(PartialEq)]
struct SpanShapeOptions {
    font_size: f32,
    features: Vec<parlance::FontFeature>,
    variations: Vec<parlance::FontVariation>,
}

impl SpanShapeOptions {
    fn new(span: &TextSpan) -> Self {
        use parlance::{FontFeature, FontVariation, Tag};

        let mut features = Vec::new();
        if span.small_caps {
            features.push(FontFeature::new(Tag::new(b"smcp"), 1));
        }
        if !span.apply_kerning {
            features.push(FontFeature::new(Tag::new(b"kern"), 0));
        }
        features.extend(
            span.font_features.iter().map(|f| {
                FontFeature::new(Tag::new(&f.tag), f.value.try_into().unwrap_or(u16::MAX))
            }),
        );

        let font_size = span.font_size.get();
        let variations =
            with_optical_sizing(&span.font.variations, span.font_optical_sizing, font_size)
                .map(|v| FontVariation::new(Tag::new(&v.tag), v.value))
                .collect();

        Self {
            font_size,
            features,
            variations,
        }
    }

    fn shape_options(&self) -> parley_engine::ShapeOptions<'_> {
        parley_engine::ShapeOptions {
            font_size: self.font_size,
            point_size: self.font_size,
            language: None,
            features: &self.features,
            variations: &self.variations,
        }
    }
}

fn process_chunk(
    chunk: &TextChunk,
    resolver: &dyn FontResolver,
    fonts: &mut FontCache,
    ctx: &mut ShapingContext,
    text_node: &Text,
) -> Vec<GlyphCluster> {
    use parley_engine::itemize::Item;
    use parley_engine::{AnalysisDataSources, AnalysisOptions, BaseDirection};

    let chunk_text = chunk.text.as_str();
    if chunk_text.is_empty() {
        return Vec::new();
    }

    let styles: Vec<_> = chunk
        .spans
        .iter()
        .map(|span| FontStyle {
            font: &span.font,
            resolved: fonts.resolved.get(&span.font).cloned(),
            chosen: Vec::new(),
        })
        .collect();
    let Some(default_font) = styles.iter().find_map(|style| style.resolved.clone()) else {
        return Vec::new();
    };

    let mut chunk_styles = Vec::with_capacity(chunk_text.len());
    for (span_idx, span) in chunk.spans.iter().enumerate() {
        let Ok(style_index) = u16::try_from(span_idx) else {
            log::warn!("Text chunks with more than 65536 spans are not supported.");
            return Vec::new();
        };
        let char_count = chunk_text[span.start..span.end].chars().count();
        chunk_styles.extend(std::iter::repeat_n(style_index, char_count));
    }

    // The bidi algorithm runs once for the whole chunk. Its base level is the `direction` of the
    // `text` element, and each `unicode-bidi` scope adds the Unicode formatting characters CSS
    // maps it to. Those characters are only analysed and shaped: their clusters are left out, and
    // positions count characters of the chunk text. A vertical writing mode ignores both.
    let horizontal = text_node.writing_mode == WritingMode::LeftToRight;
    let base_direction = match text_node.direction {
        Direction::RightToLeft if horizontal => BaseDirection::Rtl,
        _ => BaseDirection::Ltr,
    };
    let events: &[BidiEvent] = if horizontal { &chunk.bidi } else { &[] };
    let controlled = with_bidi_controls(chunk_text, events);
    let (text, chunk_chars) = match &controlled {
        Some((text, chars)) => (text.as_str(), Some(chars.as_slice())),
        None => (chunk_text, None),
    };
    let style_indices: Vec<u16> = match chunk_chars {
        None => chunk_styles,
        // A formatting character takes the style of the character after it, or before it at the end.
        Some(chars) => {
            let mut next = None;
            let mut styles: Vec<u16> = chars
                .iter()
                .rev()
                .map(|c| {
                    if let Some(c) = c {
                        next = chunk_styles.get(*c as usize).copied();
                    }
                    next.unwrap_or(u16::MAX)
                })
                .collect();
            styles.reverse();
            let last = styles
                .iter()
                .rev()
                .copied()
                .find(|s| *s != u16::MAX)
                .unwrap_or(0);
            for style in styles.iter_mut().filter(|s| **s == u16::MAX) {
                *style = last;
            }
            styles
        }
    };

    let span_options: Vec<_> = chunk.spans.iter().map(SpanShapeOptions::new).collect();
    let mut items: Vec<Item<'_>> = Vec::new();
    let mut item_options = None;
    for (char_idx, &style_index) in style_indices.iter().enumerate() {
        let options = &span_options[usize::from(style_index)];
        let char_end = char_idx as u32 + 1;
        match items.last_mut() {
            Some(item) if item_options == Some(options) => item.char_end = char_end,
            _ => {
                items.push(Item {
                    char_end,
                    options: options.shape_options(),
                });
                item_options = Some(options);
            }
        }
    }

    let ShapingContext {
        analyzer,
        analysis,
        shaper,
        shaped,
    } = ctx;

    analyzer.analyze(
        text,
        &AnalysisOptions {
            base_direction,
            ..Default::default()
        },
        analysis,
        &AnalysisDataSources::default(),
    );

    let mut ignorables: Vec<char> = text
        .chars()
        .zip(analysis.char_info())
        .filter(|(_, info)| info.is_default_ignorable())
        .map(|(c, _)| c)
        .collect();
    ignorables.sort_unstable();
    ignorables.dedup();

    let mut selection = FontSelection {
        styles,
        default_font,
        ignorables,
        resolver,
        fonts,
        synthesis: parlance::Synthesis::default(),
    };
    shaper.shape_text(
        text,
        analysis,
        &style_indices,
        items,
        &mut selection,
        false,
        shaped,
    );

    let runs = shaped.runs();
    let run_fonts: Vec<_> = runs
        .iter()
        .map(|run| {
            let first = &shaped.characters()[run.characters_range.start as usize];
            selection.chosen_font(
                usize::from(first.style_index),
                shaped.fonts()[run.font_index].font.data.id(),
            )
        })
        .collect();

    let mut atoms = Vec::new();
    for (run_idx, run) in runs.iter().enumerate() {
        let level = run.bidi_level.to_u8();
        let slice = shaped.run_slice(run_idx as u32);
        atoms.extend(slice.atoms_start().map(|atom| (run_idx, atom, level)));
    }
    // A formatting character is a grapheme of its own: its atom is left out before the reordering.
    if let Some(chars) = chunk_chars {
        atoms.retain(|(_, atom, _)| chars[atom.char_range().start as usize].is_some());
    }

    // UAX #9 L1: whitespace at the end of a line takes the paragraph level.
    let paragraph_level = analysis.paragraph_level().to_u8();
    for (_, atom, level) in atoms.iter_mut().rev() {
        if !atom
            .characters()
            .iter()
            .all(|c| c.flags.is_bidi_reset_at_line_end())
        {
            break;
        }
        *level = paragraph_level;
    }
    reorder_visually(&mut atoms, |(_, _, level)| *level);

    let mut clusters = Vec::with_capacity(atoms.len());
    let mut glyphs = Vec::new();
    for (run_idx, atom, _) in atoms {
        let run = &runs[run_idx];
        let slice = shaped.run_slice(run_idx as u32);
        let Some(font) = run_fonts[run_idx] else {
            continue;
        };

        glyphs.clear();
        let mut shaped_clusters = atom.shaped_clusters_range();
        let visual_order = std::iter::from_fn(|| {
            if run.bidi_level.is_rtl() {
                shaped_clusters.next_back()
            } else {
                shaped_clusters.next()
            }
        });
        for idx in visual_order {
            let chars = shaped.shaped_clusters()[idx as usize].chars_range();
            let cluster_text = &text[slice.text_byte_range(chars)];
            for (i, glyph) in slice.shaped_cluster_glyphs(idx).enumerate() {
                // For multi-glyph shaped clusters, we let the first glyph carry the text.
                glyphs.push((glyph, if i == 0 { cluster_text } else { "" }));
            }
        }
        if glyphs.is_empty() {
            continue;
        }

        let char_range = atom.char_range();
        let span_idx = usize::from(shaped.characters()[char_range.start as usize].style_index);
        let char_idx = match chunk_chars {
            Some(chars) => chars[char_range.start as usize].unwrap_or_default() as usize,
            None => char_range.start as usize,
        };
        clusters.push(form_glyph_cluster(
            &glyphs,
            font,
            char_idx,
            span_idx,
            &text[slice.text_byte_range(char_range)],
            chunk.spans[span_idx].font_size.get(),
        ));
    }

    clusters
}

// UAX #9 L2: https://www.unicode.org/reports/tr9/#L2
fn reorder_visually<T>(items: &mut [T], level: impl Fn(&T) -> u8) {
    let Some(highest) = items.iter().map(&level).max() else {
        return;
    };
    let Some(lowest_odd) = items
        .iter()
        .map(&level)
        .filter(|level| level % 2 == 1)
        .min()
    else {
        return;
    };

    for min_level in (lowest_odd..=highest).rev() {
        let mut i = 0;
        while i < items.len() {
            if level(&items[i]) < min_level {
                i += 1;
                continue;
            }

            let start = i;
            while i < items.len() && level(&items[i]) >= min_level {
                i += 1;
            }
            items[start..i].reverse();
        }
    }
}

struct FontStyle<'a> {
    font: &'a Font,
    resolved: Option<Arc<ResolvedFont>>,
    chosen: Vec<Arc<ResolvedFont>>,
}

struct FontSelection<'a> {
    styles: Vec<FontStyle<'a>>,
    default_font: Arc<ResolvedFont>,
    // TODO: remove this after updating to a Parley Engine version that includes
    // <https://github.com/linebender/parley/pull/1030>.
    ignorables: Vec<char>,
    resolver: &'a dyn FontResolver,
    fonts: &'a mut FontCache,
    synthesis: parlance::Synthesis,
}

impl FontSelection<'_> {
    fn covers(&self, font: &ResolvedFont, c: char) -> bool {
        self.ignorables.binary_search(&c).is_ok()
            || self
                .fonts
                .get_ref(font.key)
                .is_some_and(|loaded| loaded.covers(c))
    }

    fn coverage(
        &self,
        font: &ResolvedFont,
        cluster: &mut parley_engine::shape::CharCluster,
    ) -> parley_engine::shape::Coverage {
        cluster.calculate_coverage(|c| self.covers(font, c))
    }

    fn choose(
        &mut self,
        style_idx: usize,
        cluster: &mut parley_engine::shape::CharCluster,
    ) -> Arc<ResolvedFont> {
        let font = self.styles[style_idx].font;
        let Some(primary) = self.styles[style_idx].resolved.clone() else {
            // Text whose font failed to resolve is not rendered and only contributes advances.
            return self.default_font.clone();
        };

        let mut best = primary.clone();
        let mut best_coverage = self.coverage(&primary, cluster);
        if best_coverage.is_complete() {
            return best;
        }

        let missing: Vec<char> = cluster
            .chars()
            .iter()
            .filter(|c| c.contributes_to_shaping && !self.covers(&primary, c.ch))
            .map(|c| c.ch)
            .collect();
        for c in missing {
            let Some(fallback) = self.fallback(font, primary.key, c) else {
                continue;
            };
            let coverage = self.coverage(&fallback, cluster);
            if coverage > best_coverage {
                best = fallback;
                best_coverage = coverage;
                if best_coverage.is_complete() {
                    break;
                }
            }
        }

        best
    }

    fn fallback(&mut self, font: &Font, primary: FontKey, c: char) -> Option<Arc<ResolvedFont>> {
        if let Some(fallback) = self.fonts.fallbacks.get(font).and_then(|f| f.get(&c)) {
            return fallback.clone();
        }

        let fallback = self
            .resolver
            .select_fallback(c, font, &[primary])
            .filter(|fallback| *fallback != primary)
            .and_then(|fallback| {
                resolve_font(fallback, &font.variations, self.resolver, self.fonts)
            })
            .map(Arc::new);
        self.fonts
            .fallbacks
            .entry(font.clone())
            .or_default()
            .insert(c, fallback.clone());
        fallback
    }

    fn chosen_font(&self, style_idx: usize, blob_id: u64) -> Option<&ResolvedFont> {
        self.styles[style_idx]
            .chosen
            .iter()
            .find(|font| {
                self.fonts
                    .get_ref(font.key)
                    .is_some_and(|loaded| loaded.blob_id() == blob_id)
            })
            .map(|font| &**font)
    }
}

impl parley_engine::FontSelector for &mut FontSelection<'_> {
    fn select_font(
        &mut self,
        _: &parley_engine::itemize::Segment,
        _: &parley_engine::ShapeOptions<'_>,
        cluster: &mut parley_engine::shape::CharCluster,
    ) -> Option<parley_engine::FontInstanceRef<'_>> {
        let style_idx = usize::from(cluster.style_index());
        let font = self.choose(style_idx, cluster);
        let chosen = &mut self.styles[style_idx].chosen;
        if !chosen.iter().any(|chosen| Arc::ptr_eq(chosen, &font)) {
            chosen.push(font.clone());
        }
        let loaded = self.fonts.get_ref(font.key)?;
        Some(loaded.shaping_font(&self.synthesis))
    }
}

fn apply_length_adjust(chunk: &TextChunk, clusters: &mut [GlyphCluster]) {
    let is_horizontal = matches!(chunk.text_flow, TextFlow::Linear);

    for (span_idx, span) in chunk.spans.iter().enumerate() {
        let target_width = match span.text_length {
            Some(v) => v,
            None => continue,
        };

        let mut width = 0.0;
        let cluster_indexes: Vec<usize> = clusters
            .iter()
            .enumerate()
            .filter(|(_, cluster)| cluster.span_idx == span_idx)
            .map(|(i, _)| i)
            .collect();

        for i in &cluster_indexes {
            // Use the original cluster `width` and not `advance`.
            // This method essentially discards any `word-spacing` and `letter-spacing`.
            width += clusters[*i].width;
        }

        if cluster_indexes.is_empty() {
            continue;
        }

        if span.length_adjust == LengthAdjust::Spacing {
            let factor = if cluster_indexes.len() > 1 {
                (target_width - width) / (cluster_indexes.len() - 1) as f32
            } else {
                0.0
            };

            for i in cluster_indexes {
                clusters[i].advance = clusters[i].width + factor;
                clusters[i].text_length_spacing = factor;
            }
        } else {
            let factor = target_width / width;
            // Prevent multiplying by zero.
            if factor < 0.001 {
                continue;
            }

            for i in cluster_indexes {
                clusters[i].transform = clusters[i].transform.pre_scale(factor, 1.0);

                // Technically just a hack to support the current text-on-path algorithm.
                if !is_horizontal {
                    clusters[i].advance *= factor;
                    clusters[i].width *= factor;
                }
            }
        }
    }
}

/// Rotates clusters according to
/// [Unicode Vertical_Orientation Property](https://www.unicode.org/reports/tr50/tr50-19.html).
fn apply_writing_mode(writing_mode: WritingMode, clusters: &mut [GlyphCluster]) {
    if writing_mode != WritingMode::TopToBottom {
        return;
    }

    for cluster in clusters {
        let orientation = unicode_vo::char_orientation(cluster.codepoint);
        if orientation == unicode_vo::Orientation::Upright {
            let mut ts = Transform::default();
            // Position glyph in the center of vertical axis.
            ts = ts.pre_translate(0.0, (cluster.ascent + cluster.descent) / 2.0);
            // Rotate by 90 degrees in the center.
            ts = ts.pre_rotate_at(
                -90.0,
                cluster.width / 2.0,
                -(cluster.ascent + cluster.descent) / 2.0,
            );

            cluster.path_transform = ts;

            // Move "baseline" to the middle and make height equal to width.
            cluster.ascent = cluster.width / 2.0;
            cluster.descent = -cluster.width / 2.0;
        } else {
            // Could not find a spec that explains this,
            // but this is how other applications are shifting the "rotated" characters
            // in the top-to-bottom mode.
            cluster.transform = cluster
                .transform
                .pre_translate(0.0, (cluster.ascent + cluster.descent) / 2.0);
        }
    }
}

/// Applies the `letter-spacing` property to a text chunk clusters.
///
/// [In the CSS spec](https://www.w3.org/TR/css-text-3/#letter-spacing-property).
fn apply_letter_spacing(chunk: &TextChunk, clusters: &mut [GlyphCluster]) {
    // At least one span should have a non-zero spacing.
    if !chunk
        .spans
        .iter()
        .any(|span| !span.letter_spacing.approx_zero_ulps(4))
    {
        return;
    }

    let num_clusters = clusters.len();
    for (i, cluster) in clusters.iter_mut().enumerate() {
        // Spacing must be applied only to characters that belongs to the script
        // that supports spacing.
        // We are checking only the first code point, since it should be enough.
        // https://www.w3.org/TR/css-text-3/#cursive-tracking
        let script = cluster.codepoint.script();
        if script_supports_letter_spacing(script) {
            let span = &chunk.spans[cluster.span_idx];
            // A space after the last cluster should be ignored,
            // since it affects the bbox and text alignment.
            if i != num_clusters - 1 {
                cluster.advance += span.letter_spacing;
            }

            // If the cluster advance became negative - clear it.
            // This is an UB so we can do whatever we want, and we mimic Chrome's behavior.
            if !cluster.advance.is_valid_length() {
                cluster.width = 0.0;
                cluster.advance = 0.0;
                cluster.glyphs = vec![];
            }
        }
    }
}

/// Applies the `word-spacing` property to a text chunk clusters.
///
/// [In the CSS spec](https://www.w3.org/TR/css-text-3/#propdef-word-spacing).
fn apply_word_spacing(chunk: &TextChunk, clusters: &mut [GlyphCluster]) {
    // At least one span should have a non-zero spacing.
    if !chunk
        .spans
        .iter()
        .any(|span| !span.word_spacing.approx_zero_ulps(4))
    {
        return;
    }

    for cluster in clusters {
        if is_word_separator_characters(cluster.codepoint) {
            // Technically, word spacing 'should be applied half on each
            // side of the character', but it doesn't affect us in any way,
            // so we are ignoring this.
            cluster.advance += chunk.spans[cluster.span_idx].word_spacing;

            // After word spacing, `advance` can be negative.
        }
    }
}

fn form_glyph_cluster(
    glyphs: &[(parley_engine::Glyph, &str)],
    font: &ResolvedFont,
    char_idx: usize,
    span_idx: usize,
    text: &str,
    font_size: f32,
) -> GlyphCluster {
    debug_assert!(!glyphs.is_empty());

    let mut x = 0.0;
    let mut width = 0.0;
    let mut advance = 0.0;

    let mut positioned_glyphs = vec![];

    if glyphs.iter().any(|(glyph, _)| glyph.id == 0) {
        log::warn!("No fonts with glyphs for '{}' were found.", text);
    }

    for (glyph, glyph_text) in glyphs {
        positioned_glyphs.push(PositionedGlyph {
            glyph_ts: Transform::from_translate(x + glyph.x, glyph.y),
            // Will be set later.
            cluster_ts: Transform::default(),
            // Will be set later.
            span_ts: Transform::default(),
            units_per_em: font.units_per_em.get(),
            font_size,
            font: font.key,
            text: glyph_text.to_string(),
            id: GlyphId(glyph.id),
        });

        x += glyph.advance;
        advance += glyph.advance;
        if glyph.advance > width {
            width = glyph.advance;
        }
    }

    GlyphCluster {
        char_idx,
        span_idx,
        codepoint: text.chars().next().unwrap_or_default(),
        width,
        advance,
        text_length_spacing: 0.0,
        ascent: font.ascent(font_size),
        descent: font.descent(font_size),
        has_relative_shift: false,
        transform: Transform::default(),
        path_transform: Transform::default(),
        glyphs: positioned_glyphs,
        visible: true,
    }
}

#[inline(never)]
fn resolve_font(
    key: FontKey,
    variations: &[crate::FontVariation],
    resolver: &dyn FontResolver,
    fonts: &mut FontCache,
) -> Option<ResolvedFont> {
    let font = &fonts
        .load(key, resolver)?
        .instance(variations.iter().copied())
        .font;
    let metrics = font.metrics();

    // Reject fonts with an out-of-range unitsPerEm, like `ttf-parser` did.
    if !(16..=16384).contains(&metrics.raw_units_per_em) {
        return None;
    }
    let units_per_em = NonZeroU16::new(metrics.raw_units_per_em)?;

    let line = metrics.h_line().unwrap_or_default();
    let ascent = line.ascender.to_f32();
    let descent = line.descender.to_f32();

    let x_height = metrics
        .x_height
        .map(|x| x.to_f32())
        .filter(|x| *x > 0.0)
        .and_then(|x| u16::try_from(x.round() as i32).ok())
        .and_then(NonZeroU16::new);
    let x_height = match x_height {
        Some(height) => height,
        None => {
            // If not set - fallback to height * 45%.
            // 45% is what Firefox uses.
            u16::try_from(((ascent - descent) * 0.45).round() as i32)
                .ok()
                .and_then(NonZeroU16::new)?
        }
    };

    let style_metrics = font.style_metrics();

    let line_through_position = match style_metrics.strike_through {
        Some(metrics) => metrics.position.to_f32().round() as i16,
        None => x_height.get() as i16 / 2,
    };

    let (underline_position, underline_thickness) = match style_metrics.underline {
        Some(metrics) => {
            let thickness = u16::try_from(metrics.thickness.to_f32().round() as i32)
                .ok()
                .and_then(NonZeroU16::new)
                .unwrap_or_else(|| NonZeroU16::new(units_per_em.get() / 12).unwrap());

            (metrics.position.to_f32().round() as i16, thickness)
        }
        None => (
            -(units_per_em.get() as i16) / 9,
            NonZeroU16::new(units_per_em.get() / 12).unwrap(),
        ),
    };

    // The defaults from CSS Inline 3: one fifth of the font size for `sub`, one third for `super`.
    let subscript_offset = match style_metrics.subscript {
        Some(metrics) => metrics.y_offset.to_f32().round() as i16,
        None => (units_per_em.get() as f32 / 5.0).round() as i16,
    };
    let superscript_offset = match style_metrics.superscript {
        Some(metrics) => metrics.y_offset.to_f32().round() as i16,
        None => (units_per_em.get() as f32 / 3.0).round() as i16,
    };

    Some(ResolvedFont {
        key,
        units_per_em,
        ascent: ascent.round() as i16,
        descent: descent.round() as i16,
        x_height,
        underline_position,
        underline_thickness,
        line_through_position,
        subscript_offset,
        superscript_offset,
    })
}

/// The chunk text with the Unicode formatting characters of its `unicode-bidi` scopes, and the index
/// in the chunk text of each of its characters (`None` for a formatting character). `None` when no
/// scope adds a character.
fn with_bidi_controls(text: &str, events: &[BidiEvent]) -> Option<(String, Vec<Option<u32>>)> {
    let mut controlled = String::with_capacity(text.len() + events.len() * 6);
    let mut chars = Vec::with_capacity(text.len() + events.len() * 2);
    let mut closers: Vec<&str> = Vec::new();
    let mut copied = 0;
    let mut char_idx = 0;
    let mut add =
        |controlled: &mut String, chars: &mut Vec<Option<u32>>, piece: &str, from_text: bool| {
            for c in piece.chars() {
                controlled.push(c);
                chars.push(from_text.then_some(char_idx));
                if from_text {
                    char_idx += 1;
                }
            }
        };
    for event in events {
        if event.byte > copied && event.byte <= text.len() {
            add(&mut controlled, &mut chars, &text[copied..event.byte], true);
            copied = event.byte;
        }
        match event.kind {
            BidiEventKind::Open(scope) => {
                let (open, close) = bidi_controls(scope);
                add(&mut controlled, &mut chars, open, false);
                closers.push(close);
            }
            BidiEventKind::Close => {
                if let Some(close) = closers.pop() {
                    add(&mut controlled, &mut chars, close, false);
                }
            }
        }
    }
    add(&mut controlled, &mut chars, &text[copied..], true);
    for close in closers.into_iter().rev() {
        add(&mut controlled, &mut chars, close, false);
    }

    (controlled.len() != text.len()).then_some((controlled, chars))
}

/// The Unicode formatting characters that open and close the content of a `unicode-bidi` element.
fn bidi_controls(scope: BidiScope) -> (&'static str, &'static str) {
    const LRE: &str = "\u{202A}";
    const RLE: &str = "\u{202B}";
    const PDF: &str = "\u{202C}";
    const LRO: &str = "\u{202D}";
    const RLO: &str = "\u{202E}";
    const LRI: &str = "\u{2066}";
    const RLI: &str = "\u{2067}";
    const FSI: &str = "\u{2068}";
    const PDI: &str = "\u{2069}";
    const LRI_LRO: &str = "\u{2066}\u{202D}";
    const RLI_RLO: &str = "\u{2067}\u{202E}";
    const PDF_PDI: &str = "\u{202C}\u{2069}";

    let rtl = scope.direction == Direction::RightToLeft;
    match (scope.unicode_bidi, rtl) {
        (UnicodeBidi::Normal, _) => ("", ""),
        (UnicodeBidi::Embed, false) => (LRE, PDF),
        (UnicodeBidi::Embed, true) => (RLE, PDF),
        (UnicodeBidi::BidiOverride, false) => (LRO, PDF),
        (UnicodeBidi::BidiOverride, true) => (RLO, PDF),
        (UnicodeBidi::Isolate, false) => (LRI, PDI),
        (UnicodeBidi::Isolate, true) => (RLI, PDI),
        (UnicodeBidi::IsolateOverride, false) => (LRI_LRO, PDF_PDI),
        (UnicodeBidi::IsolateOverride, true) => (RLI_RLO, PDF_PDI),
        (UnicodeBidi::Plaintext, _) => (FSI, PDI),
    }
}

/// Checks that selected script supports letter spacing.
///
/// [In the CSS spec](https://www.w3.org/TR/css-text-3/#cursive-tracking).
///
/// The list itself is from: https://github.com/harfbuzz/harfbuzz/issues/64
pub(crate) fn script_supports_letter_spacing(script: unicode_script::Script) -> bool {
    use unicode_script::Script;

    !matches!(
        script,
        Script::Arabic
            | Script::Syriac
            | Script::Nko
            | Script::Manichaean
            | Script::Psalter_Pahlavi
            | Script::Mandaic
            | Script::Mongolian
            | Script::Phags_Pa
            | Script::Devanagari
            | Script::Bengali
            | Script::Gurmukhi
            | Script::Modi
            | Script::Sharada
            | Script::Syloti_Nagri
            | Script::Tirhuta
            | Script::Ogham
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedFont {
    pub(crate) key: FontKey,

    units_per_em: NonZeroU16,

    // All values below are in font units.
    ascent: i16,
    descent: i16,
    x_height: NonZeroU16,

    underline_position: i16,
    underline_thickness: NonZeroU16,

    // line-through thickness should be the the same as underline thickness
    // according to the TrueType spec:
    // https://docs.microsoft.com/en-us/typography/opentype/spec/os2#ystrikeoutsize
    line_through_position: i16,

    subscript_offset: i16,
    superscript_offset: i16,
}

/// Checks that the selected character is a word separator.
///
/// According to: https://www.w3.org/TR/css-text-3/#word-separator
pub(crate) fn is_word_separator_characters(c: char) -> bool {
    matches!(
        c as u32,
        0x0020 | 0x00A0 | 0x1361 | 0x010100 | 0x010101 | 0x01039F | 0x01091F
    )
}

impl ResolvedFont {
    #[inline]
    pub(crate) fn scale(&self, font_size: f32) -> f32 {
        font_size / self.units_per_em.get() as f32
    }

    #[inline]
    pub(crate) fn ascent(&self, font_size: f32) -> f32 {
        self.ascent as f32 * self.scale(font_size)
    }

    #[inline]
    pub(crate) fn descent(&self, font_size: f32) -> f32 {
        self.descent as f32 * self.scale(font_size)
    }

    #[inline]
    pub(crate) fn height(&self, font_size: f32) -> f32 {
        self.ascent(font_size) - self.descent(font_size)
    }

    #[inline]
    pub(crate) fn x_height(&self, font_size: f32) -> f32 {
        self.x_height.get() as f32 * self.scale(font_size)
    }

    #[inline]
    pub(crate) fn underline_position(&self, font_size: f32) -> f32 {
        self.underline_position as f32 * self.scale(font_size)
    }

    #[inline]
    fn underline_thickness(&self, font_size: f32) -> f32 {
        self.underline_thickness.get() as f32 * self.scale(font_size)
    }

    #[inline]
    pub(crate) fn line_through_position(&self, font_size: f32) -> f32 {
        self.line_through_position as f32 * self.scale(font_size)
    }

    #[inline]
    fn subscript_offset(&self, font_size: f32) -> f32 {
        self.subscript_offset as f32 * self.scale(font_size)
    }

    #[inline]
    fn superscript_offset(&self, font_size: f32) -> f32 {
        self.superscript_offset as f32 * self.scale(font_size)
    }

    fn dominant_baseline_shift(&self, baseline: DominantBaseline, font_size: f32) -> f32 {
        let alignment = match baseline {
            DominantBaseline::Auto => AlignmentBaseline::Auto,
            DominantBaseline::UseScript => AlignmentBaseline::Auto, // unsupported
            DominantBaseline::NoChange => AlignmentBaseline::Auto,  // already resolved
            DominantBaseline::ResetSize => AlignmentBaseline::Auto, // unsupported
            DominantBaseline::Ideographic => AlignmentBaseline::Ideographic,
            DominantBaseline::Alphabetic => AlignmentBaseline::Alphabetic,
            DominantBaseline::Hanging => AlignmentBaseline::Hanging,
            DominantBaseline::Mathematical => AlignmentBaseline::Mathematical,
            DominantBaseline::Central => AlignmentBaseline::Central,
            DominantBaseline::Middle => AlignmentBaseline::Middle,
            DominantBaseline::TextAfterEdge => AlignmentBaseline::TextAfterEdge,
            DominantBaseline::TextBeforeEdge => AlignmentBaseline::TextBeforeEdge,
        };

        self.alignment_baseline_shift(alignment, font_size)
    }

    // The `alignment-baseline` property is a mess.
    //
    // The SVG 1.1 spec (https://www.w3.org/TR/SVG11/text.html#BaselineAlignmentProperties)
    // goes on and on about what this property suppose to do, but doesn't actually explain
    // how it should be implemented. It's just a very verbose overview.
    //
    // As of Nov 2022, only Chrome and Safari support `alignment-baseline`. Firefox isn't.
    // Same goes for basically every SVG library in existence.
    // Meaning we have no idea how exactly it should be implemented.
    //
    // And even Chrome and Safari cannot agree on how to handle `baseline`, `after-edge`,
    // `text-after-edge` and `ideographic` variants. Producing vastly different output.
    //
    // As per spec, a proper implementation should get baseline values from the font itself,
    // using `BASE` and `bsln` TrueType tables. If those tables are not present,
    // we have to synthesize them (https://drafts.csswg.org/css-inline/#baseline-synthesis-fonts).
    // And in the worst case scenario simply fallback to hardcoded values.
    //
    // Also, most fonts do not provide `BASE` and `bsln` tables to begin with.
    //
    // Again, as of Nov 2022, Chrome does only the latter:
    // https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/fonts/font_metrics.cc#L153
    //
    // Since baseline TrueType tables parsing and baseline synthesis are pretty hard,
    // we do what Chrome does - use hardcoded values. And it seems like Safari does the same.
    //
    //
    // But that's not all! SVG 2 and CSS Inline Layout 3 did a baseline handling overhaul,
    // and it's far more complex now. Not sure if anyone actually supports it.
    fn alignment_baseline_shift(&self, alignment: AlignmentBaseline, font_size: f32) -> f32 {
        match alignment {
            AlignmentBaseline::Auto => 0.0,
            AlignmentBaseline::Baseline => 0.0,
            AlignmentBaseline::BeforeEdge | AlignmentBaseline::TextBeforeEdge => {
                self.ascent(font_size)
            }
            AlignmentBaseline::Middle => self.x_height(font_size) * 0.5,
            AlignmentBaseline::Central => self.ascent(font_size) - self.height(font_size) * 0.5,
            AlignmentBaseline::AfterEdge | AlignmentBaseline::TextAfterEdge => {
                self.descent(font_size)
            }
            AlignmentBaseline::Ideographic => self.descent(font_size),
            AlignmentBaseline::Alphabetic => 0.0,
            AlignmentBaseline::Hanging => self.ascent(font_size) * 0.8,
            AlignmentBaseline::Mathematical => self.ascent(font_size) * 0.5,
        }
    }
}

pub(crate) type FontsCache = HashMap<Font, Arc<ResolvedFont>>;
