// Copyright 2018 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use tiny_skia_path::Rect;
use usvg::Color;

#[test]
fn gradient_stop_offset_overflowing_f32() {
    // `4e38` overflows f32 to infinity; parsing must not panic.
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <defs><linearGradient id='g'><stop offset='4e38'/></linearGradient></defs>\
        <rect width='1' height='1' fill='url(#g)'/>\
    </svg>";
    assert!(
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).is_ok()
    );
}

#[test]
fn clippath_with_invalid_child() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'>
        <clipPath id='clip1'>
            <rect/>
        </clipPath>
        <rect clip-path='url(#clip1)' width='10' height='10'/>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    // clipPath is invalid and should be removed together with rect.
    assert!(!tree.root().has_children());
}

#[test]
fn stylesheet_injection() {
    let svg = "<svg id='svg1' viewBox='0 0 200 200' xmlns='http://www.w3.org/2000/svg'>
    <style>
        #rect4 {
            fill: green
        }
    </style>
    <rect id='rect1' x='20' y='20' width='60' height='60'/>
    <rect id='rect2' x='120' y='20' width='60' height='60' fill='green'/>
    <rect id='rect3' x='20' y='120' width='60' height='60' style='fill: green'/>
    <rect id='rect4' x='120' y='120' width='60' height='60'/>
    <rect id='rect5' x='70' y='70' width='60' height='60' style='fill: green !important'/>
</svg>
";

    let stylesheet = "rect { fill: red }".to_string();

    let options = usvg::Options {
        style_sheet: Some(stylesheet),
        ..usvg::Options::default()
    };

    let tree = usvg::Tree::from_str(&svg, &options, &usvg::Resolvers::default()).unwrap();

    let usvg::Node::Path(first) = &tree.root().children()[0] else {
        unreachable!()
    };

    // Only the rects with no CSS attributes should be overridden.
    assert_eq!(
        first.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(second) = &tree.root().children()[1] else {
        unreachable!()
    };
    assert_eq!(
        second.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(third) = &tree.root().children()[2] else {
        unreachable!()
    };
    assert_eq!(
        third.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(0, 128, 0))
    );

    let usvg::Node::Path(fourth) = &tree.root().children()[3] else {
        unreachable!()
    };
    assert_eq!(
        fourth.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(0, 128, 0))
    );

    let usvg::Node::Path(fifth) = &tree.root().children()[4] else {
        unreachable!()
    };
    assert_eq!(
        fifth.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(0, 128, 0))
    );
}

#[test]
fn stylesheet_injection_with_important() {
    let svg = "<svg id='svg1' viewBox='0 0 200 200' xmlns='http://www.w3.org/2000/svg'>
    <style>
        #rect4 {
            fill: green
        }
    </style>
    <rect id='rect1' x='20' y='20' width='60' height='60'/>
    <rect id='rect2' x='120' y='20' width='60' height='60' fill='green'/>
    <rect id='rect3' x='20' y='120' width='60' height='60' style='fill: green'/>
    <rect id='rect4' x='120' y='120' width='60' height='60'/>
    <rect id='rect5' x='70' y='70' width='60' height='60' style='fill: green !important'/>
</svg>
";

    let stylesheet = "rect { fill: red !important }".to_string();

    let options = usvg::Options {
        style_sheet: Some(stylesheet),
        ..usvg::Options::default()
    };

    let tree = usvg::Tree::from_str(&svg, &options, &usvg::Resolvers::default()).unwrap();

    let usvg::Node::Path(first) = &tree.root().children()[0] else {
        unreachable!()
    };

    // All rects should be overridden, since we use `important`.
    assert_eq!(
        first.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(second) = &tree.root().children()[1] else {
        unreachable!()
    };
    assert_eq!(
        second.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(third) = &tree.root().children()[2] else {
        unreachable!()
    };
    assert_eq!(
        third.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(third) = &tree.root().children()[3] else {
        unreachable!()
    };
    assert_eq!(
        third.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );

    let usvg::Node::Path(third) = &tree.root().children()[4] else {
        unreachable!()
    };
    assert_eq!(
        third.fill().unwrap().paint(),
        &usvg::Paint::Color(Color::new_rgb(255, 0, 0))
    );
}

#[test]
fn simplify_paths() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'>
        <path d='M 10 20 L 10 30 Z Z Z'/>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    let path = &tree.root().children()[0];
    match path {
        usvg::Node::Path(path) => {
            // Make sure we have MLZ and not MLZZZ
            assert_eq!(path.data().verbs().len(), 3);
        }
        _ => unreachable!(),
    };
}

#[test]
fn size_detection_1() {
    let svg = "<svg viewBox='0 0 10 20' xmlns='http://www.w3.org/2000/svg'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(10.0, 20.0).unwrap());
}

#[test]
fn size_detection_2() {
    let svg =
        "<svg width='30' height='40' viewBox='0 0 10 20' xmlns='http://www.w3.org/2000/svg'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(30.0, 40.0).unwrap());
}

#[test]
fn size_detection_3() {
    let svg =
        "<svg width='50%' height='100%' viewBox='0 0 10 20' xmlns='http://www.w3.org/2000/svg'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(5.0, 20.0).unwrap());
}

#[test]
fn size_detection_4() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg'>
        <circle cx='18' cy='18' r='18'/>
    </svg>
    ";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(36.0, 36.0).unwrap());
    assert_eq!(tree.size(), usvg::Size::from_wh(36.0, 36.0).unwrap());
}

