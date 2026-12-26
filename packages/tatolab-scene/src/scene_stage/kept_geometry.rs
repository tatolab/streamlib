// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which changes of a stage leave every mesh's points, blend shapes and skin as they are, so a
//! drawing after one reads and lays out no mesh again.

use std::collections::BTreeMap;

use openusd::{sdf, vt};

use crate::gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE;
use crate::scene_drawing::{
    HEAD_TRANSFORM, JOINT_POSE_NAMESPACE, TRANSFORM_OPERATION_NAMESPACE, XFORM_OP_ORDER,
};
use crate::scene_refusal::SceneRefusal;

/// The fields of a spec that list the specs under it, each compared as a spec itself.
const CHILDREN_FIELDS: [&str; 2] = ["primChildren", "propertyChildren"];

const SPECIFIER_FIELD: &str = "specifier";

/// Whether a change of `attribute` leaves every mesh's points, blend shapes and skin as they are:
/// a blend shape's weight, a joint's pose, a transform operation, a material's or light's input
/// or a face anchor's head transform, which a wire drives every frame. Any other may change them.
pub(super) fn leaves_the_geometry_as_it_is(attribute: &str) -> bool {
    [
        BLEND_SHAPE_WEIGHT_NAMESPACE,
        JOINT_POSE_NAMESPACE,
        TRANSFORM_OPERATION_NAMESPACE,
        "inputs",
    ]
    .iter()
    .any(|namespace| {
        attribute
            .strip_prefix(namespace)
            .is_some_and(|rest| rest.starts_with(':'))
    }) || attribute == HEAD_TRANSFORM
}

/// Every opinion a layer holds, by the path of the spec holding it.
pub(super) struct LayerOpinions(BTreeMap<String, SpecOpinions>);

#[derive(PartialEq)]
struct SpecOpinions {
    kind: Option<sdf::SpecType>,
    fields: BTreeMap<String, vt::Value>,
}

impl LayerOpinions {
    pub(super) fn of(layer: &sdf::Layer) -> Result<Self, SceneRefusal> {
        let data = layer.data();
        let mut opinions = BTreeMap::new();
        for path in data.spec_paths() {
            let mut fields = BTreeMap::new();
            for name in data.list_fields(&path).unwrap_or_default() {
                if CHILDREN_FIELDS.contains(&name.as_str()) {
                    continue;
                }
                let value = data
                    .field(&path, &name)
                    .map_err(SceneRefusal::stage)?
                    .into_owned();
                fields.insert(name, value);
            }
            let kind = data.spec_type(&path);
            opinions.insert(path.to_string(), SpecOpinions { kind, fields });
        }
        Ok(Self(opinions))
    }

    /// Whether every opinion that is not in both `self` and `other`, or differs between them, is
    /// of an attribute that [`leaves_the_geometry_as_it_is`], an order of transform operations,
    /// or an `over` that says nothing itself.
    pub(super) fn differs_in_no_geometry_from(&self, other: &Self) -> bool {
        self.0.keys().chain(other.0.keys()).all(|path| {
            let sides = [self.0.get(path), other.0.get(path)];
            sides[0] == sides[1]
                || sides
                    .into_iter()
                    .flatten()
                    .all(|spec| spec.holds_no_geometry(path))
        })
    }
}

impl SpecOpinions {
    /// Whether the spec at `path` can come, go or change without a mesh's geometry changing.
    fn holds_no_geometry(&self, path: &str) -> bool {
        match self.kind {
            Some(sdf::SpecType::Attribute) => {
                path.rsplit_once('.').is_some_and(|(_, attribute)| {
                    attribute == XFORM_OP_ORDER || leaves_the_geometry_as_it_is(attribute)
                })
            }
            Some(sdf::SpecType::Prim) => self.fields.iter().all(|(name, value)| {
                name == SPECIFIER_FIELD
                    && matches!(value, vt::Value::Specifier(sdf::Specifier::Over))
            }),
            _ => false,
        }
    }
}
