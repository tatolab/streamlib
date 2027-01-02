// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which changes of a stage leave every mesh's points, blend shapes and skin as they are, so a
//! drawing after one reads and lays out no mesh again.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use openusd::{sdf, vt};

use crate::gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE;
use crate::scene_drawing::lights_and_camera::says_how_a_light_shines;
use crate::scene_drawing::{
    HEAD_TRANSFORM, JOINT_POSE_NAMESPACE, TRANSFORM_OPERATION_NAMESPACE, VISIBILITY,
    XFORM_OP_ORDER, places_a_prim,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::layer_path;

/// The fields of a spec that list the specs under it, each compared as a spec itself.
const CHILDREN_FIELDS: [&str; 2] = [PRIM_CHILDREN_FIELD, "propertyChildren"];

const PRIM_CHILDREN_FIELD: &str = "primChildren";

const SPECIFIER_FIELD: &str = "specifier";

const CONNECTIONS_FIELD: &str = "connectionPaths";

const VALUE_FIELD: &str = "default";

pub(super) const VALUE_TYPE_FIELD: &str = "typeName";

/// The fields of an attribute that holds one value, whatever the time.
const FIELDS_OF_ONE_VALUE: [&str; 4] = ["custom", VALUE_FIELD, VALUE_TYPE_FIELD, "variability"];

/// The value types of an input that can name the primvar a texture is laid over a mesh by.
const NAME_VALUE_TYPES: [&str; 2] = ["string", "token"];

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

/// Every opinion a layer holds.
pub(super) struct LayerOpinions {
    /// Each spec's, by its path.
    of_each_spec: BTreeMap<String, SpecOpinions>,
    /// The names of the child prims of each spec holding any, by its path, in the order the layer
    /// lists them, which is the order a mesh's subsets claim its faces in.
    child_prims_of_each_spec: BTreeMap<String, Vec<String>>,
}

#[derive(PartialEq)]
struct SpecOpinions {
    kind: Option<sdf::SpecType>,
    fields: BTreeMap<String, vt::Value>,
}

/// Whether the names both `one` and `other` list are in one order.
fn list_what_they_share_in_one_order(one: &[String], other: &[String]) -> bool {
    let (in_one, in_other): (HashSet<_>, HashSet<_>) =
        (one.iter().collect(), other.iter().collect());
    one.iter()
        .filter(|name| in_other.contains(name))
        .eq(other.iter().filter(|name| in_one.contains(name)))
}

impl LayerOpinions {
    pub(super) fn of(layer: &sdf::Layer) -> Result<Self, SceneRefusal> {
        let data = layer.data();
        let mut of_each_spec = BTreeMap::new();
        let mut child_prims_of_each_spec = BTreeMap::new();
        for path in data.spec_paths() {
            let mut fields = BTreeMap::new();
            if let Ok(children) = data.field(&path, PRIM_CHILDREN_FIELD)
                && let vt::Value::TokenVec(names) = children.into_owned()
            {
                let names = names.into_iter().map(String::from).collect();
                child_prims_of_each_spec.insert(path.to_string(), names);
            }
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
            of_each_spec.insert(path.to_string(), SpecOpinions { kind, fields });
        }
        Ok(Self {
            of_each_spec,
            child_prims_of_each_spec,
        })
    }

    /// Those of the layer file at `path`, or `None` where it does not open.
    pub(super) fn of_the_file(path: &Path) -> Result<Option<Self>, SceneRefusal> {
        match sdf::Layer::open(layer_path(path)?) {
            Ok(layer) => Self::of(&layer).map(Some),
            Err(_) => Ok(None),
        }
    }

    /// The value `attribute` of the prim at `path` has whatever the time, where the layer says it.
    pub(super) fn value_of(&self, path: &str, attribute: &str) -> Option<&vt::Value> {
        self.field_of(path, attribute, VALUE_FIELD)
    }

    /// The type of value the layer declares `attribute` of the prim at `path` to hold.
    pub(super) fn value_type_of(&self, path: &str, attribute: &str) -> Option<&vt::Value> {
        self.field_of(path, attribute, VALUE_TYPE_FIELD)
    }

    fn field_of(&self, path: &str, attribute: &str, field: &str) -> Option<&vt::Value> {
        (self.of_each_spec.get(&format!("{path}.{attribute}"))?)
            .fields
            .get(field)
    }

    /// Whether the prims both `self` and `other` list are in one order.
    fn lists_prims_in_the_order_of(&self, other: &Self) -> bool {
        self.child_prims_of_each_spec.iter().all(|(path, names)| {
            other
                .child_prims_of_each_spec
                .get(path)
                .is_none_or(|others| list_what_they_share_in_one_order(names, others))
        })
    }

    /// Each spec that is not in both `self` and `other`, or differs between them, by its path, as
    /// each holding it has it.
    fn specs_differing_from<'a>(
        &'a self,
        other: &'a Self,
    ) -> impl Iterator<Item = (&'a str, impl Iterator<Item = &'a SpecOpinions>)> {
        let only_in_the_other = (other.of_each_spec.keys())
            .filter(|path| !self.of_each_spec.contains_key(path.as_str()));
        (self.of_each_spec.keys().chain(only_in_the_other)).filter_map(|path| {
            let sides = [self.of_each_spec.get(path), other.of_each_spec.get(path)];
            (sides[0] != sides[1]).then(|| (path.as_str(), sides.into_iter().flatten()))
        })
    }

    /// Whether every opinion that is not in both `self` and `other`, or differs between them, is
    /// of an attribute that [`leaves_the_geometry_as_it_is`], an order of transform operations,
    /// a prim's visibility, or an `over` that says nothing itself, and the prims both list are in one order.
    pub(super) fn differs_in_no_geometry_from(&self, other: &Self) -> bool {
        self.lists_prims_in_the_order_of(other)
            && (self.specs_differing_from(other))
                .all(|(path, mut specs)| specs.all(|spec| spec.holds_no_geometry(path)))
    }

    /// Each attribute that is not in both `self` and `other`, or differs between them, as
    /// `(prim, attribute)`, where each is one that [`places_a_prim`], its visibility or how a light shines and holds one
    /// value, and nothing else differs but an `over` that says nothing itself; `None` where anything else does.
    pub(super) fn places_differing_from(&self, other: &Self) -> Option<Vec<(String, String)>> {
        if !self.lists_prims_in_the_order_of(other) {
            return None;
        }
        let mut places = Vec::new();
        for (path, mut specs) in self.specs_differing_from(other) {
            match path.rsplit_once('.') {
                Some((prim, attribute))
                    if places_a_prim(attribute)
                        || attribute == VISIBILITY
                        || says_how_a_light_shines(attribute) =>
                {
                    if !specs.all(SpecOpinions::holds_one_value) {
                        return None;
                    }
                    places.push((prim.to_owned(), attribute.to_owned()));
                }
                _ if specs.all(SpecOpinions::is_an_over_saying_nothing) => {}
                _ => return None,
            }
        }
        Some(places)
    }
}

