// Copyright 2018 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::OptionLog;

pub(crate) struct Context {
    pub(crate) max_bbox: tiny_skia::IntRect,
    /// The part of the target pixmap that contributes to the final image.
    pub(crate) needed_bbox: tiny_skia::IntRect,
}

pub(crate) fn render_nodes(
    parent: &usvg::Group,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) {
    for node in parent.children() {
        render_node(node, ctx, transform, pixmap);
    }
}

pub(crate) fn render_node(
    node: &usvg::Node,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) {
    match node {
        usvg::Node::Group(group) => {
            render_group(group, ctx, transform, pixmap);
        }
        usvg::Node::Path(path) => {
            crate::path::render(
                path,
                tiny_skia::BlendMode::SourceOver,
                ctx,
                transform,
                pixmap,
            );
        }
        usvg::Node::Image(image) => {
            crate::image::render(image, transform, pixmap);
        }
        usvg::Node::Text(text) => {
            render_group(text.flattened(), ctx, transform, pixmap);
        }
    }
}

fn render_group(
    group: &usvg::Group,
    ctx: &Context,
    transform: tiny_skia::Transform,
    pixmap: &mut tiny_skia::PixmapMut,
) -> Option<()> {
    let transform = transform.pre_concat(group.transform());

    if !group.should_isolate() {
        render_nodes(group, ctx, transform, pixmap);
        return Some(());
    }

    let rest = if group.filters().is_empty() {
        tiny_skia::Transform::identity()
    } else {
        let sx = transform.sx.hypot(transform.ky);
        let sy = transform.kx.hypot(transform.sy);
        tiny_skia::Transform::from_row(
            transform.sx / sx,
            transform.ky / sx,
            transform.kx / sy,
            transform.sy / sy,
            0.0,
            0.0,
        )
    };
    let inv_rest = rest.invert()?;

    let max_bbox = ctx.max_bbox.to_rect().transform(inv_rest)?.round_out()?;
    // Keep the original sampling coordinates when compositing a rotated or
    // skewed layer. Bilinear sampling is sensitive to a change of origin.
    let needed_bbox = if rest.is_identity() {
        ctx.needed_bbox
    } else {
        max_bbox
    };
    let layer_ctx = Context {
        max_bbox,
        needed_bbox,
    };
    let (layer, ibbox) = render_layer(group, &layer_ctx, inv_rest.pre_concat(transform))?;

    let paint = tiny_skia::Paint {
        shader: tiny_skia::Pattern::new(
            layer.as_ref(),
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            group.opacity().get(),
            tiny_skia::Transform::from_translate(ibbox.x() as f32, ibbox.y() as f32),
        ),
        blend_mode: convert_blend_mode(group.blend_mode()),
        anti_alias: true,
        ..tiny_skia::Paint::default()
    };
    let path = tiny_skia::PathBuilder::from_rect(ibbox.to_rect());
    pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, rest, None);

    Some(())
}

