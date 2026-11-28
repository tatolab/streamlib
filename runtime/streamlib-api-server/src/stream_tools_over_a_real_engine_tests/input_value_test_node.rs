// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The node type the tests of `set_node_input_value` set values on: typed inputs, each set as a
//! value or wired.

use super::*;

/// A native node taking a `frame_width` Integer, a typed `gain` input, an Image `video` input
/// that takes only a link, a typed `level` output a `gain` can be linked from, and an Integer
/// `count` output a `gain` reads for free.
#[streamlib::sdk::node(
    execution = manual,
    input("frame_width", pin_type = Integer, takes_a_value = true),
    input("gain", delivery_profile = "newest", pin_type = Float),
    input("video", delivery_profile = "newest", pin_type = Texture),
    output("level", pin_type = Float),
    output("count", pin_type = Integer),
)]
pub(super) fn input_value_test_node() {}

/// Register [`InputValueTestNode`] with the node registry, once per test binary.
pub(super) fn register_the_input_value_test_node_once() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<InputValueTestNode::Node>());
}
