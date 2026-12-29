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

#[cfg(feature = "memmap-fonts")] // Required by the resvg binary.
#[test]
fn cli_background_is_not_a_blend_backdrop() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use tiny_skia::{Pixmap, PremultipliedColorU8};

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="3" height="1">
        <g id="ink" style="mix-blend-mode:screen">
            <path fill="red" d="M0 0h1v1H0z M2 0h1v1H2z"/>
        </g>
    </svg>"#;
    let red = PremultipliedColorU8::from_rgba(255, 0, 0, 255).unwrap();
    let white = PremultipliedColorU8::from_rgba(255, 255, 255, 255).unwrap();

    for export in [
        &[][..],
        &["--export-area-drawing"],
        &["--export-id", "ink"],
        &["--export-id", "ink", "--export-area-page"],
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_resvg"))
            .args(["--skip-system-fonts", "--resources-dir", "."])
            .args(["--background", "white"])
            .args(export)
            .args(["-", "-c"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(svg).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let image = Pixmap::decode_png(&output.stdout).unwrap();
        assert_eq!(image.pixels(), [red, white, red], "{export:?}");
    }
}