#[test]
fn size_detection_5() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(100.0, 100.0).unwrap());
}

#[test]
fn size_detection_6() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10' width='30'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(30.0, 30.0).unwrap());
}

#[test]
fn size_detection_7() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 20' width='30'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(30.0, 60.0).unwrap());
}

#[test]
fn size_detection_8() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10' height='30'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(30.0, 30.0).unwrap());
}

#[test]
fn size_detection_9() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 20' height='30'/>";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(15.0, 30.0).unwrap());
}

#[test]
fn invalid_size_1() {
    let svg = "<svg width='0' height='0' viewBox='0 0 10 20' xmlns='http://www.w3.org/2000/svg'/>";
    let result = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default());
    assert!(result.is_err());
}

#[test]
fn tree_is_send_and_sync() {
    fn ensure_send_and_sync<T: Send + Sync>() {}
    ensure_send_and_sync::<usvg::Tree>();
}

#[test]
fn path_transform() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>
        <path transform='translate(10)' d='M 0 0 L 10 10'/>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.root().children().len(), 1);

    let group_node = &tree.root().children()[0];
    assert!(matches!(group_node, usvg::Node::Group(_)));
    assert_eq!(
        group_node.abs_transform(),
        usvg::Transform::from_translate(10.0, 0.0)
    );

    let group = match group_node {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let path = &group.children()[0];
    assert!(matches!(path, usvg::Node::Path(_)));
    assert_eq!(
        path.abs_transform(),
        usvg::Transform::from_translate(10.0, 0.0)
    );
}

#[test]
fn path_transform_nested() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>
        <g transform='translate(20)'>
            <path transform='translate(10)' d='M 0 0 L 10 10'/>
        </g>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.root().children().len(), 1);

    let group_node1 = &tree.root().children()[0];
    assert!(matches!(group_node1, usvg::Node::Group(_)));
    assert_eq!(
        group_node1.abs_transform(),
        usvg::Transform::from_translate(20.0, 0.0)
    );

    let group1 = match group_node1 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let group_node2 = &group1.children()[0];
    assert!(matches!(group_node2, usvg::Node::Group(_)));
    assert_eq!(
        group_node2.abs_transform(),
        usvg::Transform::from_translate(30.0, 0.0)
    );

    let group2 = match group_node2 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let path = &group2.children()[0];
    assert!(matches!(path, usvg::Node::Path(_)));
    assert_eq!(
        path.abs_transform(),
        usvg::Transform::from_translate(30.0, 0.0)
    );
}

#[test]
fn path_transform_in_symbol_no_clip() {
    let svg = "
    <svg viewBox='0 0 100 100' xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>
        <defs>
            <symbol id='symbol1' overflow='visible'>
                <rect id='rect1' x='0' y='0' width='10' height='10'/>
            </symbol>
        </defs>
        <use id='use1' xlink:href='#symbol1' x='20'/>
    </svg>
    ";

    // Will be parsed as:
    // <svg width="100" height="100" viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
    //     <g id="use1">
    //         <g transform="matrix(1 0 0 1 20 0)">
    //             <path fill="#000000" stroke="none" d="M 0 0 L 10 0 L 10 10 L 0 10 Z"/>
    //         </g>
    //     </g>
    // </svg>

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let group_node1 = &tree.root().children()[0];
    assert!(matches!(group_node1, usvg::Node::Group(_)));
    assert_eq!(group_node1.id(), "use1");
    assert_eq!(group_node1.abs_transform(), usvg::Transform::default());

    let group1 = match group_node1 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let group_node2 = &group1.children()[0];
    assert!(matches!(group_node2, usvg::Node::Group(_)));
    assert_eq!(
        group_node2.abs_transform(),
        usvg::Transform::from_translate(20.0, 0.0)
    );

    let group2 = match group_node2 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let path = &group2.children()[0];
    assert!(matches!(path, usvg::Node::Path(_)));
    assert_eq!(
        path.abs_transform(),
        usvg::Transform::from_translate(20.0, 0.0)
    );
}

