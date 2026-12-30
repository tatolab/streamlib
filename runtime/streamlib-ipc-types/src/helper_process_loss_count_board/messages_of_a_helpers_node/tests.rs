// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::mem::{align_of, offset_of, size_of};

use super::*;

#[test]
fn a_helpers_messages_sit_at_their_documented_offsets_under_their_pinned_names() {
    assert_eq!(size_of::<HelperProcessMessageOfItsNode>(), 168);
    assert_eq!(align_of::<HelperProcessMessageOfItsNode>(), 8);
    assert_eq!(
        [
            offset_of!(HelperProcessMessageOfItsNode, at_monotonic_ns),
            offset_of!(HelperProcessMessageOfItsNode, its_run_began_at_monotonic_ns),
            offset_of!(HelperProcessMessageOfItsNode, on_its_link),
            offset_of!(HelperProcessMessageOfItsNode, messages),
            offset_of!(HelperProcessMessageOfItsNode, what_became_of_it),
            offset_of!(HelperProcessMessageOfItsNode, reserved),
            offset_of!(HelperProcessMessageOfItsNode, channel),
            offset_of!(HelperProcessMessageOfItsNode, input),
        ],
        [0, 8, 16, 24, 32, 36, 40, 104]
    );
    assert_eq!(
        size_of::<HelperProcessMessagesPageBoardEntry>(),
        16 + 16 * 168
    );
    assert_eq!(
        offset_of!(HelperProcessMessagesPageBoardEntry, messages),
        16
    );
    // SAFETY: neither type name reads anything but the type.
    let names = unsafe {
        [
            <HelperProcessMessageOfItsNode as ZeroCopySend>::type_name(),
            <HelperProcessMessagesPageBoardEntry as ZeroCopySend>::type_name(),
        ]
    };
    assert_eq!(
        names,
        [
            "HelperProcessMessageOfItsNode",
            "HelperProcessMessagesPageBoardEntry"
        ]
    );
}

#[test]
fn a_name_past_what_an_entry_holds_is_cut_between_characters() {
    let entry = HelperProcessMessageOfItsNode {
        channel: HelperProcessMessageOfItsNode::name_that_fits(&format!("{}é", "x".repeat(63))),
        input: HelperProcessMessageOfItsNode::name_that_fits("picture"),
        ..HelperProcessMessageOfItsNode::default()
    };
    assert_eq!(entry.channel_written(), "x".repeat(63));
    assert_eq!(entry.input_written(), "picture");
}
