// Copyright 2022 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU16;
use std::sync::Arc;

use fontdb::ID;
use harfrust::ShapeOptions;
use kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv};
use strict_num::NonZeroPositiveF32;
use tiny_skia_path::{NonZeroRect, Transform};
use unicode_script::UnicodeScript;

use super::cache::{FontCache, FontInstance, with_optical_sizing};
use crate::WrapWhiteSpace;
use crate::tree::{BBox, IsValidLength};
use crate::{
    AlignmentBaseline, ApproxZeroUlps, BaselineShift, DominantBaseline, Fill, FillRule, Font,
    FontResolver, GlyphId, LengthAdjust, PaintOrder, Path, ShapeRendering, Stroke, Text,
    TextAnchor, TextChunk, TextDecorationStyle, TextFlow, TextPath, TextSpan, WritingMode,
};
use crate::{LineHeight, TextWrap, TextWrapArea, WrapAlign};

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
    /// The ID of the font the glyph should be taken from. Can be used with the
    /// [font database of the tree](crate::Tree::fontdb) this glyph is part of.
    pub font: ID,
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
            .pre_concat(Transform::from_scale(sx, sx))
            .pre_concat(self.glyph_ts)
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
    byte_idx: ByteIndex,
    codepoint: char,
    width: f32,
    advance: f32,
    text_length_spacing: f32,
    ascent: f32,
    descent: f32,
    line_gap: f32,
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
    resolver: &FontResolver,
    fonts: &mut FontCache,
) -> Option<(Vec<Span>, NonZeroRect)> {
    for chunk in &text_node.chunks {
        for span in &chunk.spans {
            if !fonts.resolved.contains_key(&span.font) {
                if let Some(font) = (resolver.select_font)(&span.font, &mut fonts.fontdb)
                    .and_then(|id| resolve_font(id, &span.font.variations, fonts))
                {
                    fonts.resolved.insert(span.font.clone(), Arc::new(font));
                }
            }
        }
    }

    if let Some(wrap) = &text_node.wrap {
        return layout_wrapped(text_node, wrap, resolver, fonts);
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

        let mut clusters = process_chunk(chunk, resolver, fonts);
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

        bbox = emit_spans(
            text_node,
            chunk,
            &clusters,
            (x, y),
            text_ts,
            &fonts.resolved,
            &mut spans,
            bbox,
        );

        char_offset += chunk.text.chars().count();

        if text_node.writing_mode == WritingMode::TopToBottom
            && matches!(chunk.text_flow, TextFlow::Linear)
        {
            std::mem::swap(&mut curr_pos.0, &mut curr_pos.1);
        }

        last_x = x + curr_pos.0;
        last_y = y + curr_pos.1;
    }

    let bbox = bbox.to_non_zero_rect()?;

    Some((spans, bbox))
}