#[test]
fn path_transform_in_symbol_with_clip() {
    let svg = "
    <svg viewBox='0 0 100 100' xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>
        <defs>
            <symbol id='symbol1' overflow='hidden'>
                <rect id='rect1' x='0' y='0' width='10' height='10'/>
            </symbol>
        </defs>
        <use id='use1' xlink:href='#symbol1' x='20'/>
    </svg>
    ";

    // Will be parsed as:
    // <svg width="100" height="100" viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
    //     <defs>
    //         <clipPath id="clipPath1">
    //             <path fill="#000000" stroke="none" d="M 20 0 L 120 0 L 120 100 L 20 100 Z"/>
    //         </clipPath>
    //     </defs>
    //     <g id="use1" clip-path="url(#clipPath1)">
    //         <g>
    //             <g transform="matrix(1 0 0 1 20 0)">
    //                 <path fill="#000000" stroke="none" d="M 0 0 L 10 0 L 10 10 L 0 10 Z"/>
    //             </g>
    //         </g>
    //     </g>
    // </svg>

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let group_node1 = &tree.root().children()[0];
    assert!(matches!(group_node1, usvg::Node::Group(_)));
    assert_eq!(group_node1.id(), "use1");
    assert_eq!(group_node1.abs_transform(), usvg::Transform::default());

    let group1 = match group_node1 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let group_node2 = &group1.children()[0];
    assert!(matches!(group_node2, usvg::Node::Group(_)));
    assert_eq!(group_node2.abs_transform(), usvg::Transform::default());

    let group2 = match group_node2 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let group_node3 = &group2.children()[0];
    assert!(matches!(group_node3, usvg::Node::Group(_)));
    assert_eq!(
        group_node3.abs_transform(),
        usvg::Transform::from_translate(20.0, 0.0)
    );

    let group3 = match group_node3 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let path = &group3.children()[0];
    assert!(matches!(path, usvg::Node::Path(_)));
    assert_eq!(
        path.abs_transform(),
        usvg::Transform::from_translate(20.0, 0.0)
    );
}

#[test]
fn path_transform_in_svg() {
    let svg = "
    <svg viewBox='0 0 100 100' xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>
        <g id='g1' transform='translate(100 150)'>
            <svg id='svg1' width='100' height='50'>
                <rect id='rect1' width='10' height='10'/>
            </svg>
        </g>
    </svg>
    ";

    // Will be parsed as:
    // <svg width="100" height="100" viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
    //     <defs>
    //         <clipPath id="clipPath1">
    //             <path fill="#000000" stroke="none" d="M 0 0 L 100 0 L 100 50 L 0 50 Z"/>
    //         </clipPath>
    //     </defs>
    //     <g id="g1" transform="matrix(1 0 0 1 100 150)">
    //         <g id="svg1" clip-path="url(#clipPath1)">
    //             <path id="rect1" fill="#000000" stroke="none" d="M 0 0 L 10 0 L 10 10 L 0 10 Z"/>
    //         </g>
    //     </g>
    // </svg>

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let group_node1 = &tree.root().children()[0];
    assert!(matches!(group_node1, usvg::Node::Group(_)));
    assert_eq!(group_node1.id(), "g1");
    assert_eq!(
        group_node1.abs_transform(),
        usvg::Transform::from_translate(100.0, 150.0)
    );

    let group1 = match group_node1 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let group_node2 = &group1.children()[0];
    assert!(matches!(group_node2, usvg::Node::Group(_)));
    assert_eq!(group_node2.id(), "svg1");
    assert_eq!(
        group_node2.abs_transform(),
        usvg::Transform::from_translate(100.0, 150.0)
    );

    let group2 = match group_node2 {
        usvg::Node::Group(g) => g,
        _ => unreachable!(),
    };

    let path = &group2.children()[0];
    assert!(matches!(path, usvg::Node::Path(_)));
    assert_eq!(
        path.abs_transform(),
        usvg::Transform::from_translate(100.0, 150.0)
    );
}

