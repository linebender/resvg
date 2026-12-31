// Copyright 2019 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::render::Context;

pub(crate) fn render(
    path: &usvg::Path,
    blend_mode: tiny_skia::BlendMode,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) {
    if !path.is_visible() {
        return;
    }

    if path.paint_order() == usvg::PaintOrder::FillAndStroke {
        fill_path(path, blend_mode, ctx, transform, pixmap);
        stroke_path(path, blend_mode, ctx, transform, pixmap);
    } else {
        stroke_path(path, blend_mode, ctx, transform, pixmap);
        fill_path(path, blend_mode, ctx, transform, pixmap);
    }
}

pub(crate) fn fill_path(
    path: &usvg::Path,
    blend_mode: tiny_skia::BlendMode,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) -> Option<()> {
    let fill = path.fill()?;

    // Horizontal and vertical lines cannot be filled. Skip.
    if path.data().bounds().width() == 0.0 || path.data().bounds().height() == 0.0 {
        return None;
    }

    let rule = match fill.rule() {
        usvg::FillRule::NonZero => tiny_skia::FillRule::Winding,
        usvg::FillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    };

    let pattern_pixmap;
    let mut paint = tiny_skia::Paint::default();
    match fill.paint() {
        usvg::Paint::Color(c) => {
            paint.set_color_rgba8(c.red, c.green, c.blue, fill.opacity().to_u8());
        }
        usvg::Paint::LinearGradient(lg) => {
            paint.shader = convert_linear_gradient(lg, fill.opacity())?;
        }
        usvg::Paint::RadialGradient(rg) => {
            paint.shader = convert_radial_gradient(rg, fill.opacity())?;
        }
        usvg::Paint::Pattern(pattern) => {
            let (patt_pix, patt_ts) = render_pattern_pixmap(pattern, ctx, transform)?;

            pattern_pixmap = patt_pix;
            paint.shader = tiny_skia::Pattern::new(
                pattern_pixmap.as_ref(),
                tiny_skia::SpreadMode::Repeat,
                tiny_skia::FilterQuality::Bicubic,
                fill.opacity().get(),
                patt_ts,
            );
        }
    }
    paint.anti_alias = path.rendering_mode().use_shape_antialiasing();
    paint.blend_mode = blend_mode;

    pixmap.fill_path(path.data(), &paint, rule, transform, None);
    Some(())
}

fn stroke_path(
    path: &usvg::Path,
    blend_mode: tiny_skia::BlendMode,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) -> Option<()> {
    let stroke = path.stroke()?;
    let pattern_pixmap;
    let mut paint = tiny_skia::Paint::default();
    match stroke.paint() {
        usvg::Paint::Color(c) => {
            paint.set_color_rgba8(c.red, c.green, c.blue, stroke.opacity().to_u8());
        }
        usvg::Paint::LinearGradient(lg) => {
            paint.shader = convert_linear_gradient(lg, stroke.opacity())?;
        }
        usvg::Paint::RadialGradient(rg) => {
            paint.shader = convert_radial_gradient(rg, stroke.opacity())?;
        }
        usvg::Paint::Pattern(pattern) => {
            let (patt_pix, patt_ts) = render_pattern_pixmap(pattern, ctx, transform)?;

            pattern_pixmap = patt_pix;
            paint.shader = tiny_skia::Pattern::new(
                pattern_pixmap.as_ref(),
                tiny_skia::SpreadMode::Repeat,
                tiny_skia::FilterQuality::Bicubic,
                stroke.opacity().get(),
                patt_ts,
            );
        }
    }
    paint.anti_alias = path.rendering_mode().use_shape_antialiasing();
    paint.blend_mode = blend_mode;

    pixmap.stroke_path(path.data(), &paint, &stroke.to_tiny_skia(), transform, None);

    Some(())
}

fn convert_linear_gradient(
    gradient: &usvg::LinearGradient,
    opacity: usvg::Opacity,
) -> Option<tiny_skia::Shader<'_>> {
    let (mode, points) = convert_base_gradient(gradient, opacity)?;

    let shader = tiny_skia::LinearGradient::new(
        (gradient.x1(), gradient.y1()).into(),
        (gradient.x2(), gradient.y2()).into(),
        points,
        mode,
        gradient.transform(),
    )?;

    Some(shader)
}

