// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Value, json};
use streamlib_node_schema::pin_type::{IntegerSize, PinNumberRange, PinType};

use crate::TatolabViewManifest;

/// A `node` view whose `settings` is `settings`.
fn a_node_view_declaring(settings: Value) -> TatolabViewManifest {
    serde_json::from_value(json!({
        "contract": "1.1",
        "title": "Preview",
        "entry": "index.html",
        "placement": "node",
        "settings": settings,
    }))
    .expect("the manifest reads")
}

#[test]
fn each_setting_is_an_input_of_the_type_its_schema_states_holding_its_default() {
    let manifest = a_node_view_declaring(json!({
        "type": "object",
        "properties": {
            "fit": { "type": "string", "enum": ["fit", "actual_size"], "default": "fit", "description": "How the picture fits." },
            "safe_areas": { "type": "boolean", "default": false },
            "zoom": { "type": "number", "minimum": 1, "maximum": 4, "default": 1 },
            "lines": { "type": "integer", "format": "uint16", "default": 2 },
            "label": { "type": "string", "default": "" },
        }
    }));
    let inputs = manifest.the_settings_as_inputs();
    let names: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
    assert_eq!(names, ["fit", "safe_areas", "zoom", "lines", "label"]);
    assert_eq!(
        inputs[0].pin_type,
        Some(PinType::Menu {
            option_names: vec!["fit".into(), "actual_size".into()]
        })
    );
    assert_eq!(inputs[0].default_value, Some(json!("fit")));
    assert_eq!(inputs[0].description, "How the picture fits.");
    assert_eq!(inputs[1].pin_type, Some(PinType::Boolean {}));
    assert_eq!(inputs[1].default_value, Some(json!(false)));
    assert_eq!(
        inputs[2].pin_type,
        Some(PinType::Float { exact_size: None })
    );
    assert_eq!(
        inputs[2].annotations.range,
        Some(PinNumberRange {
            minimum: Some(1.0),
            maximum: Some(4.0)
        })
    );
    assert_eq!(
        inputs[3].pin_type,
        Some(PinType::Integer {
            exact_size: Some(IntegerSize::UInt16)
        })
    );
    assert_eq!(inputs[4].pin_type, Some(PinType::String {}));
}

#[test]
fn a_setting_whose_schema_states_no_type_exactly_is_an_input_of_no_type() {
    let manifest = a_node_view_declaring(json!({
        "type": "object",
        "properties": {
            "row_expansion": { "type": "object", "default": {} },
            "count": { "type": "integer", "default": 0 },
            "maybe": { "type": ["string", "null"], "default": null },
        }
    }));
    let inputs = manifest.the_settings_as_inputs();
    assert!(inputs.iter().all(|input| input.pin_type.is_none()));
    assert_eq!(inputs[0].default_value, Some(json!({})));
    assert_eq!(inputs[2].default_value, None);
}

#[test]
fn a_menu_reads_the_options_a_one_of_lists() {
    let manifest = a_node_view_declaring(json!({
        "type": "object",
        "properties": {
            "fit": { "oneOf": [{ "const": "fit" }, { "enum": ["fill"] }], "default": "fit" },
        }
    }));
    assert_eq!(
        manifest.the_settings_as_inputs()[0].pin_type,
        Some(PinType::Menu {
            option_names: vec!["fit".into(), "fill".into()]
        })
    );
}

#[test]
fn a_view_declaring_no_settings_has_no_setting_inputs() {
    let manifest: TatolabViewManifest = serde_json::from_value(json!({
        "contract": "1.1",
        "title": "Preview",
        "entry": "index.html",
        "placement": "node",
    }))
    .expect("the manifest reads");
    assert!(manifest.the_settings_as_inputs().is_empty());
}