#[test]
fn svg_without_xmlns() {
    let svg = "
    <svg viewBox='0 0 100 100'>
        <rect x='0' y='0' width='10' height='10'/>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(tree.size(), usvg::Size::from_wh(100.0, 100.0).unwrap());
}

#[test]
fn image_bbox_with_parent_transform() {
    let svg = "
    <svg viewBox='0 0 200 200' 
         xmlns='http://www.w3.org/2000/svg'
         xmlns:xlink='http://www.w3.org/1999/xlink'>
        <g transform='translate(25 25)'>
            <image id='image1' x='10' y='10' width='50' height='50' xlink:href='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAGQAAABkCAYAAABw4pVUAAABb0lEQVR4Xu3VUQ0AIAzEUOZfA87wAgkq+vGmoGlz2exz73IZAyNIpsUHEaTVQ5BYD0EEqRmI8fghgsQMxHAsRJCYgRiOhQgSMxDDsRBBYgZiOBYiSMxADMdCBIkZiOFYiCAxAzEcCxEkZiCGYyGCxAzEcCxEkJiBGI6FCBIzEMOxEEFiBmI4FiJIzEAMx0IEiRmI4ViIIDEDMRwLESRmIIZjIYLEDMRwLESQmIEYjoUIEjMQw7EQQWIGYjgWIkjMQAzHQgSJGYjhWIggMQMxHAsRJGYghmMhgsQMxHAsRJCYgRiOhQgSMxDDsRBBYgZiOBYiSMxADMdCBIkZiOFYiCAxAzEcCxEkZiCGYyGCxAzEcCxEkJiBGI6FCBIzEMOxEEFiBmI4FiJIzEAMx0IEiRmI4ViIIDEDMRwLESRmIIZjIYLEDMRwLESQmIEYjoUIEjMQw7EQQWIGYjgWIkjMQAzHQgSJGYjhWIggMQMxnAdKSlrwlejIDgAAAABJRU5ErkJggg=='/>
        </g>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let usvg::Node::Group(group_node1) = &tree.root().children()[0] else {
        unreachable!()
    };
    let usvg::Node::Group(group_node2) = &group_node1.children()[0] else {
        unreachable!()
    };
    let usvg::Node::Image(image_node) = &group_node2.children()[0] else {
        unreachable!()
    };

    assert_eq!(
        image_node.abs_bounding_box(),
        Rect::from_xywh(35.0, 35.0, 50.0, 50.0).unwrap()
    );
}

#[test]
fn no_text_nodes() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>
        <g transform='translate(20)'>
            <path transform='translate(10)' d='M 0 0 L 10 10'/>
        </g>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert!(!tree.has_text_nodes());
}

