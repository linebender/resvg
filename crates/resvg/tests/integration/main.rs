// Copyright 2020 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use tiny_skia::{IntSize, Pixmap, PremultipliedColorU8, Transform};

#[rustfmt::skip]
mod render;

mod extra;

static GLOBAL_FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
    let mut fontdb = usvg::fontdb::Database::new();

    // Load fonts in a deterministic order.
    let mut paths: Vec<_> = std::fs::read_dir("tests/fonts")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();

    for path in paths {
        fontdb.load_font_file(&path).unwrap();
    }

    fontdb.set_serif_family("Noto Serif");
    fontdb.set_sans_serif_family("Noto Sans");
    fontdb.set_cursive_family("Yellowtail");
    fontdb.set_fantasy_family("Sedgwick Ave Display");
    fontdb.set_monospace_family("Noto Mono");
    usvg::FontdbResolver::new(move || fontdb)
});

fn render(name: &str) -> usize {
    compare(name, |tree| {
        let size = tree.size().to_int_size().scale_to_width(300).unwrap();
        let transform = Transform::from_scale(
            size.width() as f32 / tree.size().width(),
            size.height() as f32 / tree.size().height(),
        );
        render_tree(tree, size, transform)
    })
}

fn render_extra(name: &str) -> usize {
    render_extra_with_scale(name, 1.0)
}

fn render_extra_with_scale(name: &str, scale: f32) -> usize {
    compare(name, |tree| {
        let size = tree.size().to_int_size().scale_by(scale).unwrap();
        render_tree(tree, size, Transform::from_scale(scale, scale))
    })
}

fn render_node(name: &str, id: &str) -> usize {
    compare(name, |tree| {
        let node = tree.node_by_id(id).unwrap();
        let size = node.abs_layer_bounding_box().unwrap().size().to_int_size();
        let mut pixmap = Pixmap::new(size.width(), size.height()).unwrap();
        resvg::render_node(node, Transform::identity(), &mut pixmap.as_mut()).unwrap();
        pixmap
    })
}

fn render_tree(tree: &usvg::Tree, size: IntSize, transform: Transform) -> Pixmap {
    let mut pixmap = Pixmap::new(size.width(), size.height()).unwrap();
    resvg::render(tree, transform, &mut pixmap.as_mut());
    pixmap
}

/// Returns the number of pixels that differ from the reference image.
fn compare(name: &str, render: impl FnOnce(&usvg::Tree) -> Pixmap) -> usize {
    let svg_path = Path::new("tests").join(format!("{name}.svg"));
    let png_path = svg_path.with_extension("png");

    let opt = usvg::Options {
        resources_dir: svg_path.parent().map(Path::to_owned),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        font: &*GLOBAL_FONTS,
        ..usvg::Resolvers::default()
    };
    let svg_data = std::fs::read(&svg_path).unwrap();
    let tree = usvg::Tree::from_data(&svg_data, &opt, &resolvers).unwrap();
    let pixmap = render(&tree);

    // PNG doesn't use premultiplied alpha, so both images have to be rounded in the same way.
    let actual = Pixmap::decode_png(&pixmap.encode_png().unwrap()).unwrap();
    let diff = Pixmap::load_png(&png_path).map(|expected| get_diff(&expected, &actual));

    match diff {
        Ok(None) => 0,
        _ if std::env::var_os("MAKE_REF").is_some() => {
            pixmap.save_png(&png_path).unwrap();
            Command::new("oxipng")
                .args(["-o", "6", "-Z"])
                .arg(&png_path)
                .output()
                .unwrap();
            panic!("new reference image created");
        }
        Ok(Some((image, count))) => {
            std::fs::create_dir_all("tests/diffs").unwrap();
            image
                .save_png(format!("tests/diffs/{}.png", name.replace('/', "_")))
                .unwrap();
            count
        }
        Err(e) => panic!("failed to load the reference image: {e}"),
    }
}

/// Returns the expected image, the difference and the actual image side by side, and the number of
/// pixels that differ.
fn get_diff(expected: &Pixmap, actual: &Pixmap) -> Option<(Pixmap, usize)> {
    let width = expected.width().max(actual.width());
    let height = expected.height().max(actual.height());
    let mut diff = Pixmap::new(3 * width, height).unwrap();
    let mut count = 0;

    // `Pixmap::pixel` only checks that the resulting index is valid.
    let pixel = |image: &Pixmap, x, y| image.pixel(x, y).filter(|_| x < image.width());

    for (y, row) in (0..height).zip(diff.pixels_mut().chunks_mut(3 * width as usize)) {
        for x in 0..width {
            let (e, a) = (pixel(expected, x, y), pixel(actual, x, y));
            let same = e.zip(a).is_some_and(|(e, a)| is_similar(e, a));
            let red = if same { 0 } else { 255 };
            let mark = PremultipliedColorU8::from_rgba(red, 0, 0, 255);
            count += usize::from(!same);

            for (column, pixel) in [e, mark, a].into_iter().enumerate() {
                row[column * width as usize + x as usize] =
                    pixel.unwrap_or(PremultipliedColorU8::TRANSPARENT);
            }
        }
    }

    (count > 0).then_some((diff, count))
}

fn is_similar(a: PremultipliedColorU8, b: PremultipliedColorU8) -> bool {
    let channels = |c: PremultipliedColorU8| [c.red(), c.green(), c.blue(), c.alpha()];

    std::iter::zip(channels(a), channels(b)).all(|(a, b)| a.abs_diff(b) <= 1)
}
