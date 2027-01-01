// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Creating the textures that cross a process as opaque handles, and exporting them.

use std::sync::{Arc, OnceLock};

use streamlib_consumer_rhi::opaque_handle::{
    OPAQUE_MEMORY_HANDLE_TYPE, OwnedOpaqueHandle, export_an_opaque_handle_to_memory,
};
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::rhi::{TextureDescriptor, TextureFormat, TextureUsages};
use crate::core::{Error, Result};

use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::device::vulkan_device::VmaFrameAllocationSource;
use crate::vulkan::rhi::memory_and_buffers::vulkan_frame_allocation_device_memory_budget::DeviceMemoryBudgetAdmission;

use super::{HostVkImageMeta, HostVulkanTexture, texture_format_to_vk, texture_usages_to_vk};

/// The usage an opaque-handle export image of `format` is created with: the
/// request's plus the transfer bits, and for a CUDA-mappable format every
/// usage a CUDA-mapped image carries.
fn vk_usage_of_an_opaque_handle_export_image(
    format: TextureFormat,
    usage: TextureUsages,
) -> vk::ImageUsageFlags {
    let mut usage = usage | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
    if format.is_cuda_mappable() {
        usage |= TextureUsages::EVERY_USAGE_A_CUDA_MAPPED_IMAGE_CARRIES;
    }
    texture_usages_to_vk(usage)
}

/// What `vulkan_device` does with memory of `handle_type` behind a 2D OPTIMAL
/// image of `format` and `usage`; nothing where it has no such image.
pub(super) fn external_memory_features_of_an_optimal_image(
    vulkan_device: &HostVulkanDevice,
    format: TextureFormat,
    usage: vk::ImageUsageFlags,
    handle_type: vk::ExternalMemoryHandleTypeFlags,
) -> vk::ExternalMemoryFeatureFlags {
    let mut external_image_format_info = vk::PhysicalDeviceExternalImageFormatInfo::builder()
        .handle_type(handle_type)
        .build();
    let image_format_info = vk::PhysicalDeviceImageFormatInfo2::builder()
        .format(texture_format_to_vk(format))
        .type_(vk::ImageType::_2D)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage)
        .push_next(&mut external_image_format_info)
        .build();
    let mut external_image_format_properties = vk::ExternalImageFormatProperties::default();
    let mut image_format_properties = vk::ImageFormatProperties2::builder()
        .push_next(&mut external_image_format_properties)
        .build();
    // SAFETY: every chained struct outlives the call.
    let queried = unsafe {
        vulkan_device
            .instance()
            .get_physical_device_image_format_properties2(
                vulkan_device.physical_device(),
                &image_format_info,
                &mut image_format_properties,
            )
    };
    // VK_ERROR_FORMAT_NOT_SUPPORTED is the device's "no" for the combination
    // as a whole.
    match queried {
        Ok(()) => {
            external_image_format_properties
                .external_memory_properties
                .external_memory_features
        }
        Err(_) => vk::ExternalMemoryFeatureFlags::empty(),
    }
}

impl HostVulkanTexture {
    /// Whether `vulkan_device` reports it can export the image
    /// [`Self::new_exported_as_an_opaque_handle`] creates for `format` and `usage` as an
    /// opaque-handle — asked of the device, never assumed from its driver.
    pub fn device_exports_an_opaque_handle_image_of_format_and_usage(
        vulkan_device: &HostVulkanDevice,
        format: TextureFormat,
        usage: TextureUsages,
    ) -> bool {
        if format.plane_count() != 1 {
            return false;
        }
        external_memory_features_of_an_optimal_image(
            vulkan_device,
            format,
            vk_usage_of_an_opaque_handle_export_image(format, usage),
            OPAQUE_MEMORY_HANDLE_TYPE,
        )
        .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
    }