#[cfg(feature = "system-fonts")]
#[test]
fn flattened_text_should_inherit_absolute_transform() {
    let svg = "
    <svg viewBox='0 0 200 200' xmlns='http://www.w3.org/2000/svg'>
        <g transform='translate(20 20)'>
            <g transform='translate(20 20)'>
                <text x='32' y='100'>Text</text>
            </g>
        </g>
    </svg>
    ";

    let mut fontdb = usvg::fontdb::Database::new();
    fontdb.load_fonts_dir(env!("CARGO_MANIFEST_DIR").to_string() + "/../resvg/tests/fonts");
    let font_resolver = usvg::FontdbResolver::new(move || fontdb);
    let opts = usvg::Options {
        font_family: "Noto Sans".to_string(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        font: &font_resolver,
        ..usvg::Resolvers::default()
    };

    let tree = usvg::Tree::from_str(&svg, &opts, &resolvers).unwrap();

    let usvg::Node::Group(group0) = &tree.root().children()[0] else {
        unreachable!()
    };
    let usvg::Node::Group(group1) = &group0.children()[0] else {
        unreachable!()
    };
    let usvg::Node::Text(text) = &group1.children()[0] else {
        unreachable!()
    };
    let usvg::Node::Path(path) = &text.flattened().children()[0] else {
        unreachable!()
    };

    let t = path.abs_transform();

    assert_eq!(t.tx, 40.0);
    assert_eq!(t.ty, 40.0);

    assert_ne!(path.bounding_box(), path.abs_bounding_box());
    assert_eq!(
        path.bounding_box().unwrap().transform(t).unwrap(),
        path.abs_bounding_box().unwrap()
    );
}

#[test]
fn use_node_abs_transform() {
    let svg = "
    <svg viewBox='0 0 200 200'
         xmlns='http://www.w3.org/2000/svg'
         xmlns:xlink='http://www.w3.org/1999/xlink'>
        <defs>
            <rect id='rect1' x='0' y='0' width='100' height='100'/>
        </defs>
        <use xlink:href='#rect1' transform='matrix(0.5, 0, 0, 0.5, 20, 30)' />
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let usvg::Node::Group(group_node) = &tree.root().children()[0] else {
        unreachable!()
    };
    assert_eq!(group_node.abs_transform().get_scale(), (0.5, 0.5));

    let usvg::Node::Path(path_node) = &group_node.children()[0] else {
        unreachable!()
    };
    assert_eq!(path_node.abs_transform().get_scale(), (0.5, 0.5));
    assert_eq!(
        path_node.abs_bounding_box(),
        Rect::from_xywh(20.0, 30.0, 50.0, 50.0)
    );
}

#[test]
fn nested_svg_abs_bounding_box() {
    let svg = "
    <svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'>
        <svg transform='translate(10, 20)' width='50' height='50'>
            <path id='path' d='M 0 0 L 10 10'/>
        </svg>
    </svg>
    ";
    let tree =
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert_eq!(
        tree.node_by_id("path").unwrap().abs_bounding_box(),
        Some(Rect::from_xywh(10.0, 20.0, 10.0, 10.0).unwrap())
    );
}

#[test]
fn resolve_fr_from_referenced_radial_gradient() {
    let svg = "
    <svg viewBox='0 0 100 100' xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>
        <defs>
            <radialGradient id='base' gradientUnits='userSpaceOnUse' cx='50' cy='50' r='50' fx='50' fy='50' fr='25'>
                <stop offset='0%' stop-color='red'/>
                <stop offset='100%' stop-color='blue'/>
            </radialGradient>
            <radialGradient id='ref' href='#base' xlink:href='#base'/>
        </defs>
        <rect width='100' height='100' fill='url(#ref)'/>
    </svg>
    ";

    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();

    let usvg::Node::Path(path) = &tree.root().children()[0] else {
        unreachable!()
    };
    let usvg::Paint::RadialGradient(rg) = path.fill().unwrap().paint() else {
        unreachable!()
    };

    assert_eq!(rg.fr().get(), 25.0);
}

fn parse_with_max_nodes(svg: &str, max_nodes: usize) -> Result<usvg::Tree, usvg::Error> {
    let mut opt = usvg::Options::default();
    opt.limits.max_nodes = Some(max_nodes);
    usvg::Tree::from_str(svg, &opt, &usvg::Resolvers::default())
}

#[test]
fn max_nodes_counts_expanded_elements_and_text() {
    for (svg, count) in [
        ("<svg/>", 1),
        ("<svg><text>x</text></svg>", 3),
        (
            "<svg><g id='a'>x</g><text><tref href='#a'/></text></svg>",
            5,
        ),
        ("<svg><defs><g id='a'/></defs><use href='#a'/></svg>", 5),
    ] {
        assert!(parse_with_max_nodes(svg, count).is_ok(), "{svg}");
        assert!(
            matches!(
                parse_with_max_nodes(svg, count - 1),
                Err(usvg::Error::ElementsLimitReached)
            ),
            "{svg}"
        );
    }
}

#[test]
fn max_nodes_counts_each_use_instance() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <defs><g id='shape'><rect width='1' height='1'/><circle r='1'/></g></defs>\
        <use href='#shape'/><use href='#shape' x='2'/>\
    </svg>";

    // The root and definitions count as five nodes. Each use adds itself and three copies.
    assert!(parse_with_max_nodes(svg, 13).is_ok());
    assert!(matches!(
        parse_with_max_nodes(svg, 12),
        Err(usvg::Error::ElementsLimitReached)
    ));
}

