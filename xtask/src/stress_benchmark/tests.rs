// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_selected_device_is_read_from_the_runtime_s_log() {
    let log = "04:41:29.618 [ INFO] [R/stress/rust] streamlib_engine::vulkan::rhi::device::\
               vulkan_device_selection — Selected Vulkan device: NVIDIA GeForce RTX 3090 (type: \
               Discrete GPU) passed_over_device_count=0\n";
    assert_eq!(
        selected_device_in(log).as_deref(),
        Some("NVIDIA GeForce RTX 3090")
    );
    assert_eq!(selected_device_in("nothing selected\n"), None);
}
