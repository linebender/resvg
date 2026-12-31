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

fn render_inline_text(svg: &str) -> (usvg::Tree, tiny_skia::Pixmap) {
    let resolvers = usvg::Resolvers {
        font: &*crate::GLOBAL_FONTS,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers).unwrap();
    let pixmap = crate::render_tree(
        &tree,
        tree.size().to_int_size(),
        tiny_skia::Transform::identity(),
    );
    (tree, pixmap)
}

#[test]
fn inline_effects_match_the_same_effect_on_all_text() {
    for element in ["tspan", "textPath"] {
        let href = if element == "textPath" {
            r##"href="#p""##
        } else {
            ""
        };
        let render = |outer: &str, inner: &str| {
            render_inline_text(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">
                <defs>
                    <path id="p" d="M10 85Q90 15 190 85"/>
                    <filter id="f"><feGaussianBlur stdDeviation="3"/></filter>
                    <clipPath id="c"><rect width="50" height="120"/></clipPath>
                    <mask id="m"><rect width="75" height="120" fill="gray"/></mask>
                </defs>
                <text font-family="Noto Sans" font-size="26" x="10" y="80" {outer}><{element} {href} {inner}>Testing</{element}></text>
            </svg>"##
            ))
        };
        let plain = render("", "").1;
        for effect in [
            r#"opacity=".5""#,
            r#"clip-path="url(#c)""#,
            r#"mask="url(#m)""#,
            r#"filter="url(#f)""#,
        ] {
            let (tree, actual) = render("", effect);
            assert_ne!(actual, plain, "{element} {effect}");
            assert_eq!(actual, render(effect, "").1, "{element} {effect}");
            let svg = tree.to_string(&usvg::WriteOptions {
                preserve_text: true,
                ..Default::default()
            });
            assert_eq!(actual, render_inline_text(&svg).1, "{element} {effect}");
            if element == "textPath" {
                let doc = usvg::roxmltree::Document::parse(&svg).unwrap();
                let path = doc
                    .descendants()
                    .find(|n| n.has_tag_name("textPath"))
                    .unwrap();
                assert!(path.has_attribute(effect.split_once('=').unwrap().0));
            }
        }
    }
}

#[test]
fn nested_span_opacity_is_applied_once_across_positioned_chunks() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="150" height="60">
        <text font-family="Noto Sans" font-size="32" y="45"><tspan opacity=".5" x="5">H<tspan x="5">H</tspan><tspan x="55" opacity=".5">H</tspan></tspan><tspan x="105">H</tspan></text>
    </svg>"#;
    let (tree, image) = render_inline_text(svg);
    let alpha = |column| {
        image
            .pixels()
            .chunks_exact(image.width() as usize)
            .flat_map(|row| &row[column..column + 50])
            .map(|p| p.alpha())
            .max()
            .unwrap()
    };
    // The two overlapping Hs share one opacity group. The last H is outside it.
    assert_eq!([alpha(0), alpha(50), alpha(100)], [128, 64, 255]);
    let saved = tree.to_string(&usvg::WriteOptions {
        preserve_text: true,
        ..Default::default()
    });
    assert_eq!(render_inline_text(&saved).1, image);
}

#[test]
fn span_filter_uses_the_full_text_box_and_expands_the_parent_layer() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">
        <filter id="f" x="0" y="0" width="1" height="3"><feOffset dy="40"/></filter>
        <g opacity=".8"><text id="label" font-family="Noto Sans" font-size="24" x="10" y="40">First<tspan filter="url(#f)">Second</tspan></text></g>
    </svg>"#;
    let (tree, image) = render_inline_text(svg);
    let text = tree.node_by_id("label").unwrap();
    let bbox = text.bounding_box().unwrap();
    let region = tree.filters()[0].rect();
    assert_eq!(region.x(), bbox.x());
    assert_eq!(region.width(), bbox.width());
    assert!(image.pixels()[200 * 55..].iter().any(|p| p.alpha() != 0));
}