#[test]
fn max_nodes_can_be_disabled() {
    let svg = "<svg><rect id='r' width='1' height='1'/></svg>";
    let mut opt = usvg::Options::default();
    let resolvers = usvg::Resolvers::default();
    assert_eq!(opt.limits.max_nodes, None);

    opt.limits.max_nodes = Some(1);
    assert!(matches!(
        usvg::Tree::from_str(svg, &opt, &resolvers),
        Err(usvg::Error::ElementsLimitReached)
    ));

    opt.limits.max_nodes = None;
    let tree = usvg::Tree::from_str(svg, &opt, &resolvers).unwrap();
    assert!(tree.node_by_id("r").is_some());
}

#[test]
fn max_nodes_applies_to_preparsed_and_nested_documents() {
    let xml = usvg::roxmltree::Document::parse("<svg><g/></svg>").unwrap();
    let data = xml.input_text().as_bytes();
    let mut opt = usvg::Options::default();
    let resolvers = usvg::Resolvers::default();

    opt.limits.max_nodes = Some(2);
    assert!(usvg::Tree::from_xmltree(&xml, &opt, &resolvers).is_ok());
    assert!(usvg::Tree::from_data_nested(data, &opt, &resolvers).is_ok());

    opt.limits.max_nodes = Some(1);
    assert!(matches!(
        usvg::Tree::from_xmltree(&xml, &opt, &resolvers),
        Err(usvg::Error::ElementsLimitReached)
    ));
    assert!(matches!(
        usvg::Tree::from_data_nested(data, &opt, &resolvers),
        Err(usvg::Error::ElementsLimitReached)
    ));
}

#[test]
fn max_nodes_applies_separately_to_nested_svg_images() {
    // Three nodes in the parent and four in the embedded SVG.
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <rect id='sibling' width='1' height='1'/>\
        <image id='nested' width='1' height='1' href=\"data:image/svg+xml,\
            %3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'%3E\
            %3Cg%3E%3Cg%3E%3Crect width='1' height='1'/%3E%3C/g%3E%3C/g%3E%3C/svg%3E\"/>\
    </svg>";

    let tree = parse_with_max_nodes(svg, 4).unwrap();
    assert!(tree.node_by_id("sibling").is_some());
    assert!(tree.node_by_id("nested").is_some());

    let tree = parse_with_max_nodes(svg, 3).unwrap();
    assert!(tree.node_by_id("sibling").is_some());
    assert!(tree.node_by_id("nested").is_none());
}

fn parse_with_resource_limit(svg: &str, max: Option<usize>) -> Result<usvg::Tree, usvg::Error> {
    let mut opt = usvg::Options::default();
    opt.limits.max_resource_instances = max;
    usvg::Tree::from_str(svg, &opt, &usvg::Resolvers::default())
}

#[track_caller]
fn assert_resource_count(svg: &str, count: usize) -> usvg::Tree {
    let tree = parse_with_resource_limit(svg, Some(count)).unwrap();
    assert!(tree.root().has_children());
    assert!(matches!(
        parse_with_resource_limit(svg, Some(count - 1)),
        Err(usvg::Error::ResourceLimitReached)
    ));
    tree
}

#[test]
fn max_resource_instances_counts_nested_markers_and_shared_resources() {
    // Two outer placements, each with a marker on its line.
    let markers = "<svg><defs>\
        <marker id='dot'><circle r='1'/></marker>\
        <marker id='line'><path d='M0 0L1 1' marker-end='url(#dot)'/></marker>\
        </defs><path d='M0 0L1 1L2 2' marker-start='url(#line)' marker-mid='url(#line)'/>\
    </svg>";
    assert_resource_count(markers, 4);

    // Both rectangles visit the same mask and clip path.
    let resources = "<svg><defs>\
        <mask id='m' maskUnits='userSpaceOnUse'><rect width='2' height='2'/></mask>\
        <clipPath id='c'><circle r='1'/></clipPath>\
        </defs><rect width='2' height='2' mask='url(#m)' clip-path='url(#c)'/>\
        <rect width='2' height='2' mask='url(#m)' clip-path='url(#c)'/>\
    </svg>";
    assert_resource_count(resources, 4);
}

#[test]
fn max_resource_instances_combines_placements_masks_and_clip_paths() {
    let svg = "<svg><defs>\
        <marker id='m'><circle r='1'/></marker>\
        <mask id='a' maskUnits='userSpaceOnUse'><rect width='10' height='10'/></mask>\
        <clipPath id='b'><rect width='10' height='10'/></clipPath>\
        </defs><path d='M1 1L2 2L3 1L4 2' stroke='red' marker-start='url(#m)' \
        marker-mid='url(#m)' marker-end='url(#m)' mask='url(#a)' clip-path='url(#b)'/>\
    </svg>";

    // Start, two middle placements, end, one mask and one clip path.
    assert_resource_count(svg, 6);
    let unlimited = parse_with_resource_limit(svg, None).unwrap();
    assert!(unlimited.root().has_children());
}

