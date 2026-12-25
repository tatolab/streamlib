// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_consumer_rhi::{ConsumerVulkanDevice, ConsumerVulkanTimelineSemaphore};

use super::*;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn the_driver_imports_it_and_a_wait_on_it_ends_at_the_value_the_engine_signals() {
    let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        device.supports_semaphore_export(),
    ) {
        return;
    }
    let consumer_device = Arc::new(
        ConsumerVulkanDevice::new_on_the_device_the_runtime_named(device.physical_device_uuid())
            .expect("a consumer device on the host's GPU"),
    );
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(device.device(), 0)
        .expect("an exportable timeline");
    let given_to_a_reader = a_produce_done_handle_that_only_waits(
        &produce_done
            .export_opaque_handle()
            .expect("the timeline's handle"),
    )
    .expect("the reader's handle opens");
    let imported = ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle(
        &consumer_device,
        given_to_a_reader,
    )
    .expect("the timeline imports onto the consumer");

    imported
        .wait(1, 1_000_000)
        .expect_err("nothing signaled the value yet");
    produce_done
        .signal_host(1)
        .expect("the host signals the value");
    imported
        .wait(1, 1_000_000_000)
        .expect("a wait on a signaled value returns");
}
