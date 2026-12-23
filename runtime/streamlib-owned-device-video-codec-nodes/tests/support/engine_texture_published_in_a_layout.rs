// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An engine texture left as the engine leaves one it publishes.

use std::sync::Arc;

use streamlib::sdk::engine::host_rhi::{HostVulkanDevice, HostVulkanTexture};
use streamlib_consumer_rhi::VulkanLayout;

/// Move `exported`, just made, into `published_layout`, the layout its frames
/// say it was published in, and release it to the encode device.
pub(crate) fn leave_the_texture_in_the_layout_it_is_published_in(
    host_device: &Arc<HostVulkanDevice>,
    exported: &HostVulkanTexture,
    published_layout: VulkanLayout,
) {
    let image = exported.image().expect("the texture's image");
    HostVulkanTexture::transition_to_general(host_device, image)
        .expect("the texture leaves UNDEFINED");
    host_device
        .release_to_foreign(
            image,
            VulkanLayout::GENERAL.as_vk(),
            published_layout.as_vk(),
        )
        .expect("the texture is released in the layout it is published in");
}