#[test]
fn max_resource_instances_counts_only_visited_masks() {
    let svg = "<svg><defs>\
        <mask id='a' maskUnits='userSpaceOnUse'><rect width='5' height='5'/></mask>\
        <mask id='b' maskUnits='userSpaceOnUse' mask='url(#a)'><rect width='5' height='5'/></mask>\
        </defs><rect width='2' height='2' mask='url(#b)'/>\
        <rect width='2' height='2' mask='url(#b)'/></svg>";

    // The first rectangle visits b and a. The second gets b from the cache.
    let tree = assert_resource_count(svg, 3);
    assert_eq!(tree.root().children().len(), 2);
}

#[test]
fn max_resource_instances_counts_only_visited_clip_paths() {
    let svg = "<svg><defs>\
        <clipPath id='a'><rect width='5' height='5'/></clipPath>\
        <clipPath id='b' clip-path='url(#a)'><rect width='5' height='5'/></clipPath>\
        </defs><rect width='2' height='2' clip-path='url(#b)'/>\
        <rect width='2' height='2' clip-path='url(#b)'/></svg>";

    let tree = assert_resource_count(svg, 3);
    assert_eq!(tree.root().children().len(), 2);
}

#[test]
fn max_resource_instances_zero_allows_unused_definitions() {
    // The path has no middle vertex at which to place a marker.
    let svg = "<svg><defs><marker id='m'><circle r='1'/></marker>\
        <clipPath id='c'><circle r='1'/></clipPath></defs>\
        <path d='M1 1L2 2' stroke='red' marker-mid='url(#m)'/>\
        <rect id='keep' width='1' height='1'/></svg>";
    let tree = parse_with_resource_limit(svg, Some(0)).unwrap();
    assert!(tree.node_by_id("keep").is_some());
}

#[test]
fn max_resource_instances_counts_an_empty_clip_path_even_when_skipped() {
    let svg = "<svg><defs><clipPath id='empty'/></defs>\
        <rect id='keep' width='2' height='2'/>\
        <rect id='clipped' width='2' height='2' clip-path='url(#empty)'/></svg>";
    let tree = assert_resource_count(svg, 1);
    assert!(tree.node_by_id("keep").is_some());
    assert!(tree.node_by_id("clipped").is_none());
}

#[test]
fn max_resource_instances_applies_separately_to_nested_svg_images() {
    let svg = |count| {
        let rect = "%3Crect width='1' height='1' clip-path='url(%23inner)'/%3E";
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg'>\
                <defs><clipPath id='outer'><circle r='2'/></clipPath></defs>\
                <rect id='keep' width='1' height='1' clip-path='url(#outer)'/>\
                <image id='nested' width='1' height='1' href=\"data:image/svg+xml,\
                    %3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'%3E\
                    %3Cdefs%3E%3CclipPath id='inner'%3E%3Ccircle r='1'/%3E%3C/clipPath%3E%3C/defs%3E\
                    {}%3C/svg%3E\"/>\
            </svg>",
            rect.repeat(count)
        )
    };

    let tree = parse_with_resource_limit(&svg(1), Some(1)).unwrap();
    assert!(tree.node_by_id("keep").is_some());
    assert!(tree.node_by_id("nested").is_some());

    let tree = parse_with_resource_limit(&svg(2), Some(1)).unwrap();
    assert!(tree.node_by_id("keep").is_some());
    assert!(tree.node_by_id("nested").is_none());
}

fn parse_with_max_depth(svg: &str, max_depth: u32) -> Result<usvg::Tree, usvg::Error> {
    let opt = usvg::Options {
        max_depth,
        ..usvg::Options::default()
    };
    usvg::Tree::from_str(svg, &opt, &usvg::Resolvers::default())
}

#[test]
fn max_depth_limits_nesting() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <g><g><rect width='1' height='1'/></g></g>\
    </svg>";

    assert!(parse_with_max_depth(svg, 3).is_ok());
    assert!(matches!(
        parse_with_max_depth(svg, 2),
        Err(usvg::Error::ParsingFailed(
            roxmltree::Error::NodesLimitReached
        ))
    ));
}

