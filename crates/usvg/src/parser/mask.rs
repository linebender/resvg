// Copyright 2018 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::sync::Arc;

use svgtypes::{Length, LengthUnit as Unit};

use super::paint_server::convert_color_interpolation;
use super::svgtree::{AId, EId, SvgNode};
use super::{OptionLog, converter, try_bbox_transform};
use crate::{
    ColorInterpolation, Group, Mask, MaskType, Node, NonEmptyString, NonZeroRect, Transform, Units,
};

pub(crate) fn convert(
    node: SvgNode,
    state: &converter::State,
    object_bbox: &dyn Fn() -> Option<NonZeroRect>,
    mode: Option<MaskType>,
    cache: &mut converter::Cache,
) -> Option<Arc<Mask>> {
    // A `mask` attribute must reference a `mask` element.
    if node.tag_name() != Some(EId::Mask) {
        return None;
    }

    let units = node
        .attribute(AId::MaskUnits)
        .unwrap_or(Units::ObjectBoundingBox);

    let content_units = node
        .attribute(AId::MaskContentUnits)
        .unwrap_or(Units::UserSpaceOnUse);

    let mask_type = if node.attribute(AId::MaskType) == Some("alpha") {
        MaskType::Alpha
    } else {
        MaskType::Luminance
    };
    let kind = mode.unwrap_or(mask_type);

    // Check if this element was already converted.
    //
    // Only `userSpaceOnUse` masks can be shared,
    // because `objectBoundingBox` one will be converted into user one
    // and will become node-specific.
    let cacheable = kind == mask_type
        && units == Units::UserSpaceOnUse
        && content_units == Units::UserSpaceOnUse;
    if cacheable {
        if let Some(mask) = cache.masks.get(node.element_id()) {
            return Some(mask.clone());
        }
    }

    let rect = NonZeroRect::from_xywh(
        node.convert_length(AId::X, units, state, Length::new(-10.0, Unit::Percent)),
        node.convert_length(AId::Y, units, state, Length::new(-10.0, Unit::Percent)),
        node.convert_length(AId::Width, units, state, Length::new(120.0, Unit::Percent)),
        node.convert_length(AId::Height, units, state, Length::new(120.0, Unit::Percent)),
    );
    let mut rect =
        rect.log_none(|| log::warn!("Mask '{}' has an invalid size. Skipped.", node.element_id()))?;

    let mut mask_all = false;
    if units == Units::ObjectBoundingBox {
        if let Some(bbox) = object_bbox() {
            rect = try_bbox_transform(rect, bbox).log_none(|| {
                log::warn!("Mask '{}' has an invalid size. Skipped.", node.element_id())
            })?;
        } else {
            // When mask units are `objectBoundingBox` and bbox is zero-sized - the whole
            // element should be masked.
            // Technically an UB, but this is what Chrome and Firefox do.
            mask_all = true;
        }
    }

    let mut id = NonEmptyString::new(node.element_id().to_string())?;
    // Generate ID only when we're parsing `objectBoundingBox` mask for the second time,
    // or when `mask-mode` changes the type, so the variant isn't cached as the mask itself.
    if kind != mask_type || (!cacheable && cache.masks.contains_key(id.get())) {
        id = cache.gen_mask_id();
    }
    let id_copy = id.get().to_string();

    if mask_all {
        let mask = Arc::new(Mask {
            id,
            rect,
            kind: MaskType::Luminance,
            color_interpolation: ColorInterpolation::SRGB,
            mask: None,
            root: Group::empty(),
        });
        cache.masks.insert(id_copy, mask.clone());
        return Some(mask);
    }

    // Resolve linked mask.
    let mut mask = None;
    if let Some(link) = node.attribute::<SvgNode>(AId::Mask) {
        mask = convert(link, state, object_bbox, mask_mode(node), cache);

        // Linked `mask` must be valid.
        if mask.is_none() {
            return None;
        }
    }

    let mut mask = Mask {
        id,
        rect,
        kind,
        color_interpolation: convert_color_interpolation(node),
        mask,
        root: Group::empty(),
    };

    // To emulate content `objectBoundingBox` units we have to put
    // mask children into a group with a transform.
    let mut subroot = None;
    if content_units == Units::ObjectBoundingBox {
        let object_bbox = match object_bbox() {
            Some(v) => v,
            None => {
                log::warn!("Masking of zero-sized shapes is not allowed.");
                return None;
            }
        };

        let mut g = Group::empty();
        g.transform = Transform::from_bbox(object_bbox);
        // Make sure to set `abs_transform`, because it must propagate to all children.
        g.abs_transform = g.transform;

        subroot = Some(g);
    }

    {
        // Prefer `subroot` to `mask.root`.
        let real_root = subroot.as_mut().unwrap_or(&mut mask.root);
        converter::convert_children(node, state, cache, real_root);

        // A mask without children at this point is invalid.
        // Only masks with zero bbox and `objectBoundingBox` can be empty.
        if !real_root.has_children() {
            return None;
        }
    }

    if let Some(subroot) = subroot {
        mask.root.children.push(Node::Group(Box::new(subroot)));
    }

    super::paint_server::update_paint_servers(
        &mut mask.root,
        Transform::default(),
        None,
        None,
        cache,
    );

    let mask = Arc::new(mask);
    cache.masks.insert(id_copy, mask.clone());
    Some(mask)
}

pub(crate) fn mask_mode(node: SvgNode) -> Option<MaskType> {
    let modes: Option<Vec<_>> = node
        .attribute::<&str>(AId::MaskMode)?
        .split(',')
        .map(|mode| match mode.trim() {
            "alpha" => Some(Some(MaskType::Alpha)),
            "luminance" => Some(Some(MaskType::Luminance)),
            "match-source" => Some(None),
            _ => None,
        })
        .collect();
    *modes?.first()?
}