fn convert_radial_gradient(
    gradient: &usvg::RadialGradient,
    opacity: usvg::Opacity,
) -> Option<tiny_skia::Shader<'_>> {
    let (mode, points) = convert_base_gradient(gradient, opacity)?;

    let shader = tiny_skia::RadialGradient::new(
        (gradient.fx(), gradient.fy()).into(),
        gradient.fr().get(),
        (gradient.cx(), gradient.cy()).into(),
        gradient.r().get(),
        points,
        mode,
        gradient.transform(),
    )?;

    Some(shader)
}

fn convert_base_gradient(
    gradient: &usvg::BaseGradient,
    opacity: usvg::Opacity,
) -> Option<(tiny_skia::SpreadMode, Vec<tiny_skia::GradientStop>)> {
    let mode = match gradient.spread_method() {
        usvg::SpreadMethod::Pad => tiny_skia::SpreadMode::Pad,
        usvg::SpreadMethod::Reflect => tiny_skia::SpreadMode::Reflect,
        usvg::SpreadMethod::Repeat => tiny_skia::SpreadMode::Repeat,
    };

    let mut points = Vec::with_capacity(gradient.stops().len());
    for stop in gradient.stops() {
        let alpha = stop.opacity() * opacity;
        let color = tiny_skia::Color::from_rgba8(
            stop.color().red,
            stop.color().green,
            stop.color().blue,
            alpha.to_u8(),
        );
        points.push((stop.offset().get(), color));
    }

    if gradient.color_interpolation() == usvg::ColorInterpolation::LinearRGB {
        points = linear_rgb_stops(&points);
    }

    let points = points
        .into_iter()
        .map(|(offset, color)| tiny_skia::GradientStop::new(offset, color))
        .collect();

    Some((mode, points))
}

fn linear_rgb_stops(stops: &[(f32, tiny_skia::Color)]) -> Vec<(f32, tiny_skia::Color)> {
    const MAX_DEPTH: u8 = 8;
    const TOLERANCE: f32 = 0.5 / 255.0;

    type Rgba = [f32; 4];

    fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    }

    fn to_linear(c: Rgba) -> Rgba {
        let f = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        [f(c[0]), f(c[1]), f(c[2]), c[3]]
    }

    fn to_srgb(c: Rgba) -> Rgba {
        let f = |v: f32| {
            if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
        };
        [f(c[0]), f(c[1]), f(c[2]), c[3]]
    }

    fn split(
        (a, b): (Rgba, Rgba),
        (pos_a, pos_b): (f32, f32),
        (t0, c0): (f32, Rgba),
        (t1, c1): (f32, Rgba),
        depth: u8,
        out: &mut Vec<(f32, tiny_skia::Color)>,
    ) {
        let t = (t0 + t1) / 2.0;
        let exact = to_srgb(mix(a, b, t));
        let approx = mix(c0, c1, 0.5);
        let close = (0..3).all(|i| (exact[i] - approx[i]).abs() <= TOLERANCE);
        if close || depth == MAX_DEPTH {
            return;
        }

        split((a, b), (pos_a, pos_b), (t0, c0), (t, exact), depth + 1, out);
        if let Some(color) = tiny_skia::Color::from_rgba(exact[0], exact[1], exact[2], exact[3]) {
            out.push((pos_a + (pos_b - pos_a) * t, color));
        }
        split((a, b), (pos_a, pos_b), (t, exact), (t1, c1), depth + 1, out);
    }

    let rgba = |c: tiny_skia::Color| [c.red(), c.green(), c.blue(), c.alpha()];

    let mut out = Vec::with_capacity(stops.len());
    for pair in stops.windows(2) {
        let (c0, c1) = (rgba(pair[0].1), rgba(pair[1].1));
        let positions = (pair[0].0, pair[1].0);
        out.push(pair[0]);
        if positions.0 < positions.1 {
            let colors = (to_linear(c0), to_linear(c1));
            split(colors, positions, (0.0, c0), (1.0, c1), 0, &mut out);
        }
    }
    out.extend(stops.last());
    out
}