#[test]
fn max_depth_counts_use_instances() {
    let without_use = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <defs><rect id='r' width='1' height='1'/></defs>\
    </svg>";
    let with_use = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>\
        <defs><rect id='r' width='1' height='1'/></defs>\
        <use xlink:href='#r'/>\
    </svg>";

    assert!(parse_with_max_depth(without_use, 2).is_ok());
    assert!(matches!(
        parse_with_max_depth(with_use, 2),
        Err(usvg::Error::ParsingFailed(
            roxmltree::Error::NodesLimitReached
        ))
    ));
}

#[test]
fn max_depth_applies_to_nested_svg_images() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>\
        <image width='1' height='1' href=\"data:image/svg+xml,\
            %3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'%3E\
            %3Cg%3E%3Crect width='1' height='1'/%3E%3C/g%3E%3C/svg%3E\"/>\
    </svg>";

    assert!(parse_with_max_depth(svg, 2).unwrap().root().has_children());
    assert!(!parse_with_max_depth(svg, 1).unwrap().root().has_children());
}

#[test]
fn long_clip_path_chain() {
    let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg'><defs>");
    for i in 0..100_000 {
        svg.push_str(&format!(
            "<clipPath id='c{i}' clip-path='url(#c{})'><rect/></clipPath>",
            i + 1
        ));
    }
    svg.push_str("<clipPath id='c100000' clip-path='url(#c0)'><rect/></clipPath></defs></svg>");

    assert!(
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).is_ok()
    );
}

#[test]
fn image_too_thin_to_fit_is_skipped() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>\
        <image x='1000' y='1000' width='1' height='1' xlink:href='data:image/png;base64,\
        iVBORw0KGgoAAAANSUhEUgABhqAAAAABAQAAAAB1BSt4AAAAI0lEQVR42u3BMQEAAADCoPVPbQwfoAAAAAAAAAAAAAAAAA4GMNUAAcmPjhAAAAAASUVORK5CYII='/>\
    </svg>";

    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    assert!(!tree.root().has_children());
}

#[test]
fn hidden_shapes_do_not_extend_clip_path_bounds() {
    let svg = "
        <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 20'>
            <defs>
                <clipPath id='clip'>
                    <rect width='40' height='20' visibility='hidden'/>
                    <rect x='10' width='12' height='10'/>
                </clipPath>
            </defs>
            <rect width='40' height='20' clip-path='url(#clip)'/>
        </svg>";
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    let bounds = tree.clip_paths()[0].root().bounding_box().unwrap();
    assert_eq!(bounds, Rect::from_xywh(10.0, 0.0, 12.0, 10.0).unwrap());
}

fn relative_root_rect_size(svg: &str) -> (f32, f32) {
    let opt = usvg::Options {
        default_size: usvg::Size::from_wh(200.0, 80.0).unwrap(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &opt, &usvg::Resolvers::default()).unwrap();
    let usvg::Node::Path(path) = &tree.root().children()[0] else {
        unreachable!()
    };
    (path.data().bounds().width(), path.data().bounds().height())
}

#[test]
fn default_size_for_root_without_size() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'>
        <rect width='100%' height='50%'/>
    </svg>";
    assert_eq!(relative_root_rect_size(svg), (200.0, 40.0));
}

#[test]
fn default_size_for_root_with_relative_width() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='50%'>
        <rect width='100%' height='100%'/>
    </svg>";
    assert_eq!(relative_root_rect_size(svg), (100.0, 80.0));
}

#[test]
fn markers_do_not_extend_bounding_boxes() {
    let svg = "
        <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>
            <marker id='marker1' markerUnits='userSpaceOnUse' markerWidth='40' markerHeight='10'>
                <rect width='40' height='10'/>
            </marker>
            <g id='g1' transform='translate(3 5)'>
                <path id='path1' d='M 10 10 L 20 20 L 30 10' stroke='black' marker-end='url(#marker1)'/>
            </g>
        </svg>";
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    let usvg::Node::Group(group) = tree.node_by_id("g1").unwrap() else {
        unreachable!()
    };
    let path = tree.node_by_id("path1").unwrap();
    assert_eq!(group.abs_bounding_box(), path.abs_bounding_box());
    assert_eq!(group.stroke_bounding_box(), path.stroke_bounding_box());
    assert_eq!(
        group.abs_stroke_bounding_box(),
        path.abs_stroke_bounding_box()
    );
}
