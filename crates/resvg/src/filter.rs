// Copyright 2018 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use filtra::cpu;
use filtra::types as ft;

/// A generator such as feTurbulence can replace the source entirely.
pub(crate) fn needs_source(filter: &usvg::filter::Filter) -> bool {
    filter.nodes().iter().any(|node| {
        node.inputs
            .iter()
            .any(|input| matches!(input, ft::Input::SourceGraphic | ft::Input::SourceAlpha))
    })
}

/// Limit a filtered layer to the output and all the intermediate pixels it can read.
/// `transform` maps user coordinates into the original, uncropped layer.
/// Filtra runs the whole chain in a single pixmap. Walking backwards and keeping the
/// union at each step also covers branches that read an earlier result or SourceGraphic.
pub(crate) fn layer_bounds(
    group: &usvg::Group,
    transform: tiny_skia::Transform,
    layer: tiny_skia::IntRect,
    needed: tiny_skia::IntRect,
) -> Option<tiny_skia::IntRect> {
    use ft::Primitive::*;

    let visible = layer.intersect(&needed)?;
    // Changing the raster clip of a mask or clip path can change curve antialiasing.
    if visible == layer || group.mask().is_some() || group.clip_path().is_some() {
        return Some(layer);
    }

    let (sx, sy) = transform.get_scale();
    let mut x = Extent::new(visible.left(), visible.right());
    let mut y = Extent::new(visible.top(), visible.bottom());
    for filter in group.filters().iter().rev() {
        for node in filter.nodes().iter().rev() {
            match &node.primitive {
                GaussianBlur(b) => {
                    x.blur(b.std_dev_x * sx);
                    y.blur(b.std_dev_y * sy);
                }
                DropShadow(s) => {
                    x.offset(s.dx * sx);
                    y.offset(s.dy * sy);
                    x.blur(s.std_dev_x * sx);
                    y.blur(s.std_dev_y * sy);
                }
                Offset(o) => {
                    x.offset(o.dx * sx);
                    y.offset(o.dy * sy);
                }
                Morphology(m) => {
                    x.grow((m.radius_x * sx).max(0.0).ceil() as i32);
                    y.grow((m.radius_y * sy).max(0.0).ceil() as i32);
                }
                DisplacementMap(m) => {
                    x.grow((m.scale.abs() * sx * 0.5).ceil() as i32);
                    y.grow((m.scale.abs() * sy * 0.5).ceil() as i32);
                }
                DiffuseLighting(_) | SpecularLighting(_) => {
                    x.grow(1);
                    y.grow(1);
                }
                ConvolveMatrix(c) if c.edge_mode != ft::EdgeMode::Wrap => {
                    x.grow(i32::try_from(c.order_x).unwrap_or(i32::MAX));
                    y.grow(i32::try_from(c.order_y).unwrap_or(i32::MAX));
                }
                // A sample may come from the opposite edge of the input.
                Tile(_) | ConvolveMatrix(_) => return Some(layer),
                // feImage rasterizes another tree into the filter buffer.
                Image(_) => return Some(layer),
                Blend(_) | ColorMatrix(_) | ComponentTransfer(_) | Composite(_) | Flood(_)
                | Merge(_) | Turbulence(_) => {}
            }
        }
    }

    let left = x.aligned_start(layer.left());
    let top = y.aligned_start(layer.top());
    let dx = (left - layer.left()) as f32;
    let dy = (top - layer.top()) as f32;
    if dx != 0.0 || dy != 0.0 {
        // Filtra rounds the transformed edges out to whole pixels. Moving the
        // origin can change that rounding for edges close to a pixel boundary.
        let unchanged = |rect: ft::Rect| {
            same_edges(rect.x, rect.width, sx, transform.tx, dx)
                && same_edges(rect.y, rect.height, sy, transform.ty, dy)
        };
        for filter in group.filters() {
            if !unchanged(filter.region) || !filter.subregions().into_iter().all(unchanged) {
                return Some(layer);
            }
        }
    }

    tiny_skia::IntRect::from_ltrb(
        left,
        top,
        x.end.min(layer.right()),
        y.end.min(layer.bottom()),
    )
}

fn same_edges(start: f32, size: f32, scale: f32, origin: f32, shift: f32) -> bool {
    let end = (start + size) * scale;
    let start = start * scale;
    let shifted = origin - shift;
    (start + origin).floor() - shift == (start + shifted).floor()
        && (end + origin).ceil() - shift == (end + shifted).ceil()
}

/// Required columns or rows of the layer, in layer coordinates.
struct Extent {
    start: i32,
    end: i32,
    grid: i32,
}

impl Extent {
    fn new(start: i32, end: i32) -> Self {
        Self {
            start,
            end,
            grid: 1,
        }
    }

