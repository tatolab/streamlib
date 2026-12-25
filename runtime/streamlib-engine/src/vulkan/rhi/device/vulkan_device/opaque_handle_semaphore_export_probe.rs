// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_consumer_rhi::opaque_handle::OPAQUE_SEMAPHORE_HANDLE_TYPE;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

/// Whether `physical_device` can export a timeline semaphore as an opaque handle.
pub(super) fn physical_device_exports_an_opaque_handle_timeline_semaphore(
    instance: &vulkanalia::Instance,
    physical_device: vk::PhysicalDevice,
) -> bool {
    let mut timeline_semaphore_type = vk::SemaphoreTypeCreateInfo::builder()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(0)
        .build();
    let external_semaphore_info = vk::PhysicalDeviceExternalSemaphoreInfo::builder()
        .handle_type(OPAQUE_SEMAPHORE_HANDLE_TYPE)
        .push_next(&mut timeline_semaphore_type)
        .build();
    let mut external_semaphore_properties = vk::ExternalSemaphoreProperties::default();
    unsafe {
        instance.get_physical_device_external_semaphore_properties(
            physical_device,
            &external_semaphore_info,
            &mut external_semaphore_properties,
        )
    };
    external_semaphore_properties
        .external_semaphore_features
        .contains(vk::ExternalSemaphoreFeatureFlags::EXPORTABLE)
}
