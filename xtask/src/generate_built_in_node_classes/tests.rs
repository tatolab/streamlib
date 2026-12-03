// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use serde_json::json;

fn descriptor_from(descriptor: Value) -> BuiltInNodeDescriptor {
    serde_json::from_value(descriptor).unwrap()
}

fn rendered_of(descriptor: Value) -> String {
    render_built_in_node_classes_module(&[descriptor_from(descriptor)]).unwrap()
}

fn refusal_of(descriptor: Value) -> String {
    render_built_in_node_classes_module(&[descriptor_from(descriptor)])
        .unwrap_err()
        .to_string()
}

/// A built-in whose every port states one pin type, as the runtime describes
/// it: a Stream input, two inputs taking no wire, one read at setup and a Menu read each run,
/// and an output.
fn texture_tinter_descriptor_with_settings() -> Value {
    json!({
        "type": "tatolab.stream:TextureTinter",
        "description": "Tints textures",
        "inputs": [
            {
                "name": "image", "description": "The textures to tint",
                "required": true, "delivery_profile": "newest",
                "pin_type": {"kind": "is", "pin_type": {"type": "texture"}}, "flow": "stream"
            },
            {
                "name": "strength", "description": "How strongly each is tinted.",
                "required": false, "delivery_profile": null,
                "pin_type": {"kind": "is", "pin_type": {"type": "integer", "exact_size": "uint8"}},
                "flow": "value",
                "input_mode": {"mode": "handed_to_its_node"},
                "default_value": 3
            },
            {
                "name": "tint", "description": "The tint.",
                "required": false, "delivery_profile": null,
                "pin_type": {"kind": "is", "pin_type": {"type": "menu", "option_names": ["warm", "cool"]}},
                "flow": "value",
                "input_mode": {"mode": "handed_to_its_node"},
                "default_value": "warm"
            }
        ],
        "outputs": [{
            "name": "tinted", "description": "One tinted texture each",
            "required": true, "delivery_profile": null,
            "pin_type": {"kind": "is", "pin_type": {"type": "texture"}}, "flow": "stream"
        }]
    })
}

/// A built-in renders as a class node is declared: its Stream input and output pins, and its
/// settings fields with their types and defaults.
#[test]
fn a_built_in_renders_its_fields_and_pins() {
    let rendered = rendered_of(texture_tinter_descriptor_with_settings());
    let golden = format!(
        "{GENERATED_MODULE_HEADER}{}",
        r#"
from typing import Annotated, ClassVar, Literal

from ._built_in_node import BuiltInNode
from ._class_node_pins import InputPin, OutputPin
from ._description import Description
from ._input_declaration_annotations import HandedToItsNode, StreamDelivery
from ._pin_types import Texture, UInt8

__all__ = [
    "TextureTinter",
]


class TextureTinter(BuiltInNode):
    """Tints textures.

    Inputs:
        `image` (newest): The textures to tint.

    Outputs:
        `tinted`: One tinted texture each.
    """

    type: ClassVar[str] = "tatolab.stream:TextureTinter"

    image: InputPin[
        Annotated[
            Texture,
            StreamDelivery("newest"),
            Description("The textures to tint"),
        ]
    ]

    strength: Annotated[
        UInt8,
        HandedToItsNode(),
        Description("How strongly each is tinted."),
    ] = 3

    tint: Annotated[
        Literal["warm", "cool"],
        HandedToItsNode(),
        Description("The tint."),
    ] = "warm"

    tinted: OutputPin[
        Annotated[
            Texture,
            Description("One tinted texture each"),
        ]
    ]
"#
    );
    assert_eq!(rendered, golden, "rendered:\n{rendered}");
}

#[test]
fn a_typed_built_ins_setting_with_no_default_is_refused_naming_it() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["inputs"][1]
        .as_object_mut()
        .unwrap()
        .remove("default_value");
    let refusal = refusal_of(descriptor);
    assert!(
        refusal.contains("input `strength` holds no default"),
        "{refusal}"
    );
}

