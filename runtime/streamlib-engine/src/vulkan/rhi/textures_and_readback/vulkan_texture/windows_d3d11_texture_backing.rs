// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An image over a Direct3D 11 texture another program shares with the engine: one a window opens
//! to read, or one another program draws into.

use std::os::windows::io::OwnedHandle;
use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{TextureDescriptor, TextureFormat};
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
        refuse_a_d3d11_texture_the_device_does_not_import(vulkan_device, desc.format, usage_flags)?;
        let d3d11_texture_handle = vulkan_device.new_d3d11_texture_another_program_opens(
            desc.width,
            desc.height,
            desc.format,
        )?;
        let imported = an_image_bound_to_a_d3d11_texture(
            vulkan_device,
            &d3d11_texture_handle,
            (desc.width, desc.height),
            desc.format,
            usage_flags,
        )?;
        Ok(Self::over_an_imported_d3d11_texture(
            vulkan_device,
            imported,
            (desc.width, desc.height),
            desc.format,
            usage_flags,
            Some(d3d11_texture_handle),
        )
        .noted_as_the_runtimes_own())
    }

    /// An image over the Direct3D 11 texture another program made and shares by `texture_handle`,
    /// which may close once this returns. Refused unless the texture lies on this device's graphics
    /// card and is `extent` and `format`, with one mip level, one array layer and no keyed mutex.
    pub(crate) fn import_a_d3d11_texture(
        vulkan_device: &Arc<HostVulkanDevice>,
        texture_handle: &OwnedHandle,
        extent: (u32, u32),
        format: TextureFormat,
        stated_vk_image_usage: u32,
    ) -> Result<Self> {
        let usage_flags = vk::ImageUsageFlags::from_bits_truncate(stated_vk_image_usage);
        refuse_a_d3d11_texture_the_device_does_not_import(vulkan_device, format, usage_flags)?;
        vulkan_device.refuse_a_d3d11_texture_that_is_not(texture_handle, extent, format)?;
        let imported = an_image_bound_to_a_d3d11_texture(
            vulkan_device,
            texture_handle,
            extent,
            format,
            usage_flags,
        )?;
        Ok(Self::over_an_imported_d3d11_texture(
            vulkan_device,
            imported,
            extent,
            format,
            usage_flags,
            None,
        ))
    }

    fn over_an_imported_d3d11_texture(
        vulkan_device: &Arc<HostVulkanDevice>,
        (image, memory, memory_size): (vk::Image, vk::DeviceMemory, vk::DeviceSize),
        (width, height): (u32, u32),
        format: TextureFormat,
        usage_flags: vk::ImageUsageFlags,
        d3d11_texture_handle: Option<OwnedHandle>,
    ) -> Self {
        Self {
            vulkan_device: Some(Arc::clone(vulkan_device)),
            image: Some(image),
            allocation: None,
            imported_memory: Some(memory),
            imported_memory_size: memory_size,
            cached_image_view: OnceLock::new(),
            cached_level_views: Box::new([]),
            cached_shading_rate_view: OnceLock::new(),
            mip_level_count: 1,
            shape: crate::core::rhi::TextureShape::Flat,
            opaque_handle_kept_between_exports: None,
            d3d11_texture_handle,
            width,
            height,
            format,
            vk_image_meta: HostVkImageMeta {
                vk_image_tiling: vk::ImageTiling::OPTIMAL,
                vk_image_usage_flags: usage_flags,
            },
            is_shared_between_queue_families: false,
            pass_lists_using_it: Default::default(),
        }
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

fn refuse_a_d3d11_texture_the_device_does_not_import(
    vulkan_device: &HostVulkanDevice,
    format: TextureFormat,
    usage_flags: vk::ImageUsageFlags,
) -> Result<()> {
    if vulkan_device.supports_external_memory()
        && external_memory_features_of_an_optimal_image(
            vulkan_device,
            format,
            usage_flags,
            vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE,
        )
        .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
    {
        return Ok(());
    }
    Err(Error::NotSupported(format!(
        "{} imports no {} Direct3D 11 texture",
        vulkan_device.name(),
        format.wire_name()
    )))
}

/// A new image over the Direct3D 11 texture `texture_handle` names, with the memory imported for it
/// and that memory's byte size.
fn an_image_bound_to_a_d3d11_texture(
    vulkan_device: &HostVulkanDevice,
    texture_handle: &OwnedHandle,
    (width, height): (u32, u32),
    format: TextureFormat,
    usage_flags: vk::ImageUsageFlags,
) -> Result<(vk::Image, vk::DeviceMemory, vk::DeviceSize)> {
    let device = vulkan_device.device();
    let mut external_image_info = vk::ExternalMemoryImageCreateInfo::builder()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE);
    let image_info = vk::ImageCreateInfo::builder()
        .image_type(vk::ImageType::_2D)
        .format(texture_format_to_vk(format))
        .extent(vk::Extent3D {
            width,
            height,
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
            "no image was made over a {width}x{height} {} Direct3D 11 texture: {refusal}",
            format.wire_name()
        ))
    })?;
    let (memory, memory_size) = vulkan_device
        .import_the_memory_of_a_d3d11_texture(texture_handle, image)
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
    Ok((image, memory, memory_size))
}