impl SpecOpinions {
    /// Whether this attribute can choose the primvar a texture is laid over a mesh by, which its
    /// corners hold: one connected to another, or whose value is a name.
    fn can_name_texture_coordinates(&self) -> bool {
        self.fields.contains_key(CONNECTIONS_FIELD)
            || matches!(
                self.fields.get(VALUE_TYPE_FIELD),
                Some(vt::Value::Token(value_type)) if NAME_VALUE_TYPES.contains(&value_type.as_str())
            )
    }

    /// Whether the spec at `path` can come, go or change without a mesh's geometry changing.
    fn holds_no_geometry(&self, path: &str) -> bool {
        match self.kind {
            Some(sdf::SpecType::Attribute) => {
                path.rsplit_once('.').is_some_and(|(_, attribute)| {
                    [XFORM_OP_ORDER, VISIBILITY].contains(&attribute)
                        || (leaves_the_geometry_as_it_is(attribute)
                            && !self.can_name_texture_coordinates())
                })
            }
            _ => self.is_an_over_saying_nothing(),
        }
    }

    /// Whether this is an attribute that says its value alone, no time sample or connection.
    fn holds_one_value(&self) -> bool {
        matches!(self.kind, Some(sdf::SpecType::Attribute))
            && (self.fields.keys()).all(|name| FIELDS_OF_ONE_VALUE.contains(&name.as_str()))
    }

    /// Whether this is an `over` of a prim, with nothing said of the prim itself.
    fn is_an_over_saying_nothing(&self) -> bool {
        matches!(self.kind, Some(sdf::SpecType::Prim))
            && self.fields.iter().all(|(name, value)| {
                name == SPECIFIER_FIELD
                    && matches!(value, vt::Value::Specifier(sdf::Specifier::Over))
            })
    }
}