/// Renders an isolated group into a new layer, returning it and its position.
fn render_layer(
    group: &usvg::Group,
    ctx: &Context,
    transform: tiny_skia::Transform,
) -> Option<(tiny_skia::Pixmap, tiny_skia::IntRect)> {
    let bbox = group.layer_bounding_box()?.transform(transform)?;

    let layer = if group.filters().is_empty() {
        // Convert group bbox into an integer one, expanding each side outwards by 2px
        // to make sure that anti-aliased pixels would not be clipped.
        let layer = tiny_skia::IntRect::from_xywh(
            (bbox.x().floor() as i32).checked_sub(2)?,
            (bbox.y().floor() as i32).checked_sub(2)?,
            (bbox.width().ceil() as u32).checked_add(4)?,
            (bbox.height().ceil() as u32).checked_add(4)?,
        )?;
        crate::geom::fit_to_rect(layer, ctx.needed_bbox)?
    } else {
        // The bounding box for groups with filters is special and should not be expanded by 2px,
        // because it's already acting as a clipping region.
        // Make sure our filter region is not bigger than 5x the canvas size.
        // This is required mainly to prevent huge filter regions that would tank the performance.
        // It should not affect the final result in any way.
        crate::geom::fit_to_rect(bbox.to_rect().round_out()?, ctx.max_bbox)?
    };

    // Keep the original layer's rounding before applying the integer crop.
    // Even a subpixel shift can change the noise produced by feTurbulence.
    let transform = transform.post_translate(-(layer.x() as f32), -(layer.y() as f32));
    let ibbox = if group.filters().is_empty() {
        layer
    } else {
        crate::filter::layer_bounds(group, transform, layer, ctx.needed_bbox)?
    };

    let visible = ctx.needed_bbox.intersect(&ibbox)?;
    let local = |rect: tiny_skia::IntRect| {
        let transform =
            transform.post_translate((layer.x() - rect.x()) as f32, (layer.y() - rect.y()) as f32);
        let ctx = Context {
            max_bbox: ctx.max_bbox.translate(-rect.x(), -rect.y())?,
            needed_bbox: tiny_skia::IntRect::from_xywh(0, 0, rect.width(), rect.height())?,
        };
        Some((ctx, transform))
    };

    let (ctx, transform) = local(ibbox)?;
    let mut sub_pixmap = if let Some(first) = group.filters().first()
        && !crate::filter::needs_source(first)
    {
        new_layer(ibbox)?
    } else if layer != ibbox {
        // Cropping a path can change its antialiasing even well inside the
        // crop. Preserve the original clip and crop the rasterized pixels.
        let (source_ctx, source_ts) = local(layer)?;
        let crop = ibbox.translate(-layer.x(), -layer.y())?;
        render_cropped_source(group, &source_ctx, source_ts, crop)?
    } else {
        let mut pixmap = new_layer(layer)?;
        render_nodes(group, &ctx, transform, &mut pixmap.as_mut());
        pixmap
    };

    if let Some((last, filters)) = group.filters().split_last() {
        for filter in filters {
            crate::filter::apply(filter, transform, &mut sub_pixmap, None);
        }
        // Only the last filter can discard the input margin. Earlier filters
        // may have to supply pixels outside the visible area to the next one.
        let output = if visible != ibbox && group.mask().is_none() && group.clip_path().is_none() {
            visible.translate(-ibbox.x(), -ibbox.y())
        } else {
            None
        };
        crate::filter::apply(last, transform, &mut sub_pixmap, output);
    }

    if let Some(clip_path) = group.clip_path() {
        crate::clip::apply(clip_path, transform, &mut sub_pixmap);
    }

    if let Some(mask) = group.mask() {
        crate::mask::apply(mask, &ctx, transform, &mut sub_pixmap);
    }

    Some((sub_pixmap, ibbox))
}

fn new_layer(bounds: tiny_skia::IntRect) -> Option<tiny_skia::Pixmap> {
    tiny_skia::Pixmap::new(bounds.width(), bounds.height())
        .log_none(|| log::warn!("Failed to allocate a group layer for: {:?}.", bounds))
}

fn render_cropped_source(
    group: &usvg::Group,
    ctx: &Context,
    transform: tiny_skia::Transform,
    crop: tiny_skia::IntRect,
) -> Option<tiny_skia::Pixmap> {
    // A lone child with opacity normally composites onto transparent black.
    // Copy just the overlap with the filter input and apply its opacity there,
    // avoiding a second full-size layer and a texture lookup for every pixel.
    let (pixels, bounds, opacity) = if let [usvg::Node::Group(child)] = group.children()
        && child.opacity() != usvg::Opacity::ONE
        && child.blend_mode() == usvg::BlendMode::Normal
        && child.filters().is_empty()
        && child.mask().is_none()
        && child.clip_path().is_none()
    {
        let ts = transform.pre_concat(child.transform());
        let Some((pixels, bounds)) = render_layer(child, ctx, ts) else {
            return new_layer(crop);
        };
        (pixels, bounds, child.opacity())
    } else {
        let mut pixels = new_layer(ctx.needed_bbox)?;
        render_nodes(group, ctx, transform, &mut pixels.as_mut());
        (pixels, ctx.needed_bbox, usvg::Opacity::ONE)
    };

    let mut source = new_layer(crop)?;
    let Some(area) = bounds.intersect(&crop) else {
        return Some(source);
    };
    let from = area.translate(-bounds.x(), -bounds.y())?;
    let to = area.translate(-crop.x(), -crop.y())?;
    let src = pixels
        .pixels()
        .chunks_exact(bounds.width() as usize)
        .skip(from.y() as usize);
    let dst = source
        .pixels_mut()
        .chunks_exact_mut(crop.width() as usize)
        .skip(to.y() as usize);
    for (src, dst) in src.zip(dst).take(area.height() as usize) {
        dst[to.left() as usize..to.right() as usize]
            .copy_from_slice(&src[from.left() as usize..from.right() as usize]);
    }

    if opacity != usvg::Opacity::ONE {
        let mut paint = tiny_skia::Paint {
            blend_mode: tiny_skia::BlendMode::DestinationIn,
            // Match the precision of the pattern shader in render_group.
            force_hq_pipeline: true,
            anti_alias: false,
            ..tiny_skia::Paint::default()
        };
        let mut color = tiny_skia::Color::BLACK;
        color.set_alpha(opacity.get());
        paint.set_color(color);
        source.fill_rect(to.to_rect(), &paint, tiny_skia::Transform::identity(), None);
    }
    Some(source)
}