fn render_pattern_pixmap(
    pattern: &usvg::Pattern,
    ctx: &Context,
    transform: tiny_skia::Transform,
) -> Option<(tiny_skia::Pixmap, tiny_skia::Transform)> {
    let (sx, sy) = {
        let ts2 = transform.pre_concat(pattern.transform());
        ts2.get_scale()
    };

    let rect = pattern.rect();
    let tile = tiny_skia::IntRect::from_xywh(
        0,
        0,
        (rect.width() * sx).round() as u32,
        (rect.height() * sy).round() as u32,
    )?;
    let sx = tile.width() as f32 / rect.width();
    let sy = tile.height() as f32 / rect.height();
    let content = tiny_skia::Transform::from_scale(sx, sy);
    let shader = pattern
        .transform()
        .pre_translate(rect.x(), rect.y())
        .pre_scale(1.0 / sx, 1.0 / sy);

    let window = pattern_window(tile, transform.pre_concat(shader), ctx.needed_bbox, || {
        has_filter(pattern.root())
    })?;
    let (pixmap, x, y) = render_pattern_window(pattern, ctx, content, tile, window)?;
    Some((pixmap, shader.pre_translate(x as f32, y as f32)))
}

fn has_filter(group: &usvg::Group) -> bool {
    !group.filters().is_empty()
        || group
            .children()
            .iter()
            .any(|node| matches!(node, usvg::Node::Group(child) if has_filter(child)))
}

// Map the destination back to tile pixels. Keep the original period on
// axes where the pattern repeats. On a cropped axis all the samples fit
// inside the window, so the shader never repeats the smaller buffer.
fn pattern_window(
    tile: tiny_skia::IntRect,
    to_device: tiny_skia::Transform,
    target: tiny_skia::IntRect,
    has_filter: impl FnOnce() -> bool,
) -> Option<tiny_skia::IntRect> {
    // Round outwards in blocks to avoid clipping curves right at the
    // visible edge and to leave small patterns on the single-tile path.
    const BLOCK: i32 = 256;
    if (tile.width() <= target.width() && tile.height() <= target.height())
        || (tile.width() <= BLOCK as u32 && tile.height() <= BLOCK as u32)
    {
        return Some(tile);
    }
    let inverse = to_device.invert()?;
    let samples = target.to_rect().transform(inverse)?.round_out()?;
    // tiny-skia uses nearest sampling for translations, bicubic otherwise.
    let pad = if inverse.is_identity() || inverse.is_translate() {
        0
    } else {
        2
    };
    let filtered = std::cell::LazyCell::new(has_filter);
    let axis = |start: i32, end: i32, period: u32| {
        let start = start.saturating_sub(pad).div_euclid(BLOCK) * BLOCK;
        let end = end
            .checked_add(pad + BLOCK - 1)
            .map_or(i32::MAX, |v| v.div_euclid(BLOCK) * BLOCK);
        let len = end.abs_diff(start);
        if len >= period {
            return (0, period);
        }

        // A split needs a second buffer and a copy, and can run the same
        // filter in up to four pieces. Require a corresponding reduction
        // in pixels before splitting. Check for filters only when needed.
        let wraps = start.rem_euclid(period as i32) as u32 + len > period;
        if wraps && (len > period / 2 || (len > period / 4 && *filtered)) {
            return (0, period);
        }
        (start, len)
    };
    let (x, width) = axis(samples.x(), samples.right(), tile.width());
    let (y, height) = axis(samples.y(), samples.bottom(), tile.height());
    tiny_skia::IntRect::from_xywh(x, y, width, height)
}

