// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use vma::Alloc as _;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::{Error, Result};
use crate::vulkan::rhi::device::drm_modifier_probe::{self, DrmModifierTable};

use super::{HostVulkanDevice, VmaExportPoolPinnedToOneMemoryType};

/// Pick a DEVICE_LOCAL memory type for a tiled DMA-BUF VkImage.
///
/// VMA's `find_memory_type_index_for_image_info` cannot probe images with
/// `VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT` (it asserts on the missing
/// plane aspect for multi-plane modifiers), so we create a real probe
/// image, query its memory requirements, and find a matching DEVICE_LOCAL
/// type ourselves. The probe image is destroyed before the function returns.
fn probe_tiled_dma_buf_memory_type(
    device: &vulkanalia::Device,
    memory_properties: &vk::PhysicalDeviceMemoryProperties,
    tiled_modifiers: &[u64],
) -> Result<u32> {
    let mut probe_modifier_info = vk::ImageDrmFormatModifierListCreateInfoEXT::builder()
        .drm_format_modifiers(tiled_modifiers);
    let mut probe_external_info = vk::ExternalMemoryImageCreateInfo::builder()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let probe_image_info = vk::ImageCreateInfo::builder()
        .image_type(vk::ImageType::_2D)
        .format(vk::Format::B8G8R8A8_UNORM)
        .extent(vk::Extent3D {
            width: 64,
            height: 64,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::_1)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut probe_modifier_info)
        .push_next(&mut probe_external_info);

    let probe_image = unsafe { device.create_image(&probe_image_info, None) }
        .map_err(|e| Error::GpuError(format!("tiled-DMA-BUF probe vkCreateImage failed: {e}")))?;

    let mem_reqs = unsafe { device.get_image_memory_requirements(probe_image) };
    unsafe { device.destroy_image(probe_image, None) };

    // First DEVICE_LOCAL type that satisfies memory_type_bits, preferring
    // one without HOST_VISIBLE (main VRAM heap) on discrete GPUs.
    for pass in 0..2 {
        for i in 0..memory_properties.memory_type_count {
            if (mem_reqs.memory_type_bits & (1 << i)) == 0 {
                continue;
            }
            let flags = memory_properties.memory_types[i as usize].property_flags;
            if !flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL) {
                continue;
            }
            if pass == 0 && flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE) {
                continue;
            }
            return Ok(i);
        }
    }
    Err(Error::GpuError(format!(
        "no DEVICE_LOCAL memory type accepts tiled DMA-BUF probe image (memory_type_bits=0x{:x})",
        mem_reqs.memory_type_bits
    )))
}

/// The pools whose allocations cross as DMA-BUF. Apart from the allocator's
/// default pool, because NVIDIA refuses export flags on an allocation made
/// after a swapchain. All absent on a device that exports no DMA-BUF.
#[derive(Default)]
pub(super) struct DmaBufExportPools {
    /// HOST_VISIBLE buffers.
    pub(super) buffer: Option<VmaExportPoolPinnedToOneMemoryType>,
    /// DEVICE_LOCAL images of OPTIMAL tiling.
    pub(super) image: Option<VmaExportPoolPinnedToOneMemoryType>,
    /// Images with a render-target-capable DRM modifier. Apart from `image`:
    /// their memory type may differ, and a caller that asked for a render
    /// target must never get a sampler-only LINEAR image.
    pub(super) tiled_image: Option<VmaExportPoolPinnedToOneMemoryType>,
}

impl HostVulkanDevice {
    /// Build VMA pools dedicated to DMA-BUF exportable allocations.
    ///
    /// Each pool is pinned to a memory type that supports the relevant property
    /// flags and carries VkExportMemoryAllocateInfo::DMA_BUF_EXT via
    /// pMemoryAllocateNext.
    ///
    /// The third pool (tiled) is conditional on `tiled_modifiers` being
    /// non-empty — we need at least one render-target-capable DRM modifier to
    /// create the probe image. When the EGL probe returned no modifiers (no
    /// libEGL, no display, extension missing) the tiled pool is `None` and
    /// callers fall back to refusing render-target allocations.
    pub(super) fn create_dma_buf_pools(
        allocator: &Arc<vma::Allocator>,
        device: &vulkanalia::Device,
        memory_properties: &vk::PhysicalDeviceMemoryProperties,
        tiled_modifiers: &[u64],
    ) -> Result<DmaBufExportPools> {
        // ── Find memory type for HOST_VISIBLE DMA-BUF exportable buffers ──
        // The probe must mirror the real buffer create info used by
        // `HostVulkanBuffer::new`, including the `ExternalMemoryBufferCreateInfo`
        // pNext chain — DMA-BUF external buffers have a narrower
        // `memoryTypeBits` than plain buffers, and omitting the chain lets VMA
        // pick a memory type the real buffer won't accept at bind time
        // (VUID-vkBindBufferMemory-memory-01035).
        let mut probe_buffer_external_info = vk::ExternalMemoryBufferCreateInfo::builder()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let probe_buffer_info = vk::BufferCreateInfo::builder()
            .size(64 * 1024)
            .usage(
                vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut probe_buffer_external_info);
        let probe_buffer_alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY
                | vma::AllocationCreateFlags::MAPPED
                | vma::AllocationCreateFlags::HOST_ACCESS_SEQUENTIAL_WRITE,
            required_flags: vk::MemoryPropertyFlags::HOST_VISIBLE
                | vk::MemoryPropertyFlags::HOST_COHERENT,
            ..Default::default()
        };
        let buffer_mem_type_idx = unsafe {
            allocator
                .find_memory_type_index_for_buffer_info(probe_buffer_info, &probe_buffer_alloc_opts)
        }
        .map_err(|e| Error::GpuError(format!("find memory type for DMA-BUF buffer pool: {e}")))?;