#[test]
fn an_image_outputs_frame_rate_renders_under_the_port() {
    let descriptor = json!({
        "type": "tatolab.stream:FrameSource",
        "description": "Frames",
        "inputs": [],
        "outputs": [{
            "name": "video",
            "description": "Frames",
            "required": true,
            "delivery_profile": null,
            "pin_type": {"kind": "is", "pin_type": {"type": "texture"}},
            "flow": "stream",
            "annotations": {
                "frame_rate": {"stated": {"numerator": 30000, "denominator": 1001}}
            }
        }, {
            "name": "preview",
            "description": "Preview",
            "required": true,
            "delivery_profile": null,
            "pin_type": {"kind": "is", "pin_type": {"type": "texture"}},
            "flow": "stream",
            "annotations": {
                "frame_rate": {"from_input": {"input": "frames_per_second"}}
            }
        }]
    });
    let rendered = rendered_of(descriptor);
    assert!(
        rendered.contains(
            "        `video`: Frames.\n            Frame rate: \
                 `rate=ImageStreamFrameRate(30000, 1001)`.\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("Frame rate: its `frames_per_second` input."),
        "{rendered}"
    );
}

#[test]
fn a_long_description_wraps_before_the_column_and_list_items_hang() {
    let docstring = render_docstring(
        &[
            "word ".repeat(40),
            format!("Values:\n    `fit`: {}", "item ".repeat(30)),
        ],
        4,
    );
    for line in docstring.lines() {
        assert!(line.chars().count() <= DOCSTRING_WRAP_COLUMN, "{line:?}");
    }
    assert!(docstring.contains("\n        `fit`: item"), "{docstring}");
    assert!(docstring.contains("\n            item"), "{docstring}");
}

/// A built-in whose ports carry the type its `bundle_type` setting chooses renders each as a pin
/// of `object` typed by that setting, and the setting as a pin type choice holding none until it
/// is set.
///
/// Mental-revert: reading only ports that state one type renders the built-in untyped, with an
/// empty config class and no pins.
#[test]
fn a_port_typed_by_a_setting_renders_as_a_pin_typed_by_that_setting() {
    let typed_by_the_setting = json!({"kind": "set_by_input", "input_name": "bundle_type"});
    let rendered = render_built_in_node_classes_module(&[descriptor_from(json!({
        "type": "tatolab.stream:Carrier",
        "description": "Carries a bundle",
        "inputs": [
            {"name": "carried", "description": "What is carried", "delivery_profile": "ordered",
             "pin_type": typed_by_the_setting, "flow": "value"},
            {"name": "bundle_type", "description": "The bundle carried",
             "pin_type": {"kind": "is", "pin_type": {"type": "pin_type_choice"}}, "flow": "value",
             "input_mode": {"mode": "handed_to_its_node"}}
        ],
        "outputs": [
            {"name": "passed", "description": "What passes on", "pin_type": typed_by_the_setting,
             "flow": "value"}
        ]
    }))])
    .unwrap();

    assert!(
        rendered.contains("class Carrier(BuiltInNode):"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "    carried: InputPin[\n        Annotated[\n            object,\n            \
             PinTypeFromInput(\"bundle_type\"),\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "    bundle_type: Annotated[\n        PinTypeChoice | None,\n        HandedToItsNode(),\n"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("    ] = None\n"), "{rendered}");
    assert!(
        rendered.contains(
            "    passed: OutputPin[\n        Annotated[\n            object,\n            \
             PinTypeFromInput(\"bundle_type\"),\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("from ._pin_type_choice import PinTypeChoice, PinTypeFromInput\n"),
        "{rendered}"
    );
}

/// A built-in with a port that states no pin type is refused by name.
#[test]
fn a_built_in_with_a_port_of_no_pin_type_is_refused_by_name() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["outputs"][0]
        .as_object_mut()
        .unwrap()
        .remove("pin_type");
    let refusal = refusal_of(descriptor);
    assert!(
        refusal.contains("built-in `TextureTinter`'s port `tinted` states no one pin type"),
        "{refusal}"
    );
}

#[test]
fn a_test_named_class_opts_out_of_pytest() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["type"] = json!("tatolab.stream:TestTinter");
    let rendered = rendered_of(descriptor);
    assert!(
        rendered.contains("class TestTinter(BuiltInNode):"),
        "{rendered}"
    );
    assert!(
        rendered.contains("    __test__: ClassVar[bool] = False\n"),
        "{rendered}"
    );
}

/// The catalog lists each setting under `inputs`; a field renders it, so the docstring's inputs
/// name only the pins.
#[test]
fn a_setting_the_catalog_lists_among_the_inputs_is_no_input_of_the_docstring() {
    let rendered = rendered_of(texture_tinter_descriptor_with_settings());
    assert!(
        rendered.contains("    Inputs:\n        `image` (newest): The textures to tint.\n\n"),
        "{rendered}"
    );
    assert!(!rendered.contains("`strength`: How strongly"), "{rendered}");
}

#[test]
fn a_description_linking_a_rust_path_is_refused_by_name() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["description"] = json!("Absent means [`TextureTint::Warm`].");
    let refusal = refusal_of(descriptor);
    assert!(refusal.contains("`TextureTint::Warm`"), "{refusal}");
    assert!(refusal.contains("built-in `TextureTinter`"), "{refusal}");
}

#[test]
fn a_type_outside_the_stream_package_is_refused() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["type"] = json!("streamlib_media_builtins::TextureTinter");
    let refusal = refusal_of(descriptor);
    assert!(refusal.contains("tatolab.stream:"), "{refusal}");
}

/// A built-in's port whose author set a label renders it beside its description, and the module
/// imports `Label` beside `Description`; a port without one renders no `Label`, and a label this
/// generator cannot quote is refused naming its port.
#[test]
fn a_labelled_built_in_port_renders_its_label_beside_its_description() {
    let mut descriptor = texture_tinter_descriptor_with_settings();
    descriptor["inputs"][0]["label"] = json!("Picture to tint");
    descriptor["outputs"][0]["label"] = json!("Tinted picture");
    let mut unquotable = descriptor.clone();
    unquotable["outputs"][0]["label"] = json!("Tinted \"picture\"");

    let rendered = rendered_of(descriptor);

    assert!(
        rendered.contains("from ._description import Description, Label\n"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "Description(\"The textures to tint\"),\n            Label(\"Picture to tint\"),"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(r#"Label("Tinted picture")"#),
        "{rendered}"
    );
    assert_eq!(rendered.matches("Label(").count(), 2, "{rendered}");
    assert!(refusal_of(unquotable).contains("output `tinted`"));
}
