// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An image over a Direct3D 11 texture that a window in another program opens.

use std::os::windows::io::OwnedHandle;
use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::TextureDescriptor;
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanDevice;

use super::opaque_handle_texture_creation_and_export::external_memory_features_of_an_optimal_image;
use super::{HostVkImageMeta, HostVulkanTexture, texture_format_to_vk, texture_usages_to_vk};

impl HostVulkanTexture {
    /// An image over a new Direct3D 11 texture on the same graphics card, which another program
    /// opens by [`Self::d3d11_texture_handle`]. The texture has no keyed mutex, so whoever opens
    /// it is told only once the engine's writes to it have completed.
    ///
    /// Refused for a format no window opens as a shared texture: only RGBA8, BGRA8 and RGBA16
    /// float, none of them sRGB-encoded, are.
    pub(crate) fn new_over_a_d3d11_texture(
        vulkan_device: &Arc<HostVulkanDevice>,
        desc: &TextureDescriptor,
    ) -> Result<Self> {
        desc.refuse_a_mip_level_count_or_shape_the_texture_cannot_have()?;
        desc.refuse_a_mip_chain_or_cube_on_a_shared_texture("a Direct3D 11 texture")?;
        let usage_flags = texture_usages_to_vk(desc.usage);
        if !vulkan_device.supports_external_memory()
            || !external_memory_features_of_an_optimal_image(
                vulkan_device,
                desc.format,
                usage_flags,
                vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE,
            )
            .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
        {
            return Err(Error::NotSupported(format!(
                "{} imports no {} Direct3D 11 texture",
                vulkan_device.name(),
                desc.format.wire_name()
            )));
        }
        let d3d11_texture_handle = vulkan_device.new_d3d11_texture_another_program_opens(
            desc.width,
            desc.height,
            desc.format,
        )?;

        let device = vulkan_device.device();
        let mut external_image_info = vk::ExternalMemoryImageCreateInfo::builder()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE);
        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(texture_format_to_vk(desc.format))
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
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_image_info);
        // SAFETY: the chained struct outlives the call.
        let image = unsafe { device.create_image(&image_info, None) }.map_err(|refusal| {
            Error::GpuError(format!(
                "no image was made over a {}x{} {} Direct3D 11 texture: {refusal}",
                desc.width,
                desc.height,
                desc.format.wire_name()
            ))
        })?;
        let (memory, memory_size) = vulkan_device
            .import_the_memory_of_a_d3d11_texture(&d3d11_texture_handle, image)
            .inspect_err(|_| {
                // SAFETY: nothing uses the image, which no memory was bound to.
                unsafe { device.destroy_image(image, None) };
            })?;
        // SAFETY: the memory was imported for this image alone.
        unsafe { device.bind_image_memory(image, memory, 0) }.map_err(|refusal| {
            // SAFETY: nothing uses the image, whose binding failed.
            unsafe { device.destroy_image(image, None) };
            vulkan_device.free_imported_memory(memory);
            Error::GpuError(format!(
                "a Direct3D 11 texture's memory did not bind to its image: {refusal}"
            ))
        })?;

        Ok(Self {
            vulkan_device: Some(Arc::clone(vulkan_device)),
            image: Some(image),
            allocation: None,
            imported_memory: Some(memory),
            imported_memory_size: memory_size,
            cached_image_view: OnceLock::new(),
            cached_level_views: Box::new([]),
            mip_level_count: 1,
            shape: crate::core::rhi::TextureShape::Flat,
            opaque_handle_kept_between_exports: None,
            d3d11_texture_handle: Some(d3d11_texture_handle),
            width: desc.width,
            height: desc.height,
            format: desc.format,
            vk_image_meta: HostVkImageMeta {
                vk_image_tiling: vk::ImageTiling::OPTIMAL,
                vk_image_usage_flags: usage_flags,
            },
            is_shared_between_queue_families: false,
            pass_lists_using_it: Default::default(),
        })
    }

    /// The NT handle another program opens this image's Direct3D 11 texture by, for a texture
    /// made by [`Self::new_over_a_d3d11_texture`]; `None` for any other.
    pub(crate) fn d3d11_texture_handle(&self) -> Option<&OwnedHandle> {
        self.d3d11_texture_handle.as_ref()
    }

    /// The byte size of the Direct3D 11 texture's memory, as the image over it needs it.
    pub(crate) fn d3d11_texture_memory_byte_size(&self) -> u64 {
        self.imported_memory_size
    }
}