fn convert_blend_mode(mode: usvg::BlendMode) -> tiny_skia::BlendMode {
    match mode {
        usvg::BlendMode::Normal => tiny_skia::BlendMode::SourceOver,
        usvg::BlendMode::Multiply => tiny_skia::BlendMode::Multiply,
        usvg::BlendMode::Screen => tiny_skia::BlendMode::Screen,
        usvg::BlendMode::Overlay => tiny_skia::BlendMode::Overlay,
        usvg::BlendMode::Darken => tiny_skia::BlendMode::Darken,
        usvg::BlendMode::Lighten => tiny_skia::BlendMode::Lighten,
        usvg::BlendMode::ColorDodge => tiny_skia::BlendMode::ColorDodge,
        usvg::BlendMode::ColorBurn => tiny_skia::BlendMode::ColorBurn,
        usvg::BlendMode::HardLight => tiny_skia::BlendMode::HardLight,
        usvg::BlendMode::SoftLight => tiny_skia::BlendMode::SoftLight,
        usvg::BlendMode::Difference => tiny_skia::BlendMode::Difference,
        usvg::BlendMode::Exclusion => tiny_skia::BlendMode::Exclusion,
        usvg::BlendMode::Hue => tiny_skia::BlendMode::Hue,
        usvg::BlendMode::Saturation => tiny_skia::BlendMode::Saturation,
        usvg::BlendMode::Color => tiny_skia::BlendMode::Color,
        usvg::BlendMode::Luminosity => tiny_skia::BlendMode::Luminosity,
        usvg::BlendMode::PlusLighter => tiny_skia::BlendMode::Plus,
    }
}

#[cfg(test)]
mod tests {
    use tiny_skia::{IntRect, Pixmap, Transform};

    fn filtered_group(primitives: &str) -> usvg::Tree {
        filtered_content(
            primitives,
            r#"<rect x="32" y="50" width="50" height="135" fill="blue"/>
                <rect x="109" y="91" width="100" height="80" fill="orange"/>"#,
        )
    }

