// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! [`HostMarker`] — privilege flavor for host-side Vulkan resources.
//!
//! `HostMarker` lives in `streamlib` (not in `streamlib-consumer-rhi`)
//! because its [`DevicePrivilege`] impl associates the marker with
//! [`HostVulkanTexture`] and [`HostVulkanTimelineSemaphore`] —
//! streamlib-side types that the consumer crate cannot name without a
//! circular dep. Putting the marker here also keeps the orphan rule
//! satisfied: at least one of the trait or the impl-target type is
//! local.
//!
//! `streamlib_consumer_rhi::ConsumerMarker` is the consumer flavor.

use streamlib_consumer_rhi::{DevicePrivilege, private as consumer_rhi_private};

/// Privilege marker for host-side Vulkan resources — full RHI access
/// (allocation, queue submit, modifier choice, kernel construction).
pub struct HostMarker;

// Seal the [`DevicePrivilege`] hierarchy across the two crates: the
// supertrait `Sealed` lives in `streamlib-consumer-rhi::private` and
// is implemented here for the streamlib-side marker so external
// crates cannot invent their own privilege flavors.
impl consumer_rhi_private::Sealed for HostMarker {}

impl DevicePrivilege for HostMarker {
    type TimelineSemaphore = crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    type Texture = crate::vulkan::rhi::HostVulkanTexture;
    type Buffer = crate::vulkan::rhi::HostVulkanBuffer;
}