        // ── Find memory type for DEVICE_LOCAL DMA-BUF exportable images ──
        // Same rationale: the real image (`HostVulkanTexture::new`) carries
        // `ExternalMemoryImageCreateInfo::DMA_BUF_EXT` which can narrow
        // `memoryTypeBits`.
        let mut probe_image_external_info = vk::ExternalMemoryImageCreateInfo::builder()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let probe_image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::B8G8R8A8_UNORM)
            .extent(vk::Extent3D {
                width: 64,
                height: 64,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::SAMPLED,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut probe_image_external_info);
        let probe_image_alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let image_mem_type_idx = unsafe {
            allocator
                .find_memory_type_index_for_image_info(probe_image_info, &probe_image_alloc_opts)
        }
        .map_err(|e| Error::GpuError(format!("find memory type for DMA-BUF image pool: {e}")))?;

        let buffer_pool = VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            buffer_mem_type_idx,
            "DMA-BUF buffer pool",
        )?;
        let image_pool = VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            image_mem_type_idx,
            "DMA-BUF image pool",
        )?;

        // ── Tiled (DRM_FORMAT_MODIFIER) image pool ────────────────────────
        // Only created when the EGL probe returned at least one
        // render-target-capable modifier. VMA's
        // `find_memory_type_index_for_image_info` asserts on
        // `VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT` (it can't infer the plane
        // aspect for multi-plane modifiers), so we probe via raw
        // `vkCreateImage` + `vkGetImageMemoryRequirements` and pick a
        // DEVICE_LOCAL type ourselves. The probe image is destroyed before
        // the pool is created — VMA only needs the memory type index.
        let tiled_image_pool = if tiled_modifiers.is_empty() {
            None
        } else {
            probe_tiled_dma_buf_memory_type(device, memory_properties, tiled_modifiers)
                .and_then(|memory_type_index| {
                    VmaExportPoolPinnedToOneMemoryType::create(
                        allocator,
                        vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
                        memory_type_index,
                        "DMA-BUF tiled image pool",
                    )
                })
                .inspect_err(|e| {
                    tracing::warn!("render-target DMA-BUF allocations will be unavailable: {e}")
                })
                .ok()
        };

        Ok(DmaBufExportPools {
            buffer: Some(buffer_pool),
            image: Some(image_pool),
            tiled_image: tiled_image_pool,
        })
    }
}

impl HostVulkanDevice {
    /// Get the VMA pool for DMA-BUF exportable HOST_VISIBLE buffers.
    /// Returns None on a device that exports no DMA-BUF.
    pub fn dma_buf_buffer_pool(&self) -> Option<&vma::Pool> {
        self.dma_buf_export_pools
            .buffer
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// Get the VMA pool for DMA-BUF exportable DEVICE_LOCAL images.
    /// Returns None on a device that exports no DMA-BUF.
    pub fn dma_buf_image_pool(&self) -> Option<&vma::Pool> {
        self.dma_buf_export_pools
            .image
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// Get the VMA pool for DMA-BUF exportable images created with
    /// `VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT`.
    ///
    /// Returns `None` when the EGL probe didn't find any RT-capable modifier
    /// (no libEGL, no display, extension missing, or driver doesn't expose
    /// `external_only=FALSE` modifiers for BGRA). Callers must refuse the
    /// allocation in that case rather than fall back to LINEAR — LINEAR is
    /// sampler-only on NVIDIA.
    pub fn dma_buf_image_pool_tiled(&self) -> Option<&vma::Pool> {
        self.dma_buf_export_pools
            .tiled_image
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// [`Self::dma_buf_buffer_pool`] with the memory type it is pinned to.
    pub(crate) fn dma_buf_buffer_pool_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.dma_buf_export_pools.buffer.as_ref()
    }

    /// [`Self::dma_buf_image_pool`] with the memory type it is pinned to.
    pub(crate) fn dma_buf_image_pool_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.dma_buf_export_pools.image.as_ref()
    }

    /// [`Self::dma_buf_image_pool_tiled`] with the memory type it is pinned to.
    pub(crate) fn dma_buf_image_pool_tiled_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.dma_buf_export_pools.tiled_image.as_ref()
    }

    /// Render-target-capable DRM format modifiers, by DRM FOURCC, from the
    /// EGL probe at device init. Empty when the probe failed. Callers
    /// pass [`DrmModifierTable::rt_modifiers`] into
    /// [`HostVulkanTexture::new_render_target_dma_buf`](crate::vulkan::rhi::HostVulkanTexture::new_render_target_dma_buf).
    pub fn drm_modifier_table(&self) -> &Arc<DrmModifierTable> {
        &self.drm_modifier_table
    }

    /// Whether this device can allocate a cross-process-importable DMA-BUF
    /// image for `format`: the format has a DRM FOURCC and the EGL probe
    /// advertised at least one RT-capable modifier for it.
    pub fn has_render_target_modifier_for_texture_format(
        &self,
        format: crate::core::rhi::TextureFormat,
    ) -> bool {
        drm_modifier_probe::fourcc::drm_fourcc_for_texture_format(format)
            .is_some_and(|fourcc| self.drm_modifier_table.has_rt_modifier(fourcc))
    }
}
