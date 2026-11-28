// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The settings a `node` view's `tatolab_view.json` declares, read as the inputs of its node: each
//! property of `settings` is an input of the property's name, of the pin type its JSON Schema
//! states exactly, holding the `default` it gives while no value is set.

use serde_json::{Map, Value};
use streamlib_node_schema::pin_type::{
    IntegerSize, PinAnnotations, PinNumberRange, PinProjectAssetAnnotation, PinType,
};

use crate::tatolab_view_manifest::TatolabViewManifest;

/// The keyword a setting holding a project asset's UUID as a bare string carries; its value is
/// the input's [`PinProjectAssetAnnotation`].
const PROJECT_ASSET_SCHEMA_KEYWORD: &str = "x-tatolab-project-asset";

/// One setting a view declares, as an input of its node.
#[derive(Clone, Debug, PartialEq)]
pub struct TatolabViewSettingInput {
    /// The setting's name, which the input is named.
    pub name: String,
    /// What the setting's schema says of it.
    pub description: String,
    /// The value the input holds while none is set: the setting's `default`, `None` when it is
    /// `null`.
    pub default_value: Option<Value>,
    /// The type the setting's schema states exactly; `None` for one that holds free-form data,
    /// may be null, or states a type no pin type holds exactly.
    pub pin_type: Option<PinType>,
    /// What the schema states besides the type: on a String holding a project asset's UUID, the
    /// assets it is picked from; on a number, the range it holds.
    pub annotations: PinAnnotations,
}

impl TatolabViewManifest {
    /// Each setting the view declares, in the order its `settings` lists them, as an input of its
    /// node; none for a view that declares none.
    pub fn the_settings_as_inputs(&self) -> Vec<TatolabViewSettingInput> {
        let Some(properties) = self
            .settings
            .as_ref()
            .and_then(|settings| settings.get("properties"))
            .and_then(Value::as_object)
        else {
            return Vec::new();
        };
        properties
            .iter()
            .map(|(name, setting_schema)| a_setting_as_an_input(name, setting_schema))
            .collect()
    }
}

/// The setting `name`, of schema `setting_schema`, as an input.
fn a_setting_as_an_input(name: &str, setting_schema: &Value) -> TatolabViewSettingInput {
    let pin_type = the_pin_type_a_setting_schema_states_exactly(setting_schema);
    let annotations = PinAnnotations {
        project_asset: pin_type
            .as_ref()
            .filter(|pin_type| matches!(pin_type, PinType::String {}))
            .and_then(|_| {
                setting_schema
                    .get(PROJECT_ASSET_SCHEMA_KEYWORD)
                    .and_then(|keyword| {
                        serde_json::from_value::<PinProjectAssetAnnotation>(keyword.clone()).ok()
                    })
            }),
        range: pin_type
            .as_ref()
            .filter(|pin_type| matches!(pin_type, PinType::Integer { .. } | PinType::Float { .. }))
            .and_then(|_| the_number_range_of(setting_schema)),
        ..PinAnnotations::default()
    };
    TatolabViewSettingInput {
        name: name.to_owned(),
        description: setting_schema
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        default_value: setting_schema
            .get("default")
            .filter(|default| !default.is_null())
            .cloned(),
        pin_type,
        annotations,
    }
}

/// The range a number setting holds, by its `minimum` and `maximum`; `None` when it states
/// neither.
fn the_number_range_of(setting_schema: &Value) -> Option<PinNumberRange> {
    let range = PinNumberRange {
        minimum: setting_schema.get("minimum").and_then(Value::as_f64),
        maximum: setting_schema.get("maximum").and_then(Value::as_f64),
    };
    (range.minimum.is_some() || range.maximum.is_some()).then_some(range)
}

/// The pin type `setting_schema` states exactly: a Boolean, an Integer of 8, 16 or 32 bits, a
/// Float, a String, or a Menu of the strings an `enum` or a `oneOf` of single strings lists.
/// `None` for anything else: an object, a list, a setting that may be null, and an integer of no
/// stated size or of 64 bits, which holds numbers past the 2^53 a single Integer holds.
fn the_pin_type_a_setting_schema_states_exactly(setting_schema: &Value) -> Option<PinType> {
    if let Some(option_names) = the_option_names_of_a_menu(setting_schema) {
        return Some(PinType::Menu { option_names });
    }
    match setting_schema.get("type").and_then(Value::as_str)? {
        "boolean" => Some(PinType::Boolean {}),
        "number" => Some(PinType::Float { exact_size: None }),
        "string" => Some(PinType::String {}),
        "integer" => setting_schema
            .get("format")
            .and_then(Value::as_str)
            .and_then(the_integer_size_of_a_format)
            .map(|exact_size| PinType::Integer {
                exact_size: Some(exact_size),
            }),
        _ => None,
    }
}

/// The size a single Integer holds a schema's integer `format` in; `None` for a 64-bit or
/// pointer-sized format, which holds numbers past 2^53.
fn the_integer_size_of_a_format(format: &str) -> Option<IntegerSize> {
    match format {
        "int8" => Some(IntegerSize::Int8),
        "int16" => Some(IntegerSize::Int16),
        "int32" => Some(IntegerSize::Int32),
        "uint8" => Some(IntegerSize::UInt8),
        "uint16" => Some(IntegerSize::UInt16),
        "uint32" => Some(IntegerSize::UInt32),
        _ => None,
    }
}

/// The options of a setting whose schema takes one of a list of strings and nothing else: an
/// `enum` of strings, or a `oneOf` each of whose members takes one string, by `const` or by an
/// `enum` of one.
fn the_option_names_of_a_menu(setting_schema: &Value) -> Option<Vec<String>> {
    if setting_schema
        .get("type")
        .is_some_and(|stated| stated != "string")
    {
        return None;
    }
    let option_names: Vec<String> = if let Some(Value::Array(options)) = setting_schema.get("enum")
    {
        options
            .iter()
            .map(|option| option.as_str().map(str::to_owned))
            .collect::<Option<_>>()?
    } else if let Some(Value::Array(members)) = setting_schema.get("oneOf") {
        members
            .iter()
            .map(the_one_option_a_member_takes)
            .collect::<Option<_>>()?
    } else {
        return None;
    };
    (!option_names.is_empty()).then_some(option_names)
}

/// The one string a `oneOf` member takes, by `const` or by an `enum` of one; `None` otherwise.
fn the_one_option_a_member_takes(member: &Value) -> Option<String> {
    let member: &Map<String, Value> = member.as_object()?;
    match (member.get("const"), member.get("enum")) {
        (Some(Value::String(option)), None) => Some(option.clone()),
        (None, Some(Value::Array(options))) => match options.as_slice() {
            [Value::String(option)] => Some(option.clone()),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
#[path = "tatolab_view_settings_as_inputs_tests.rs"]
mod tatolab_view_settings_as_inputs_tests;