    fn offset(&mut self, delta: f32) {
        let delta = delta.round() as i32;
        self.start = self.start.saturating_sub(delta.max(0));
        self.end = self.end.saturating_sub(delta.min(0));
    }

    fn grow(&mut self, radius: i32) {
        self.start = self.start.saturating_sub(radius);
        self.end = self.end.saturating_add(radius);
    }

    fn blur(&mut self, sigma: f32) {
        // Filtra halves the image until the remaining sigma is at most two.
        // Each level reads up to four more fine pixels for down/up-sampling.
        // Round the three-sigma kernel out on the coarsest possible grid.
        let mut grid = 1i32;
        let mut sigma = sigma.max(0.0);
        while sigma > 2.0 {
            let Some(next) = grid.checked_mul(2) else {
                self.start = i32::MIN;
                self.end = i32::MAX;
                return;
            };
            grid = next;
            sigma *= 0.5;
        }
        self.grid = self.grid.max(grid);
        let kernel = grid.saturating_mul((3.0 * sigma).ceil() as i32);
        self.grow(kernel.saturating_add((grid - 1).saturating_mul(4)));
    }

    // Moving the origin by a fraction of a sampling step changes the blur.
    fn aligned_start(&self, origin: i32) -> i32 {
        let start = self.start.max(origin);
        start - (start - origin) % self.grid
    }
}

pub(crate) fn apply(
    filter: &usvg::filter::Filter,
    ts: tiny_skia::Transform,
    source: &mut tiny_skia::Pixmap,
    output: Option<tiny_skia::IntRect>,
) {
    let (sx, sy) = ts.get_scale();
    let transform = filtra::Transform::new(sx, sy, ts.tx, ts.ty);

    let (width, height) = (source.width(), source.height());
    let pixmap = cpu::PixmapMut::from_data(source.data_mut(), width, height);
    let mut pool = cpu::BufferPool::new(0);
    let restricted = output.and_then(|rect| visible_blur(filter, transform, rect));
    let filter = restricted.as_ref().unwrap_or(filter);
    filtra::apply(
        filter,
        pixmap,
        &mut pool,
        transform,
        |root, subregion, rect, data| {
            render_image(root, subregion, transform, rect, data);
        },
    );
}

// Leave the filter region (and hence SourceGraphic) intact. Constraining the
// blur's output lets Filtra skip upsampling and color conversion in the margin.
fn visible_blur(
    filter: &usvg::filter::Filter,
    ts: filtra::Transform,
    output: tiny_skia::IntRect,
) -> Option<ft::Filter<usvg::Group>> {
    let [node] = filter.nodes() else { return None };
    if !matches!(node.primitive, ft::Primitive::GaussianBlur(_))
        || node.subregion != ft::Subregion::default()
    {
        return None;
    }

    let region = ft::Rect::new(
        (output.x() as f32 - ts.tx) / ts.sx,
        (output.y() as f32 - ts.ty) / ts.sy,
        output.width() as f32 / ts.sx,
        output.height() as f32 / ts.sy,
    );
    // At extreme scales, rounding the user-space rectangle can lose pixels.
    if !((region.x * ts.sx + ts.tx).floor() <= output.left() as f32
        && (region.y * ts.sy + ts.ty).floor() <= output.top() as f32
        && ((region.x + region.width) * ts.sx + ts.tx).ceil() >= output.right() as f32
        && ((region.y + region.height) * ts.sy + ts.ty).ceil() >= output.bottom() as f32)
    {
        return None;
    }
    let mut blur = ft::Filter::new(filter.region);
    let mut node = node.clone();
    node.subregion = region.into();
    blur.push(node);
    Some(blur)
}

fn render_image(
    root: &usvg::Group,
    subregion: ft::Rect,
    transform: filtra::Transform,
    rect: filtra::IntRect,
    data: &mut [u8],
) {
    let (width, height) = (rect.width(), rect.height());
    let Some(mut target) = tiny_skia::PixmapMut::from_bytes(data, width, height) else {
        return;
    };

    // usvg places the content relative to the top-left corner of the subregion.
    let ts = tiny_skia::Transform::from_row(
        transform.sx,
        0.0,
        0.0,
        transform.sy,
        subregion.x * transform.sx + transform.tx - rect.x0 as f32,
        subregion.y * transform.sy + transform.ty - rect.y0 as f32,
    );
    let bbox = tiny_skia::IntRect::from_xywh(0, 0, width, height).unwrap();
    let ctx = crate::render::Context {
        max_bbox: bbox,
        needed_bbox: bbox,
    };

    crate::render::render_nodes(root, &ctx, ts, &mut target);
}