/// Converts positioned clusters of a chunk into spans.
#[allow(clippy::too_many_arguments)]
fn emit_spans(
    text_node: &Text,
    chunk: &TextChunk,
    clusters: &[GlyphCluster],
    (x, y): (f32, f32),
    text_ts: Transform,
    fonts: &HashMap<Font, Arc<ResolvedFont>>,
    spans: &mut Vec<Span>,
    mut bbox: BBox,
) -> BBox {
    for span in &chunk.spans {
        let font = match fonts.get(&span.font) {
            Some(v) => v,
            None => continue,
        };

        let decoration_spans = collect_decoration_spans(span, clusters);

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

        if let Some(decoration) = span
            .decoration
            .underline
            .clone()
            .filter(|_| !decoration_spans.is_empty())
        {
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

        if let Some(decoration) = span
            .decoration
            .overline
            .clone()
            .filter(|_| !decoration_spans.is_empty())
        {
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

        if let Some(decoration) = span
            .decoration
            .line_through
            .clone()
            .filter(|_| !decoration_spans.is_empty())
        {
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

        if let Some((span_fragments, span_bbox)) = convert_span(span, clusters, span_ts) {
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

    bbox
}

/// Vertical extent of a line box around the baseline.
#[derive(Clone, Copy, Default, Debug)]
struct LineMetrics {
    above: f32,
    below: f32,
}

impl LineMetrics {
    fn height(&self) -> f32 {
        self.above + self.below
    }

    fn max(self, other: Self) -> Self {
        LineMetrics {
            above: self.above.max(other.above),
            below: self.below.max(other.below),
        }
    }
}

/// A sequence of clusters between two line break opportunities.
#[derive(Clone, Copy, Debug)]
struct Word {
    start: usize,
    /// The index of the first trailing space.
    trim: usize,
    end: usize,
    width: f32,
    trimmed_width: f32,
    /// The line must be broken after this word.
    forced: bool,
}

/// A line of wrapped text.
struct WrappedLine {
    /// A range of words.
    start: usize,
    end: usize,
    left: f32,
    right: f32,
    baseline: f32,
}

/// A tolerance used when checking that a line fits.
const FIT_EPSILON: f32 = 0.01;

fn is_break_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{1680}' | '\u{2000}'
            ..='\u{2006}' | '\u{2008}'..='\u{200B}' | '\u{205F}' | '\u{3000}'
    )
}

/// Splits clusters into words at the line break opportunities
/// of the [Unicode line breaking algorithm](https://www.unicode.org/reports/tr14/).
///
/// When `allow_wrap` is false, only forced line breaks are used.
fn split_words(clusters: &[GlyphCluster], text: &str, allow_wrap: bool) -> Vec<Word> {
    use unicode_linebreak::BreakOpportunity;

    // Byte offsets of the characters before which a line can be broken.
    let breaks: HashMap<usize, bool> = unicode_linebreak::linebreaks(text)
        .filter(|(idx, _)| *idx < text.len())
        .map(|(idx, op)| (idx, op == BreakOpportunity::Mandatory))
        .filter(|(_, forced)| *forced || allow_wrap)
        .collect();

    let mut words = Vec::new();
    let mut start = 0;
    for i in 1..=clusters.len() {
        let forced = match clusters.get(i) {
            Some(cluster) => match breaks.get(&cluster.byte_idx.value()) {
                Some(forced) => *forced,
                None => continue,
            },
            None => false,
        };

        let trim = clusters[start..i]
            .iter()
            .rposition(|c| !is_break_space(c.codepoint))
            .map_or(start, |p| start + p + 1);

        words.push(Word {
            start,
            trim,
            end: i,
            width: clusters[start..i].iter().map(|c| c.advance).sum(),
            trimmed_width: clusters[start..trim].iter().map(|c| c.advance).sum(),
            forced,
        });

        start = i;
    }

    words
}

/// Breaks the word at `idx` between clusters when it is wider than `max_width`.
///
/// Like in Inkscape, a word that doesn't fit into an empty line is broken,
/// instead of overflowing it. At least one cluster is kept on the line.
fn break_long_word(words: &mut Vec<Word>, idx: usize, clusters: &[GlyphCluster], max_width: f32) {
    let word = words[idx];
    if word.trimmed_width <= max_width + FIT_EPSILON {
        return;
    }

    let mut width = 0.0;
    let mut end = word.start;
    while end < word.trim {
        let advance = clusters[end].advance;
        if end > word.start && width + advance > max_width + FIT_EPSILON {
            break;
        }

        width += advance;
        end += 1;
    }

    if end >= word.trim {
        return;
    }

    words[idx] = Word {
        start: word.start,
        trim: end,
        end,
        width,
        trimmed_width: width,
        forced: false,
    };

    words.insert(
        idx + 1,
        Word {
            start: end,
            trim: word.trim,
            end: word.end,
            width: word.width - width,
            trimmed_width: word.trimmed_width - width,
            forced: word.forced,
        },
    );
}

/// Resolves the line box contribution of a cluster using its span `line-height`.
///
/// The difference between `line-height` and the font height (half-leading)
/// is split evenly above and below the glyphs, like in CSS.
fn cluster_line_metrics(chunk: &TextChunk, cluster: &GlyphCluster) -> LineMetrics {
    // Like browsers, `normal` uses the font's own line gap.
    let line_height = match chunk_span_at(chunk, cluster.byte_idx)
        .map(|span| (span.line_height, span.font_size))
    {
        Some((LineHeight::Number(n), font_size)) => n * font_size.get(),
        Some((LineHeight::Length(v), _)) => v,
        _ => cluster.height() + cluster.line_gap,
    };

    let half_leading = (line_height - cluster.height()) / 2.0;

    LineMetrics {
        above: cluster.ascent + half_leading,
        below: -cluster.descent + half_leading,
    }
}

fn words_metrics(words: &[Word], metrics: &[LineMetrics]) -> LineMetrics {
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return LineMetrics::default();
    };

    metrics[first.start..last.end]
        .iter()
        .copied()
        .reduce(LineMetrics::max)
        .unwrap_or_default()
}

/// Returns the number of words that fit into `max_width`.
///
/// At least one word is always returned, even when it doesn't fit.
fn fill_line(words: &[Word], max_width: f32) -> usize {
    let mut width = 0.0;
    let mut count = 0;
    for word in words {
        if count > 0 && width + word.trimmed_width > max_width + FIT_EPSILON {
            break;
        }

        width += word.width;
        count += 1;

        if word.forced {
            break;
        }
    }

    count
}

fn break_inline_size(
    words: &mut Vec<Word>,
    clusters: &[GlyphCluster],
    metrics: &[LineMetrics],
    inline_size: f32,
    align: WrapAlign,
    (x, y): (f32, f32),
    break_words: bool,
) -> Vec<WrappedLine> {
    let (left, right) = match align {
        WrapAlign::Left => (x, x + inline_size),
        WrapAlign::Center => (x - inline_size / 2.0, x + inline_size / 2.0),
        WrapAlign::Right => (x - inline_size, x),
    };

    let mut lines = Vec::new();
    let mut prev: Option<(f32, f32)> = None;
    let mut wi = 0;
    while wi < words.len() {
        if break_words {
            break_long_word(words, wi, clusters, right - left);
        }
        let n = fill_line(&words[wi..], right - left);
        let m = words_metrics(&words[wi..wi + n], metrics);
        let baseline = match prev {
            Some((baseline, below)) => baseline + below + m.above,
            None => y,
        };

        lines.push(WrappedLine {
            start: wi,
            end: wi + n,
            left,
            right,
            baseline,
        });

        prev = Some((baseline, m.below));
        wi += n;
    }

    lines
}

fn break_shapes(
    words: &mut Vec<Word>,
    clusters: &[GlyphCluster],
    metrics: &[LineMetrics],
    area: &super::wrap::WrapArea,
    break_words: bool,
) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut top = area.top();
    let mut wi = 0;
    while wi < words.len() {
        // Guess the line height using the first word and refine it once the line is filled.
        let guess = words_metrics(&words[wi..wi + 1], metrics);
        let step = (guess.height() / 4.0).max(0.5);

        let mut fallback = None;
        let mut t = top;
        let placed = loop {
            if t + guess.height() > area.bottom() + FIT_EPSILON {
                break fallback;
            }

            let Some((mut l, mut r)) = area.line_interval(t, t + guess.height()) else {
                t += step;
                continue;
            };

            let mut n = fill_line(&words[wi..], r - l);
            let mut m = words_metrics(&words[wi..wi + n], metrics);
            if m.height() > guess.height() + FIT_EPSILON {
                let Some(interval) = area.line_interval(t, t + m.height()) else {
                    t += step;
                    continue;
                };

                (l, r) = interval;
                n = fill_line(&words[wi..], r - l);
                m = words_metrics(&words[wi..wi + n], metrics);
            }

            let candidate = (t, l, r, n, m);
            if words[wi].trimmed_width <= r - l + FIT_EPSILON {
                break Some(candidate);
            }

            // The first word is wider than the available space.
            // Keep the first position as a fallback and search for a wider space further.
            if fallback.is_none() {
                fallback = Some(candidate);
            }

            t += step;
        };

        // Lines that do not fit into the shape are not rendered.
        let Some((t, left, right, mut n, mut m)) = placed else {
            break;
        };

        if words[wi].trimmed_width > right - left + FIT_EPSILON && break_words {
            // A word that fits somewhere in the shape, but not in the space that is left,
            // ends the text, as in Inkscape. A word that is wider than the shape itself
            // is broken at the first position.
            if words[wi].trimmed_width <= widest_interval(area, guess.height(), step) + FIT_EPSILON
            {
                break;
            }

            break_long_word(words, wi, clusters, right - left);
            n = fill_line(&words[wi..], right - left);
            m = words_metrics(&words[wi..wi + n], metrics);
        }

        if t + m.height() > area.bottom() + FIT_EPSILON {
            break;
        }

        lines.push(WrappedLine {
            start: wi,
            end: wi + n,
            left,
            right,
            baseline: t + m.above,
        });

        top = t + m.height();
        wi += n;
    }

    lines
}

/// Returns the width of the widest interval available to a line box of `height` in the area.
fn widest_interval(area: &super::wrap::WrapArea, height: f32, step: f32) -> f32 {
    let mut widest = 0.0f32;
    let mut t = area.top();
    while t + height <= area.bottom() + FIT_EPSILON {
        if let Some((l, r)) = area.line_interval(t, t + height) {
            widest = widest.max(r - l);
        }

        t += step;
    }

    widest
}

/// Lays out SVG 2 auto-wrapped text (`inline-size` and `shape-inside`).
///
/// The text is broken into lines at spaces. Each line is aligned inside
/// the available space and the text that doesn't fit into the shape is hidden.
fn layout_wrapped(
    text_node: &Text,
    wrap: &TextWrap,
    resolver: &FontResolver,
    fonts: &mut FontCache,
) -> Option<(Vec<Span>, NonZeroRect)> {
    // Wrapped text has a single chunk, because explicit positions are ignored.
    let chunk = text_node.chunks.first()?;

    let mut clusters = process_chunk(chunk, resolver, fonts);
    if clusters.is_empty() {
        return None;
    }

    apply_letter_spacing(chunk, &mut clusters);
    apply_word_spacing(chunk, &mut clusters);

    // Lines are filled in the logical order. Bidi reordering is not supported.
    clusters.sort_by_key(|c| c.byte_idx.value());

    // Preserved new lines only break lines and are not rendered.
    for cluster in &mut clusters {
        if chunk.text[cluster.byte_idx.value()..].starts_with('\n') {
            cluster.advance = 0.0;
            cluster.width = 0.0;
            cluster.visible = false;
        }
    }

    let metrics: Vec<LineMetrics> = clusters
        .iter()
        .map(|c| cluster_line_metrics(chunk, c))
        .collect();
    let allow_wrap = wrap.white_space != WrapWhiteSpace::NoWrap;
    let mut words = split_words(&clusters, &chunk.text, allow_wrap);

    let lines = match &wrap.area {
        TextWrapArea::InlineSize(inline_size) => break_inline_size(
            &mut words,
            &clusters,
            &metrics,
            *inline_size,
            wrap.align,
            (chunk.x.unwrap_or(0.0), chunk.y.unwrap_or(0.0)),
            allow_wrap,
        ),
        TextWrapArea::Shapes(shapes) => {
            let area = super::wrap::WrapArea::new(shapes)?;
            break_shapes(&mut words, &clusters, &metrics, &area, allow_wrap)
        }
    };

    for line in &lines {
        let start = words[line.start].start;
        let last = &words[line.end - 1];

        // Spaces at the end of a line are not rendered and do not affect alignment.
        for cluster in &mut clusters[last.trim..last.end] {
            cluster.advance = 0.0;
            cluster.width = 0.0;
            cluster.visible = false;
        }

        let width: f32 = clusters[start..last.end].iter().map(|c| c.advance).sum();
        let x = match wrap.align {
            WrapAlign::Left => line.left,
            WrapAlign::Center => line.left + (line.right - line.left - width) / 2.0,
            WrapAlign::Right => line.right - width,
        };

        // Decorations must not continue across lines.
        clusters[start].has_relative_shift = true;

        let mut offset = 0.0;
        for cluster in &mut clusters[start..last.end] {
            cluster.transform = cluster.transform.pre_translate(x + offset, line.baseline);
            offset += cluster.advance;
        }
    }

    let end = lines.last().map(|l| words[l.end - 1].end).unwrap_or(0);
    clusters.truncate(end);

    let mut spans = Vec::with_capacity(chunk.spans.len());
    let bbox = emit_spans(
        text_node,
        chunk,
        &clusters,
        (0.0, 0.0),
        Transform::default(),
        &fonts.resolved,
        &mut spans,
        BBox::default(),
    );

    let bbox = bbox.to_non_zero_rect()?;
    Some((spans, bbox))
}

fn convert_span(
    span: &TextSpan,
    clusters: &[GlyphCluster],
    text_ts: Transform,
) -> Option<(Vec<GlyphCluster>, NonZeroRect)> {
    let mut span_clusters = vec![];
    let mut bboxes_builder = tiny_skia_path::PathBuilder::new();

    for cluster in clusters {
        if !cluster.visible {
            continue;
        }

        if span_contains(span, cluster.byte_idx) {
            span_clusters.push(cluster.clone());
        }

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

fn collect_decoration_spans(span: &TextSpan, clusters: &[GlyphCluster]) -> Vec<DecorationSpan> {
    let mut spans = Vec::new();

    let mut started = false;
    let mut width = 0.0;
    let mut transform = Transform::default();

    for cluster in clusters {
        if span_contains(span, cluster.byte_idx) {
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
    chunk: &TextChunk,
    offset: usize,
    clusters: &[GlyphCluster],
) -> (Vec<(f32, f32)>, Vec<usize>) {
    // `dx` and `dy` shift a character and all the characters after it in logical order,
    // while the clusters are in visual order, which differs in right-to-left text.
    let mut logical_order: Vec<usize> = (0..clusters.len()).collect();
    logical_order.sort_by_key(|&i| clusters[i].byte_idx.value());

    let mut shifts = vec![(0.0, 0.0); clusters.len()];
    let (mut shift_x, mut shift_y) = (0.0, 0.0);
    for &i in &logical_order {
        let cp = offset + clusters[i].byte_idx.code_point_at(&chunk.text);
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
    let (mut shifts, logical_order) = resolve_relative_shifts(text, chunk, offset, clusters);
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

    let mut x = shifts[first].0 - left + process_anchor(chunk.anchor, right - left);

    for (cluster, (shift_x, shift_y)) in clusters.iter_mut().zip(&shifts) {
        let cp = offset + cluster.byte_idx.code_point_at(&chunk.text);

        cluster.transform = cluster.transform.pre_translate(x + shift_x, *shift_y);

        if let Some(angle) = text.rotate.get(cp).cloned() {
            if !angle.approx_zero_ulps(4) {
                cluster.transform = cluster.transform.pre_rotate(angle);
                cluster.has_relative_shift = true;
            }
        }

        x += cluster.advance;
    }

    (x + shifts[last].0, shifts[last].1)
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

    let (shifts, _) = resolve_relative_shifts(text, chunk, char_offset, clusters);

    // In the text path mode, chunk's x/y coordinates provide an additional offset along the path.
    // The X coordinate is used in a horizontal mode, and Y in vertical.
    let chunk_offset = match writing_mode {
        WritingMode::LeftToRight => chunk.x.unwrap_or(0.0),
        WritingMode::TopToBottom => chunk.y.unwrap_or(0.0),
    };

    let start_offset =
        chunk_offset + path.start_offset + process_anchor(chunk.anchor, clusters_length(clusters));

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

        let cp = char_offset + cluster.byte_idx.code_point_at(&chunk.text);

        let baseline_shift = chunk_span_at(chunk, cluster.byte_idx)
            .map(|span| {
                let font = match fonts_cache.get(&span.font) {
                    Some(v) => v,
                    None => return 0.0,
                };
                -resolve_baseline(span, font, writing_mode)
            })
            .unwrap_or(0.0);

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

pub(crate) fn process_anchor(a: TextAnchor, text_width: f32) -> f32 {
    match a {
        TextAnchor::Start => 0.0, // Nothing.
        TextAnchor::Middle => -text_width / 2.0,
        TextAnchor::End => -text_width,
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
            let base_arclen_accuracy = 0.5;
            // Accuracy depends on a current scale.
            // When we have a tiny path scaled by a large value,
            // we have to increase out accuracy accordingly.
            let (sx, sy) = text.abs_transform.get_scale();
            // 1.0 acts as a threshold to prevent division by 0 and/or low accuracy.
            base_arclen_accuracy / (sx * sy).sqrt().max(1.0)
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

/// Converts a text chunk into a list of outlined clusters.
///
/// This function will do the BIDI reordering, text shaping and glyphs outlining,
/// but not the text layouting. So all clusters are in the 0x0 position.
fn process_chunk(
    chunk: &TextChunk,
    resolver: &FontResolver,
    fonts: &mut FontCache,
) -> Vec<GlyphCluster> {
    // The way this function works is a bit tricky.
    //
    // The first problem is BIDI reordering.
    // We cannot shape text span-by-span, because glyph clusters are not guarantee to be continuous.
    //
    // For example:
    // <text>Hel<tspan fill="url(#lg1)">lo של</tspan>ום.</text>
    //
    // Would be shaped as:
    // H e l l o   ש ל  ו  ם .   (characters)
    // 0 1 2 3 4 5 12 10 8 6 14  (cluster indices in UTF-8)
    //       ---         ---     (green span)
    //
    // As you can see, our continuous `lo של` span was split into two separated one.
    // So our 3 spans: black - green - black, become 5 spans: black - green - black - green - black.
    // If we shape `Hel`, then `lo של` an then `ום` separately - we would get an incorrect output.
    // To properly handle this we simply shape the whole chunk.
    //
    // But this introduces another issue - what to do when we have multiple fonts?
    // The easy solution would be to simply shape text with each font,
    // where the first font output is used as a base one and all others overwrite it.
    // This way in case of:
    // <text font-family="Arial">Hello <tspan font-family="Helvetica">world</tspan></text>
    // we would replace Arial glyphs for `world` with Helvetica one. Pretty simple.
    //
    // Well, it would work most of the time, but not always.
    // This is because different fonts can produce different amount of glyphs for the same text.
    // The most common example are ligatures. Some fonts can shape `fi` as two glyphs `f` and `i`,
    // but some can use `ﬁ` (U+FB01) instead.
    // Meaning that during merging we have to overwrite not individual glyphs, but clusters.

    // Glyph splitting assigns distinct glyphs to the same index in the original text, we need to
    // store previously used indices to make sure we do not re-use the same index while overwriting
    // span glyphs.
    let mut positions = HashSet::new();

    let mut glyphs = Vec::new();
    for span in &chunk.spans {
        let font = match fonts.resolved.get(&span.font) {
            Some(v) => v.clone(),
            None => continue,
        };

        let tmp_glyphs = shape_text(
            &chunk.text,
            font,
            span.small_caps,
            span.apply_kerning,
            &span.font.variations,
            span.font_size.get(),
            span.font_optical_sizing,
            resolver,
            fonts,
        );

        // Do nothing with the first run.
        if glyphs.is_empty() {
            glyphs = tmp_glyphs;
            continue;
        }

        positions.clear();

        // Overwrite span's glyphs.
        let mut iter = tmp_glyphs.into_iter();
        while let Some(new_glyph) = iter.next() {
            if !span_contains(span, new_glyph.byte_idx) {
                continue;
            }

            let Some(idx) = glyphs
                .iter()
                .position(|g| g.byte_idx == new_glyph.byte_idx)
                .filter(|pos| !positions.contains(pos))
            else {
                continue;
            };

            positions.insert(idx);

            let prev_cluster_len = glyphs[idx].cluster_len;
            if prev_cluster_len < new_glyph.cluster_len {
                // If the new font represents the same cluster with fewer glyphs
                // then remove remaining glyphs.
                for _ in 1..new_glyph.cluster_len {
                    glyphs.remove(idx + 1);
                }
            } else if prev_cluster_len > new_glyph.cluster_len {
                // If the new font represents the same cluster with more glyphs
                // then insert them after the current one.
                for j in 1..prev_cluster_len {
                    if let Some(g) = iter.next() {
                        glyphs.insert(idx + j, g);
                    }
                }
            }

            glyphs[idx] = new_glyph;
        }
    }

    // Convert glyphs to clusters.
    let mut clusters = Vec::new();
    for (range, byte_idx) in GlyphClusters::new(&glyphs) {
        if let Some(span) = chunk_span_at(chunk, byte_idx) {
            clusters.push(form_glyph_clusters(
                &glyphs[range],
                &chunk.text,
                span.font_size.get(),
            ));
        }
    }

    clusters
}

fn apply_length_adjust(chunk: &TextChunk, clusters: &mut [GlyphCluster]) {
    let is_horizontal = matches!(chunk.text_flow, TextFlow::Linear);

    for span in &chunk.spans {
        let target_width = match span.text_length {
            Some(v) => v,
            None => continue,
        };

        let mut width = 0.0;
        let mut cluster_indexes = Vec::new();
        for i in span.start..span.end {
            if let Some(index) = clusters.iter().position(|c| c.byte_idx.value() == i) {
                cluster_indexes.push(index);
            }
        }
        // Complex scripts can have multi-codepoint clusters therefore we have to remove duplicates.
        cluster_indexes.sort();
        cluster_indexes.dedup();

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
            if let Some(span) = chunk_span_at(chunk, cluster.byte_idx) {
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
            if let Some(span) = chunk_span_at(chunk, cluster.byte_idx) {
                // Technically, word spacing 'should be applied half on each
                // side of the character', but it doesn't affect us in any way,
                // so we are ignoring this.
                cluster.advance += span.word_spacing;

                // After word spacing, `advance` can be negative.
            }
        }
    }
}

fn form_glyph_clusters(glyphs: &[Glyph], text: &str, font_size: f32) -> GlyphCluster {
    debug_assert!(!glyphs.is_empty());

    let mut x = 0.0;
    let mut width = 0.0;
    let mut advance = 0.0;

    let mut positioned_glyphs = vec![];

    for glyph in glyphs {
        let sx = glyph.font.scale(font_size);

        // Apply offset.
        //
        // The first glyph in the cluster will have an offset from 0x0,
        // but the later one will have an offset from the "current position".
        // So we have to keep an advance.
        // TODO: should be done only inside a single text span
        let ts = Transform::from_translate(x + glyph.dx as f32, -glyph.dy as f32);

        positioned_glyphs.push(PositionedGlyph {
            glyph_ts: ts,
            // Will be set later.
            cluster_ts: Transform::default(),
            // Will be set later.
            span_ts: Transform::default(),
            units_per_em: glyph.font.units_per_em.get(),
            font_size,
            font: glyph.font.id,
            text: glyph.text.clone(),
            id: glyph.id,
        });

        x += glyph.width as f32;

        let glyph_width = glyph.width as f32 * sx;
        advance += glyph_width;
        if glyph_width > width {
            width = glyph_width;
        }
    }

    let byte_idx = glyphs[0].byte_idx;
    let font = glyphs[0].font.clone();
    GlyphCluster {
        byte_idx,
        codepoint: byte_idx.char_from(text),
        width,
        advance,
        text_length_spacing: 0.0,
        ascent: font.ascent(font_size),
        descent: font.descent(font_size),
        line_gap: font.line_gap(font_size),
        has_relative_shift: false,
        transform: Transform::default(),
        path_transform: Transform::default(),
        glyphs: positioned_glyphs,
        visible: true,
    }
}

#[inline(never)]
fn resolve_font(
    id: ID,
    variations: &[crate::FontVariation],
    fonts: &mut FontCache,
) -> Option<ResolvedFont> {
    let font = &fonts.load(id)?.instance(variations.iter().copied()).font;
    let metrics = font.metrics();

    // Reject fonts with an out-of-range unitsPerEm, like `ttf-parser` did.
    if !(16..=16384).contains(&metrics.raw_units_per_em) {
        return None;
    }
    let units_per_em = NonZeroU16::new(metrics.raw_units_per_em)?;

    let line = metrics.h_line().unwrap_or_default();
    let ascent = line.ascender.to_f32();
    let descent = line.descender.to_f32();
    let line_gap = line.line_gap.to_f32().max(0.0);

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
        id,
        units_per_em,
        ascent: ascent.round() as i16,
        descent: descent.round() as i16,
        line_gap: line_gap.round() as i16,
        x_height,
        underline_position,
        underline_thickness,
        line_through_position,
        subscript_offset,
        superscript_offset,
    })
}

/// Text shaping with font fallback.
pub(crate) fn shape_text(
    text: &str,
    font: Arc<ResolvedFont>,
    small_caps: bool,
    apply_kerning: bool,
    variations: &[crate::FontVariation],
    font_size: f32,
    font_optical_sizing: crate::FontOpticalSizing,
    resolver: &FontResolver,
    fonts: &mut FontCache,
) -> Vec<Glyph> {
    let shaping_variations = with_optical_sizing(variations, font_optical_sizing, font_size);

    let mut glyphs = shape_text_with_font(
        text,
        font.clone(),
        small_caps,
        apply_kerning,
        shaping_variations.clone(),
        fonts,
    )
    .unwrap_or_default();

    // Remember all fonts used for shaping.
    let mut used_fonts = vec![font.id];

    // Loop until all glyphs become resolved or until no more fonts are left.
    'outer: loop {
        let mut missing = None;
        for glyph in &glyphs {
            let c = glyph.byte_idx.char_from(text);
            if glyph.is_missing() && !c.is_control() {
                missing = Some(c);
                break;
            }
        }

        if let Some(c) = missing {
            let fallback_font = match (resolver.select_fallback)(c, &used_fonts, &mut fonts.fontdb)
                .and_then(|id| resolve_font(id, variations, fonts))
            {
                Some(v) => Arc::new(v),
                None => break 'outer,
            };

            // Shape again, using a new font.
            let fallback_glyphs = shape_text_with_font(
                text,
                fallback_font.clone(),
                small_caps,
                apply_kerning,
                shaping_variations.clone(),
                fonts,
            )
            .unwrap_or_default();

            let all_matched = fallback_glyphs.iter().all(|g| !g.is_missing());
            if all_matched {
                // Replace all glyphs when all of them were matched.
                glyphs = fallback_glyphs;
                break 'outer;
            }

            // We assume, that shaping with an any font will produce the same amount of glyphs.
            // This is incorrect, but good enough for now.
            if glyphs.len() != fallback_glyphs.len() {
                break 'outer;
            }

            // TODO: Replace clusters and not glyphs. This should be more accurate.

            // Copy new glyphs.
            for i in 0..glyphs.len() {
                if glyphs[i].is_missing() && !fallback_glyphs[i].is_missing() {
                    glyphs[i] = fallback_glyphs[i].clone();
                }
            }

            // Remember this font.
            used_fonts.push(fallback_font.id);
        } else {
            break 'outer;
        }
    }

    // Warn about missing glyphs.
    for glyph in &glyphs {
        let c = glyph.byte_idx.char_from(text);
        if glyph.is_missing() && !c.is_control() {
            // TODO: print a full grapheme
            log::warn!(
                "No fonts with a {}/U+{:X} character were found.",
                c,
                c as u32
            );
        }
    }

    glyphs
}

/// Converts a text into a list of glyph IDs.
///
/// This function will do the BIDI reordering and text shaping.
fn shape_text_with_font(
    text: &str,
    font: Arc<ResolvedFont>,
    small_caps: bool,
    apply_kerning: bool,
    variations: impl IntoIterator<Item = crate::FontVariation>,
    fonts: &mut FontCache,
) -> Option<Vec<Glyph>> {
    use harfrust::{Buffer, Feature, ShapePlan, ShapePlanKey, ShaperFont, Tag};

    let FontInstance {
        font: hr_font,
        plans,
        ..
    } = fonts.load(font.id)?.instance(variations);

    // Wrapped text can have several paragraphs, separated by preserved new lines.
    let bidi_info = unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
    let mut runs = Vec::new();
    for paragraph in &bidi_info.paragraphs {
        let (levels, para_runs) = bidi_info.visual_runs(paragraph, paragraph.range.clone());
        for run in para_runs {
            let ltr = levels[run.start].is_ltr();
            runs.push((run, ltr));
        }
    }

    let mut glyphs = Vec::new();

    let shaper = ShaperFont::new(hr_font);

    let mut features = Vec::new();
    if small_caps {
        features.push(Feature::new(Tag::new(b"smcp"), 1, ..));
    }
    if !apply_kerning {
        features.push(Feature::new(Tag::new(b"kern"), 0, ..));
    }

    for (run, ltr) in runs {
        let sub_text = &text[run.clone()];
        if sub_text.is_empty() {
            continue;
        }

        let direction = if ltr {
            harfrust::Direction::LeftToRight
        } else {
            harfrust::Direction::RightToLeft
        };

        let mut buffer = Buffer::new();
        buffer.push_str(sub_text);
        buffer.set_direction(direction);

        // TODO: explicitly set language?
        buffer.guess_segment_properties();

        let key = ShapePlanKey::new(hr_font, buffer.script(), direction)
            .language(buffer.language())
            .features(&features);
        let plan = match plans.iter().position(|plan| key.matches(plan)) {
            Some(index) => &plans[index],
            None => {
                plans.push(ShapePlan::new(
                    hr_font,
                    direction,
                    buffer.script(),
                    buffer.language(),
                    &features,
                ));
                plans.last()?
            }
        };

        harfrust::shape(
            &shaper,
            &mut buffer,
            ShapeOptions::new().features(&features).plan(Some(plan)),
        )
        .ok()?;

        let positions = buffer.glyph_positions();
        let infos = buffer.glyph_infos();

        for i in 0..buffer.len() {
            let pos = positions[i];
            let info = infos[i];
            let idx = run.start + info.cluster as usize;

            let start = info.cluster as usize;

            let end = if ltr {
                i.checked_add(1)
            } else {
                i.checked_sub(1)
            }
            .and_then(|last| infos.get(last))
            .map_or(sub_text.len(), |info| info.cluster as usize);

            glyphs.push(Glyph {
                byte_idx: ByteIndex::new(idx),
                cluster_len: end.checked_sub(start).unwrap_or(0), // TODO: can fail?
                text: sub_text[start..end].to_string(),
                id: GlyphId(info.glyph_id),
                dx: pos.x_offset,
                dy: pos.y_offset,
                width: pos.x_advance,
                font: font.clone(),
            });
        }
    }

    Some(glyphs)
}

/// An iterator over glyph clusters.
///
/// Input:  0 2 2 2 3 4 4 5 5
/// Result: 0 1     4 5   7
pub(crate) struct GlyphClusters<'a> {
    data: &'a [Glyph],
    idx: usize,
}

impl<'a> GlyphClusters<'a> {
    pub(crate) fn new(data: &'a [Glyph]) -> Self {
        GlyphClusters { data, idx: 0 }
    }
}

impl Iterator for GlyphClusters<'_> {
    type Item = (std::ops::Range<usize>, ByteIndex);

    fn next(&mut self) -> Option<Self::Item> {
        if self.idx == self.data.len() {
            return None;
        }

        let start = self.idx;
        let cluster = self.data[self.idx].byte_idx;
        for g in &self.data[self.idx..] {
            if g.byte_idx != cluster {
                break;
            }

            self.idx += 1;
        }

        Some((start..self.idx, cluster))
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

/// A glyph.
///
/// Basically, a glyph ID and it's metrics.
#[derive(Clone)]
pub(crate) struct Glyph {
    /// The glyph ID in the font.
    pub(crate) id: GlyphId,

    /// Position in bytes in the original string.
    ///
    /// We use it to match a glyph with a character in the text chunk and therefore with the style.
    pub(crate) byte_idx: ByteIndex,

    // The length of the cluster in bytes.
    pub(crate) cluster_len: usize,

    /// The text from the original string that corresponds to that glyph.
    pub(crate) text: String,

    /// The glyph offset in font units.
    pub(crate) dx: i32,

    /// The glyph offset in font units.
    pub(crate) dy: i32,

    /// The glyph width / X-advance in font units.
    pub(crate) width: i32,

    /// Reference to the source font.
    ///
    /// Each glyph can have it's own source font.
    pub(crate) font: Arc<ResolvedFont>,
}

impl Glyph {
    fn is_missing(&self) -> bool {
        self.id.0 == 0
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedFont {
    pub(crate) id: ID,

    units_per_em: NonZeroU16,

    // All values below are in font units.
    ascent: i16,
    descent: i16,
    line_gap: i16,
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

pub(crate) fn chunk_span_at(chunk: &TextChunk, byte_offset: ByteIndex) -> Option<&TextSpan> {
    chunk
        .spans
        .iter()
        .find(|&span| span_contains(span, byte_offset))
}

pub(crate) fn span_contains(span: &TextSpan, byte_offset: ByteIndex) -> bool {
    byte_offset.value() >= span.start && byte_offset.value() < span.end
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
    pub(crate) fn line_gap(&self, font_size: f32) -> f32 {
        self.line_gap as f32 * self.scale(font_size)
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

/// A read-only text index in bytes.
///
/// Guarantee to be on a char boundary and in text bounds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ByteIndex(usize);

impl ByteIndex {
    fn new(i: usize) -> Self {
        ByteIndex(i)
    }

    pub(crate) fn value(&self) -> usize {
        self.0
    }

    /// Converts byte position into a code point position.
    pub(crate) fn code_point_at(&self, text: &str) -> usize {
        text.char_indices()
            .take_while(|(i, _)| *i != self.0)
            .count()
    }

    /// Converts byte position into a character.
    pub(crate) fn char_from(&self, text: &str) -> char {
        text[self.0..].chars().next().unwrap()
    }
}
