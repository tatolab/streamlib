// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The settings a view's manifest declares, as inputs of a node of that view, declared as every
//! other node's inputs are: each takes a wire or a value, read each run, of the pin type its
//! JSON Schema states exactly where it states one, holding its `default` while no value is set.

use streamlib_project_repository::{TatolabViewManifest, TatolabViewSettingInput};

use crate::core::descriptors::{NodeInputMode, PinDeclaration, PortDescriptor};

/// Each setting `manifest` declares, in the order its `settings` lists them, as an input of the
/// view's node.
pub(super) fn the_setting_inputs_of_a_view_node(
    manifest: &TatolabViewManifest,
) -> Vec<PortDescriptor> {
    manifest
        .the_settings_as_inputs()
        .into_iter()
        .map(a_setting_input_declared)
        .collect()
}

/// `setting` as an input taking a wire or a value: of exactly the pin type its schema states,
/// with the annotations it states, else of no pin type, with the default its schema states.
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
        ),
        None => {
            PortDescriptor::of_a_pin_declared_or_not(setting.name, setting.description, false, None)
        }
    }
    .with_input_mode(NodeInputMode::WireOrValue);
    match setting.default_value {
        Some(default) => port.with_pin_default(default),
        None => port,
    }
}
