// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The input every pin group's count is held in, whatever its slot holds.

use crate::descriptors::PortDescriptor;
use crate::pin_group::{PIN_GROUP_MOST_SLOTS, PinGroupDescriptor};
use crate::pin_type::{NodeInputMode, PinDeclaration, PinType};

fn a_float_input(input_mode: Option<NodeInputMode>) -> PortDescriptor {
    let input = PortDescriptor::new(
        "opacity",
        "",
        false,
        PinDeclaration::exactly(PinType::Float { exact_size: None }),
    );
    match input_mode {
        Some(input_mode) => input.with_input_mode(input_mode),
        None => input,
    }
}

fn a_group_of(inputs: Vec<PortDescriptor>, outputs: Vec<PortDescriptor>) -> PinGroupDescriptor {
    PinGroupDescriptor::new("layers", "", inputs, outputs)
}

/// Mental-revert: with the count input held only by a group of settings or outputs, the group of
/// a wired input has none to store its count in.
#[test]
fn every_group_holds_its_count_in_an_integer_named_after_it_that_may_be_unset() {
    for group in [
        a_group_of(vec![a_float_input(None)], Vec::new()),
        a_group_of(
            vec![a_float_input(Some(NodeInputMode::WireOnly))],
            Vec::new(),
        ),
        a_group_of(
            vec![a_float_input(Some(NodeInputMode::HandedToItsNode))],
            Vec::new(),
        ),
        a_group_of(Vec::new(), vec![a_float_input(None)]),
    ] {
        let count = group.the_input_setting_its_slot_count();
        let declared = count.pin_declaration.as_ref().expect("it declares a pin");

        assert_eq!(count.name, "layers");
        assert_eq!(count.pin_default, None);
        assert!(declared.may_be_unset);
        assert_eq!(count.input_mode, Some(NodeInputMode::HandedToItsNode));
        assert_eq!(
            declared.annotations.range.and_then(|range| range.maximum),
            Some(PIN_GROUP_MOST_SLOTS as f64)
        );
    }
}
