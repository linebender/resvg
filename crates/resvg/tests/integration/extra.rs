// Copyright 2023 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{render_extra, render_extra_with_scale, render_node};

#[test]
fn group_with_only_transform() {
    assert_eq!(render_extra("extra/group-with-only-transform"), 0);
}

#[test]
fn subpixel_rect_position() {
    assert_eq!(render_extra("extra/subpixel-rect-position"), 0);
}

#[test]
fn transformed_rect() {
    assert_eq!(render_extra("extra/transformed-rect"), 0);
}

#[test]
fn hidden_element() {
    assert_eq!(render_extra("extra/hidden-element"), 0);
}

#[test]
fn simple_stroke() {
    assert_eq!(render_extra("extra/simple-stroke"), 0);
}

#[test]
fn fill_and_stroke() {
    assert_eq!(render_extra("extra/fill-and-stroke"), 0);
}

#[test]
fn paint_order_stroke() {
    assert_eq!(render_extra("extra/paint-order=stroke"), 0);
}

#[test]
fn stroke_linecap_square() {
    assert_eq!(render_extra("extra/stroke-linecap=square"), 0);
}

#[test]
fn miter_join_with_acute_angle() {
    assert_eq!(render_extra("extra/miter-join-with-acute-angle"), 0);
}

#[test]
fn horizontal_line() {
    assert_eq!(render_extra("extra/horizontal-line"), 0);
}

#[test]
fn horizontal_line_no_stroke() {
    assert_eq!(render_extra("extra/horizontal-line-no-stroke"), 0);
}

#[test]
fn filter_region_precision() {
    assert_eq!(
        render_extra_with_scale("extra/filter-region-precision", 10.0),
        0
    );
}

#[test]
fn translate_outside_viewbox() {
    assert_eq!(render_extra("extra/translate-outside-viewbox"), 0);
}

#[test]
fn render_node_filter_on_empty_group() {
    assert_eq!(render_node("extra/filter-on-empty-group", "g1"), 0);
}

#[test]
fn render_node_filter_with_transform_on_shape() {
    assert_eq!(render_node("extra/filter-with-transform-on-shape", "g1"), 0);
}

// https://github.com/linebender/resvg/issues/427
#[test]
fn embedded_svg_filter_overflow() {
    // The flood extends beyond the inner SVG on all four sides.
    let inner = r#"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>
        <filter id='f' x='-50%' y='-50%' width='200%' height='200%'>
            <feFlood flood-color='red'/>
        </filter>
        <rect width='10' height='10' filter='url(%23f)'/>
    </svg>"#;
    let inner = inner.replace('<', "%3C");
    for (overflow, clipped) in [
        ("", true),
        ("overflow='hidden'", true),
        ("overflow='visible'", false),
    ] {
        let svg = format!(
            r#"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'>
            <image x='5' y='4' width='20' height='20' transform='translate(7 10)'
                {overflow} href="data:image/svg+xml,{inner}"/>
        </svg>"#
        );
        let parse = |s| {
            usvg::Tree::from_str(s, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap()
        };
        let tree = parse(&svg);
        let render = |tree: &usvg::Tree| {
            crate::render_tree(
                tree,
                tree.size().to_int_size(),
                tiny_skia::Transform::identity(),
            )
        };
        let pixels = render(&tree);
        for y in 0..48 {
            for x in 0..48 {
                let inside = if clipped {
                    (12..32).contains(&x) && (14..34).contains(&y)
                } else {
                    (2..42).contains(&x) && (4..44).contains(&y)
                };
                assert_eq!(
                    pixels.pixel(x, y).unwrap().alpha(),
                    if inside { 255 } else { 0 },
                    "{overflow} at {x},{y}"
                );
            }
        }
        assert_eq!(
            pixels,
            render(&parse(&tree.to_string(&usvg::WriteOptions::default())))
        );
    }
}