    /// Allocate an opaque-handle-exportable DEVICE_LOCAL OPTIMAL `VkImage` from
    /// [`HostVulkanDevice::opaque_handle_image_pool`] — the cross-process image
    /// flavor of a device without DMA-BUF, and the Vulkan → CUDA
    /// `cudaExternalMemoryGetMappedMipmappedArray` interop flavor of one with.
    ///
    /// Pairs with [`Self::export_opaque_handle_to_memory`] and
    /// [`streamlib_consumer_rhi::ConsumerVulkanTexture::from_opaque_handle`].
    ///
    /// - **Format** is any single-plane format; keeping to the ones CUDA
    ///   maps ([`TextureFormat::is_cuda_mappable`]) is the caller's.
    /// - **Tiling** is OPTIMAL with no DRM modifier chain: LINEAR returns
    ///   `CUDA_ERROR_INVALID_VALUE` from the mipmapped-array import, and
    ///   opaque-handle + `DRM_FORMAT_MODIFIER_EXT` is not valid on NVIDIA.
    /// - **Usage** is the descriptor's plus `TRANSFER_SRC | TRANSFER_DST`;
    ///   a CUDA-mappable format also always carries `SAMPLED | STORAGE`, the
    ///   texture- and surface-object backings CUDA binds.
    /// - **Memory** is `DEDICATED_MEMORY`: the import takes the whole
    ///   `VkDeviceMemory` block.
    ///
    /// Returns `Err` when the pool is unavailable, the format is
    /// multi-plane, or the device does not report the format and usage as
    /// opaque-handle-exportable. Callers must not fall back to a non-exportable
    /// allocation — the failure would surface only at export.
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(width = desc.width, height = desc.height, format = ?desc.format))]
    pub fn new_exported_as_an_opaque_handle(
        vulkan_device: &Arc<HostVulkanDevice>,
        desc: &TextureDescriptor,
    ) -> Result<Self> {
        desc.refuse_a_mip_level_count_or_shape_the_texture_cannot_have()?;
        desc.refuse_a_mip_chain_or_cube_on_a_shared_texture("an opaque-handle export")?;
        if desc.format.plane_count() != 1 {
            return Err(Error::Configuration(format!(
                "HostVulkanTexture::new_exported_as_an_opaque_handle: format {:?} is multi-plane; an \
                 opaque-handle image crosses as one memory block no import can split into planes",
                desc.format
            )));
        }
        if desc.width == 0 || desc.height == 0 {
            return Err(Error::Configuration(
                "HostVulkanTexture::new_exported_as_an_opaque_handle: width and height must be > 0"
                    .into(),
            ));
        }

        if !Self::device_exports_an_opaque_handle_image_of_format_and_usage(
            vulkan_device,
            desc.format,
            desc.usage,
        ) {
            return Err(Error::NotSupported(format!(
                "HostVulkanTexture::new_exported_as_an_opaque_handle: {} cannot export an optimal {} \
                 image with usage {} as an opaque handle",
                vulkan_device.name(),
                desc.format.wire_name(),
                crate::core::rhi::texture_usages_to_wire(desc.usage).join(" | "),
            )));
        }

        let vk_format = texture_format_to_vk(desc.format);
        let usage_flags = vk_usage_of_an_opaque_handle_export_image(desc.format, desc.usage);

        // The matching ExportMemoryAllocateInfo is on the pool's pNext chain.
        let mut external_image_info = vk::ExternalMemoryImageCreateInfo::builder()
            .handle_types(OPAQUE_MEMORY_HANDLE_TYPE)
            .build();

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
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage_flags)
            // The importer states every parameter this image was made with, and
            // chooses the same families.
            .sharing_mode(vulkan_device.sharing_mode_of_a_resource_both_queues_use())
            .queue_family_indices(vulkan_device.queue_families_sharing_a_resource())
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_image_info);

        let alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };

        let opaque_handle_image_pool = vulkan_device
            .opaque_handle_image_pool_pinned_to_one_memory_type()
            .ok_or_else(|| {
                Error::GpuError(
                    "opaque-handle image pool unavailable — external memory unsupported \
                     or pool construction failed; CUDA `VkImage` interop requires this pool"
                        .into(),
                )
            })?;
        let (image, allocation) = vulkan_device
            .create_frame_image_within_the_device_memory_budget(
                DeviceMemoryBudgetAdmission::FrameRefusedPastTheDeviceMemoryBudget,
                VmaFrameAllocationSource::ExportPool(opaque_handle_image_pool),
                &image_info,
                &alloc_opts,
                "HostVulkanTexture::new_exported_as_an_opaque_handle",
                |e| {
                    Error::GpuError(format!(
                        "Failed to create opaque-handle exportable image ({}x{} {:?}): {e}",
                        desc.width, desc.height, desc.format,
                    ))
                },
            )?;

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
            opaque_handle_kept_between_exports: Some(Default::default()),
            #[cfg(target_os = "windows")]
            d3d11_texture_handle: None,
            #[cfg(target_os = "linux")]
            chosen_drm_format_modifier: 0,
            width: desc.width,
            height: desc.height,
            format: desc.format,
            vk_image_meta: HostVkImageMeta {
                vk_image_tiling: vk::ImageTiling::OPTIMAL,
                vk_image_usage_flags: usage_flags,
            },
            is_shared_between_queue_families: vulkan_device.note_an_image_both_queues_use(image),
            pass_lists_using_it: Default::default(),
        })
    }

    /// True iff this texture was allocated via
    /// [`Self::new_exported_as_an_opaque_handle`]. Gates the opaque-handle export
    /// accessor.
    pub fn is_exported_as_an_opaque_handle(&self) -> bool {
        self.opaque_handle_kept_between_exports.is_some()
    }

    /// Allocation size in bytes from VMA, used to thread the
    /// `allocation_size` argument across to
    /// [`streamlib_consumer_rhi::ConsumerVulkanTexture::from_opaque_handle`]
    /// on the consumer side. Returns 0 for placeholders / imported
    /// images (where the allocation lives on the foreign side).
    pub fn vma_allocation_size(&self) -> vk::DeviceSize {
        let Some(allocation) = self.allocation.as_ref() else {
            return 0;
        };
        let Some(vk_dev) = self.vulkan_device.as_ref() else {
            return 0;
        };
        vk_dev.allocator().get_allocation_info(*allocation).size as vk::DeviceSize
    }

    /// Memory type index (`vmaGetAllocationInfo().memoryType`) of this
    /// texture's allocation — what a conforming consumer-side
    /// `vkAllocateMemory(VkImportMemoryFdInfoKHR)` must state. `None` for
    /// placeholders / imported images (where the allocation lives on the
    /// foreign side); never defaulted, because every index including `0`
    /// is a real value.
    pub fn vma_allocation_memory_type_index(&self) -> Option<u32> {
        let allocation = self.allocation.as_ref()?;
        let vk_dev = self.vulkan_device.as_ref()?;
        Some(
            vk_dev
                .allocator()
                .get_allocation_info(*allocation)
                .memoryType,
        )
    }

    /// The owning device's `VkPhysicalDeviceIDProperties::deviceUUID` —
    /// the device-binding contract for an opaque-handle export (importing on
    /// the wrong GPU of a multi-GPU rig corrupts silently). Sourced from
    /// this texture's own `HostVulkanDevice`, never the current
    /// `GpuContext`'s. `None` for
    /// placeholders / imported images with no stored device.
    pub fn exporting_physical_device_uuid(&self) -> Option<[u8; 16]> {
        Some(self.vulkan_device.as_ref()?.physical_device_uuid())
    }

    /// Export the texture's memory as a new opaque handle.
    ///
    /// Only a texture made by [`Self::new_exported_as_an_opaque_handle`] has
    /// one; any other is refused.
    pub fn export_opaque_handle_to_memory(&self) -> Result<OwnedOpaqueHandle> {
        let kept_between_exports = self
            .opaque_handle_kept_between_exports
            .as_ref()
            .ok_or_else(|| {
                Error::GpuError(
                    "HostVulkanTexture::export_opaque_handle_to_memory: texture was not created \
                 with `new_exported_as_an_opaque_handle`, so its memory exports no opaque handle"
                        .into(),
                )
            })?;
        let vk_dev = self.vulkan_device.as_ref().ok_or_else(|| {
            Error::GpuError(
                "HostVulkanTexture::export_opaque_handle_to_memory: no HostVulkanDevice stored"
                    .into(),
            )
        })?;
        let allocation = self.allocation.as_ref().ok_or_else(|| {
            Error::GpuError(
                "HostVulkanTexture::export_opaque_handle_to_memory: texture has no VMA allocation"
                    .into(),
            )
        })?;
        let memory = vk_dev
            .allocator()
            .get_allocation_info(*allocation)
            .deviceMemory;
        // SAFETY: the opaque-handle export pool made `memory` on this device, exportable as one.
        unsafe { export_an_opaque_handle_to_memory(vk_dev.device(), memory, kept_between_exports) }
            .map_err(|e| {
                Error::GpuError(format!(
                    "the texture's memory did not export an opaque handle: {e}"
                ))
            })
    }
}
