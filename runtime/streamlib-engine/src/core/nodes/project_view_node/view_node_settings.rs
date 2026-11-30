// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The settings a view's manifest declares, as inputs of a node of that view, declared as every
//! other node's inputs are: each holds its `default` while no value is set, and one whose JSON
//! Schema states a pin type exactly is of that type and takes a wire or a value; a free-form one,
//! of no pin type, is handed to its node and takes any value.

use streamlib_project_repository::{TatolabViewManifest, TatolabViewSettingInput};

use crate::core::descriptors::{NodeInputMode, PinDeclaration, PortDescriptor};

/// Each setting `manifest` declares, in the order its `settings` lists them, as an input of the
/// view's node.
pub(super) fn the_setting_inputs_of_a_view_node(
    manifest: &TatolabViewManifest,
) -> impl Iterator<Item = PortDescriptor> {
    manifest
        .the_settings_as_inputs()
        .into_iter()
        .map(a_setting_input_declared)
}

/// `setting` as an input with the default its schema states: of exactly the pin type its schema
/// states, with the annotations it states, taking a wire or a value; else of no pin type, handed
/// to its node, taking any value.
fn a_setting_input_declared(setting: TatolabViewSettingInput) -> PortDescriptor {
    let port = match setting.pin_type {
        Some(pin_type) => PortDescriptor::new(
            setting.name,
            setting.description,
            false,
            PinDeclaration {
                annotations: setting.annotations,
                ..PinDeclaration::exactly(pin_type)
            },
        )
        .with_input_mode(NodeInputMode::WireOrValue),
        None => {
            PortDescriptor::of_a_pin_declared_or_not(setting.name, setting.description, false, None)
                .with_input_mode(NodeInputMode::HandedToItsNode)
        }
    };
    match setting.default_value {
        Some(default) => port.with_pin_default(default),
        None => port,
    }
}
