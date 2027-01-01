// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Creating the Linux textures that cross a process: render-target DMA-BUFs.

use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::rhi::TextureDescriptor;
use crate::core::{Error, Result};

use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::device::vulkan_device::VmaFrameAllocationSource;
use crate::vulkan::rhi::memory_and_buffers::vulkan_frame_allocation_device_memory_budget::DeviceMemoryBudgetAdmission;

use super::{HostVkImageMeta, HostVulkanTexture, texture_format_to_vk, texture_usages_to_vk};

impl HostVulkanTexture {
    /// Create a render-target-capable DMA-BUF exportable texture using
    /// `VK_EXT_image_drm_format_modifier`.
    ///
    /// `modifier_candidates` MUST come from
    /// [`crate::vulkan::rhi::device::drm_modifier_probe::DrmModifierTable::rt_modifiers`]
    /// — every entry has `external_only=FALSE` per the EGL probe, so the
    /// exported FD can be imported on the consumer side as a
    /// `GL_TEXTURE_2D` and bound as an FBO color attachment. The driver
    /// picks one modifier from the list at allocation time; the choice is
    /// available via [`Self::chosen_drm_format_modifier`] after
    /// construction.
    ///
    /// Empty `modifier_candidates` ⇒ `Err` — there is no fallback to
    /// linear at this entry point because linear DMA-BUFs are sampler-only
    /// on NVIDIA Linux (see
    /// NVIDIA EGL's sampler-only linear DMA-BUFs). Callers that
    /// want a linear allocation should use [`Self::new`].
    pub fn new_render_target_dma_buf(
        vulkan_device: &Arc<HostVulkanDevice>,
        desc: &TextureDescriptor,
        modifier_candidates: &[u64],
    ) -> Result<Self> {
        Self::new_render_target_dma_buf_with_device_memory_budget_admission(
            vulkan_device,
            desc,
            modifier_candidates,
            DeviceMemoryBudgetAdmission::FrameRefusedPastTheDeviceMemoryBudget,
        )
    }

    /// [`Self::new_render_target_dma_buf`], weighed against the device-memory
    /// budget as `admission` says.
    pub(crate) fn new_render_target_dma_buf_with_device_memory_budget_admission(
        vulkan_device: &Arc<HostVulkanDevice>,
        desc: &TextureDescriptor,
        modifier_candidates: &[u64],
        admission: DeviceMemoryBudgetAdmission,
    ) -> Result<Self> {
        desc.refuse_a_mip_level_count_or_shape_the_texture_cannot_have()?;
        desc.refuse_a_mip_chain_or_cube_on_a_shared_texture("a DMA-BUF render target")?;
        if modifier_candidates.is_empty() {
            return Err(Error::GpuError(
                "new_render_target_dma_buf: empty modifier list — EGL did not advertise an external_only=FALSE modifier for this format. Linear DMA-BUF is sampler-only on NVIDIA; refusing to allocate.".into(),
            ));
        }

        let vk_format = texture_format_to_vk(desc.format);
        let usage_flags = texture_usages_to_vk(desc.usage);

        // VK_EXT_image_drm_format_modifier requires the modifier list to
        // outlive the ImageCreateInfo. Hold the slice in a local — the
        // builder borrows from it via the pNext chain pointer, and the
        // chain is consumed by create_image before this function returns.
        let mut modifier_list_info = vk::ImageDrmFormatModifierListCreateInfoEXT::builder()
            .drm_format_modifiers(modifier_candidates);

        let mut external_image_info = vk::ExternalMemoryImageCreateInfo::builder()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);

        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk_format)
            .extent(vk::Extent3D {
                width: desc.width,
                height: desc.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(usage_flags)
            .sharing_mode(vulkan_device.sharing_mode_of_a_resource_both_queues_use())
            .queue_family_indices(vulkan_device.queue_families_sharing_a_resource())
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut modifier_list_info)
            .push_next(&mut external_image_info);

        let alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };

        let (image, allocation) = vulkan_device
            .create_frame_image_within_the_device_memory_budget(
                admission,
                VmaFrameAllocationSource::export_pool_or_the_default_allocator(
                    vulkan_device.dma_buf_image_pool_tiled_pinned_to_one_memory_type(),
                ),
                &image_info,
                &alloc_opts,
                "HostVulkanTexture::new_render_target_dma_buf",
                |e| {
                    Error::GpuError(format!(
                        "Failed to create render-target DMA-BUF image (modifiers={:?}): {e}",
                        modifier_candidates
                    ))
                },
            )?;

        // Read back which modifier the driver actually chose.
        let chosen = {
            use vulkanalia::vk::ExtImageDrmFormatModifierExtensionDeviceCommands;
            let mut props = vk::ImageDrmFormatModifierPropertiesEXT::default();
            let device = vulkan_device.device();
            unsafe { device.get_image_drm_format_modifier_properties_ext(image, &mut props) }
                .map_err(|e| {
                    // Image leaks on this branch — the allocator owns it. We
                    // destroy it explicitly so the caller doesn't need to.
                    unsafe { vulkan_device.allocator().destroy_image(image, allocation) };
                    Error::GpuError(format!(
                        "vkGetImageDrmFormatModifierPropertiesEXT failed: {e}"
                    ))
                })?;
            props.drm_format_modifier
        };

        if !modifier_candidates.contains(&chosen) {
            unsafe { vulkan_device.allocator().destroy_image(image, allocation) };
            return Err(Error::GpuError(format!(
                "Driver picked modifier 0x{:016x} that wasn't in our candidate list {:?} — VUID violation",
                chosen, modifier_candidates
            )));
        }

        tracing::info!(
            "HostVulkanTexture render-target DMA-BUF: {}x{} {:?} → modifier 0x{:016x}",
            desc.width,
            desc.height,
            desc.format,
            chosen
        );

        Ok(Self {
            vulkan_device: Some(Arc::clone(vulkan_device)),
            image: Some(image),
            allocation: Some(allocation),
            imported_memory: None,
            imported_memory_size: 0,
            cached_image_view: OnceLock::new(),
            cached_level_views: Box::new([]),
            cached_shading_rate_view: OnceLock::new(),
            mip_level_count: 1,
            shape: crate::core::rhi::TextureShape::Flat,
            opaque_handle_kept_between_exports: None,
            chosen_drm_format_modifier: chosen,
            width: desc.width,
            height: desc.height,
            format: desc.format,
            vk_image_meta: HostVkImageMeta {
                vk_image_tiling: vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT,
                vk_image_usage_flags: usage_flags,
            },
            is_shared_between_queue_families: vulkan_device.note_an_image_both_queues_use(image),
            pass_lists_using_it: Default::default(),
        })
    }
}
