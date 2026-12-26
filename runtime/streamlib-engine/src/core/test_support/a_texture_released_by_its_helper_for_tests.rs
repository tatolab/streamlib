// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A registered texture checked out by a helper that released it, as a module
//! drawing on its own device into an output pool of this process does.

use super::LiveSurfaceShareServiceForATest;
use crate::core::context::GpuContext;
use crate::core::rhi::VulkanLayout;
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::{RhiCommandRecorder, VulkanAccess, VulkanStage};

impl LiveSurfaceShareServiceForATest {
    /// Check `gpu`'s texture registered as `surface_id` out as a helper that
    /// leaves the image in `layout`, releases it to the external queue family
    /// and records that release. The registration still names the layout from
    /// before it.
    pub(crate) fn a_helper_checks_out_and_releases_in(
        &self,
        gpu: &GpuContext,
        surface_id: &str,
        layout: VulkanLayout,
    ) {
        let registration = gpu
            .producer_registered_texture_for_surface_id(surface_id)
            .expect("the texture is registered");
        let check_out_leases = self.check_out_leases();
        let helper = check_out_leases.mint_holder_id();
        check_out_leases
            .record_check_out_lease(surface_id, helper)
            .expect("the helper checks the texture out");
        // The validation layer tracks no layout through an ownership transfer whose old
        // and new layouts are one, so the image moves in a barrier before it.
        let device = &gpu.device().inner;
        let mut recorder =
            RhiCommandRecorder::new(device, "a helper's last barrier").expect("a recorder");
        recorder.begin().expect("the recorder begins");
        recorder
            .record_image_barrier(
                registration.texture(),
                registration.current_layout(),
                layout,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_COMMANDS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
            )
            .expect("the helper's barrier");
        recorder
            .submit_and_wait()
            .expect("the helper leaves the image");
        let image = registration
            .texture()
            .vulkan_inner()
            .image()
            .expect("the texture has an image");
        device
            .release_to_foreign(image, layout.as_vk(), layout.as_vk())
            .expect("the helper releases the image");
        assert!(
            check_out_leases
                .record_image_layout_a_check_out_holder_released_in(surface_id, helper, layout.0)
                .expect("the release is recorded"),
            "the helper holding a lease released the texture"
        );
    }
}