fn render_pattern_window(
    pattern: &usvg::Pattern,
    ctx: &Context,
    content: tiny_skia::Transform,
    tile: tiny_skia::IntRect,
    window: tiny_skia::IntRect,
) -> Option<(tiny_skia::Pixmap, i32, i32)> {
    // The window can straddle a tile boundary on either axis. Render the
    // (at most four) pieces separately so content cannot bleed across it.
    let render = |x: i32, y: i32, pixels: &mut tiny_skia::Pixmap| {
        let ctx = Context {
            max_bbox: ctx.max_bbox.translate_to(
                ctx.max_bbox.x().checked_sub(x)?,
                ctx.max_bbox.y().checked_sub(y)?,
            )?,
            needed_bbox: tiny_skia::IntRect::from_xywh(0, 0, pixels.width(), pixels.height())?,
        };
        let ts = content.post_translate(-x as f32, -y as f32);
        crate::render::render_nodes(pattern.root(), &ctx, ts, &mut pixels.as_mut());
        Some(())
    };

    // Put the tile origin at the start of the buffer when wrapping.
    // This keeps the shader transform unchanged for tiles crossing zero.
    let split = |start: i32, length: u32, period: i32| {
        let src = start.rem_euclid(period);
        let first = length.min((period - src) as u32);
        let rest = length - first;
        let origin = if rest == 0 {
            start
        } else {
            start + first as i32
        };
        (origin, [(src, rest, first), (0, 0, rest)])
    };
    let (x, columns) = split(window.x(), window.width(), tile.right());
    let (y, rows) = split(window.y(), window.height(), tile.bottom());
    let mut pixels = tiny_skia::Pixmap::new(window.width(), window.height())?;
    for (sy, dy, height) in rows {
        for (sx, dx, width) in columns {
            if width == 0 || height == 0 {
                continue;
            }
            if width == window.width() && height == window.height() {
                render(sx, sy, &mut pixels)?;
                return Some((pixels, x, y));
            }
            let mut piece = tiny_skia::Pixmap::new(width, height)?;
            render(sx, sy, &mut piece)?;
            let rows = pixels
                .pixels_mut()
                .chunks_exact_mut(window.width() as usize)
                .skip(dy as usize);
            for (dst, src) in rows.zip(piece.pixels().chunks_exact(width as usize)) {
                dst[dx as usize..(dx + width) as usize].copy_from_slice(src);
            }
        }
    }
    Some((pixels, x, y))
}

#[cfg(test)]
mod tests {
    use tiny_skia::{IntRect, Pixmap, Transform};

    #[test]
    fn oversized_pattern_allocation() {
        // The 4000 and 23000 unit patterns in #815 at 512% scale.
        let target = IntRect::from_xywh(0, 0, 512, 512).unwrap();
        for side in [20_480, 117_760] {
            let tile = IntRect::from_xywh(0, 0, side, side).unwrap();
            assert_eq!(
                super::pattern_window(tile, Transform::identity(), target, || false),
                Some(target)
            );
        }

        // Keep the full period along a repeating axis.
        let tile = IntRect::from_xywh(0, 0, 20_480, 7).unwrap();
        let offset = Transform::from_translate(-1024.0, 3.0);
        assert_eq!(
            super::pattern_window(tile, offset, target, || false),
            IntRect::from_xywh(1024, 0, 512, 7)
        );
    }

    #[test]
    fn wrapped_pattern_avoids_repeated_filter_work() {
        let target = IntRect::from_xywh(0, 0, 256, 256).unwrap();
        let offset = Transform::from_translate(32.0, 32.0);
        let window = |side, filtered| {
            let tile = IntRect::from_xywh(0, 0, side, side).unwrap();
            super::pattern_window(tile, offset, target, || filtered).unwrap()
        };

        assert_eq!(window(640, false).width(), 640);
        assert_eq!(window(1024, false).width(), 512);
        assert_eq!(window(1024, true).width(), 1024);
        assert_eq!(window(20_480, true).width(), 512);
    }

    #[test]
    fn oversized_pattern_matches_full_tile() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024">
            <pattern id="p" patternUnits="userSpaceOnUse" x="13" y="11"
                     width="1024" height="1024" patternTransform="rotate(17)">
                <rect width="1024" height="1024" fill="blue"/>
                <rect width="30" height="30" fill="red"/>
                <rect x="1012" y="1012" width="24" height="24" fill="yellow"/>
            </pattern>
            <rect x="4" y="4" width="50" height="50" fill="url(#p)" stroke="url(#p)" stroke-width="6"/>
        </svg>"##;
        let tree =
            usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
                .unwrap();
        let render = |side| {
            let mut result = Pixmap::new(side, side).unwrap();
            crate::render(&tree, Transform::identity(), &mut result.as_mut());
            result
        };

        let full = render(1024);
        let cropped = render(64);
        assert!(cropped.pixels().iter().any(|p| p.red() > 0));
        assert_eq!(
            full.clone_rect(IntRect::from_xywh(0, 0, 64, 64).unwrap())
                .unwrap(),
            cropped
        );
    }
}