    fn filtered_content(primitives: &str, content: &str) -> usvg::Tree {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
            <filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">
                {primitives}
            </filter>
            <g filter="url(#f)">{content}</g>
        </svg>"#
        );
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap()
    }

    #[test]
    fn filtered_layer_size() {
        let layer = IntRect::from_xywh(0, 0, 256, 256).unwrap();
        let tile = IntRect::from_xywh(87, 73, 107, 103).unwrap();
        let bounds = |primitives| {
            let tree = filtered_group(primitives);
            let usvg::Node::Group(group) = &tree.root().children()[0] else {
                panic!()
            };
            crate::filter::layer_bounds(group, Transform::identity(), layer, tile).unwrap()
        };

        assert_eq!(bounds("<feTurbulence/>"), tile);
        let blur = bounds(r#"<feGaussianBlur stdDeviation="7"/>"#);
        assert!(blur.contains(&tile));
        assert_ne!(blur, layer);
        assert_eq!(bounds("<feTile/>"), layer);
    }

    #[test]
    fn filtered_tile_matches_full_render() {
        for primitives in [
            r#"<feGaussianBlur stdDeviation="7 3"/>"#,
            r#"<feGaussianBlur stdDeviation="5" x="115" y="83" width="50" height="70"/>"#,
            r#"<feGaussianBlur in="SourceAlpha" stdDeviation="5"/>"#,
            r#"<feDropShadow dx="23" dy="-17" stdDeviation="4"/>"#,
            r#"<feOffset dx="19" dy="-24"/><feMorphology operator="dilate" radius="4"/>
               <feGaussianBlur stdDeviation="5"/><feBlend in2="SourceGraphic"/>"#,
            r#"<feTurbulence baseFrequency="0.25" numOctaves="2"/><feColorMatrix type="saturate" values="0.5"/>"#,
        ] {
            check_tile(&filtered_group(primitives), primitives);
        }
    }

    #[test]
    fn cropped_filter_keeps_fractional_origin() {
        for effect in [
            r#"<feTurbulence baseFrequency="0.54 0.32" numOctaves="2"/>"#,
            r#"<feFlood x="4.9" y="4.8" width="60" height="80" flood-color="cyan"/>"#,
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
                <filter id="f" filterUnits="userSpaceOnUse" x="-64" y="-64" width="256" height="256">
                    {effect}
                </filter>
                <rect width="100" height="100" filter="url(#f)"/>
            </svg>"#
            );
            let tree =
                usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default())
                    .unwrap();
            // The filter starts 64 pixels before the tile on each axis.
            // The flood should start at exactly (5, 5) in the tile.
            let mut full = Pixmap::new(257, 257).unwrap();
            crate::render(
                &tree,
                Transform::from_translate(64.1, 64.2),
                &mut full.as_mut(),
            );
            let mut tile = Pixmap::new(100, 100).unwrap();
            crate::render(
                &tree,
                Transform::from_translate(0.1, 0.2),
                &mut tile.as_mut(),
            );
            let crop = full
                .clone_rect(IntRect::from_xywh(64, 64, 100, 100).unwrap())
                .unwrap();
            assert_eq!(tile, crop, "{effect}");
        }
    }

    #[test]
    fn blurred_opacity_group_matches_full_render() {
        // Exercise both sides of the crop and the rounding of 0.3 * 255.
        for content in [
            r#"<circle cx="84" cy="108" r="69.75" opacity="0.3" fill="white"/>"#,
            r#"<g opacity="0.5" transform="translate(1.5 0)">
                <rect width="256" height="256" fill="blue"/>
                <circle cx="146" cy="163" r="64.5" fill="orange"/>
            </g>"#,
        ] {
            let tree = filtered_content(r#"<feGaussianBlur stdDeviation="7"/>"#, content);
            check_tile(&tree, content);
        }
    }

    fn check_tile(tree: &usvg::Tree, case: &str) {
        let mut full = Pixmap::new(256, 256).unwrap();
        crate::render(tree, Transform::identity(), &mut full.as_mut());
        // Neither coordinate is aligned with the blur's downsampling grid.
        let mut tile = Pixmap::new(107, 103).unwrap();
        crate::render(
            tree,
            Transform::from_translate(-87.0, -73.0),
            &mut tile.as_mut(),
        );
        for y in 0..tile.height() {
            for x in 0..tile.width() {
                assert_eq!(
                    tile.pixel(x, y),
                    full.pixel(x + 87, y + 73),
                    "{case} at {x},{y}"
                );
            }
        }
    }

    // Derived from https://github.com/servo/servo/issues/42258.
    #[test]
    fn filter_bbox_outside_int_rect() {
        let svg = r#"<svg filter="url(#f)"><filter id="f" x="2em"><feFlood/></filter><path d="M0 0H1e8V1"/></svg>"#;
        let tree =
            usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
                .unwrap();
        let mut pixmap = tiny_skia::Pixmap::new(1, 1).unwrap();

        // Just make sure we don't panic.
        crate::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
    }
}
