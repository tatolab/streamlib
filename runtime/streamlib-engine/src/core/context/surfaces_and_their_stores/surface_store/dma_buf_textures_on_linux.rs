// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a surface store shares and looks up as a DMA-BUF.

use std::os::fd::{FromRawFd as _, OwnedFd};

use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::{
    SURFACE_RESOURCE_TYPE_PIXEL_BUFFER, SURFACE_RESOURCE_TYPE_TEXTURE,
};
#[cfg(test)]
use crate::core::rhi::PixelFormat;
use crate::core::rhi::Texture;
use crate::core::{Error, Result};
use crate::host_rhi::HostTextureExt as _;

#[cfg(test)]
use super::surface_id_of_check_in_answer;
use super::surface_share_replies::{
    TiledDmaBufTextureOfALookupReply, pixel_format_extent_and_planes_of_lookup_reply,
    plane_handles_of_reply, plane_sizes_of_reply,
};
use super::{DmaBufRegistrationWithItsPlaneLayout, SURFACE_HANDLE_TYPE_DMA_BUF, SurfaceStoreInner};

/// Export the DMA-BUF `texture`'s memory is.
pub(super) fn dma_buf_exported_from(
    texture: &crate::vulkan::rhi::HostVulkanTexture,
) -> Result<OwnedFd> {
    let dma_buf_fd = texture.export_dma_buf_fd()?;
    // SAFETY: the export minted a fresh fd and handed it to no one else.
    Ok(unsafe { OwnedFd::from_raw_fd(dma_buf_fd) })
}

/// Refuse a registration whose memory another handle type names, which a DMA-BUF import would
/// hand the driver as the wrong type.
fn refuse_a_registration_that_is_no_dma_buf(
    operation: &str,
    surface_id: &str,
    response: &serde_json::Value,
) -> Result<()> {
    let handle_type = response
        .get("handle_type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(SURFACE_HANDLE_TYPE_DMA_BUF);
    if handle_type != SURFACE_HANDLE_TYPE_DMA_BUF {
        return Err(Error::Configuration(format!(
            "{operation} of '{surface_id}': registered as {handle_type:?}, not a DMA-BUF"
        )));
    }
    Ok(())
}

impl SurfaceStoreInner {
    /// Register `foreign_dma_buf_fd` the way a helper adopts a foreign
    /// device's buffer: one DMA-BUF holding every plane, at the stated layout.
    #[cfg(test)]
    pub(crate) fn check_in_a_foreign_dma_buf_fd_with_a_pixel_plane_layout(
        &self,
        foreign_dma_buf_fd: OwnedFd,
        allocation_byte_size: u64,
        pixel_format: PixelFormat,
        width: u32,
        height: u32,
        planes: &crate::core::rhi::PixelPlanesWithinOneAllocation,
    ) -> Result<String> {
        let mut request = serde_json::json!({
            "op": "check_in",
            "runtime_id": self.runtime_id,
            "width": width,
            "height": height,
            "format": pixel_format.wire_name(),
            "resource_type": "pixel_buffer",
            "handle_type": SURFACE_HANDLE_TYPE_DMA_BUF,
            "plane_sizes": [allocation_byte_size],
            "plane_offsets": [0u64],
            "plane_strides": [planes.plane_strides_bytes()[0]],
        });
        planes.write_surface_share_fields(&mut request);
        let response = self.send_surface_share_request_owning_handles(
            "check_in",
            &request,
            vec![foreign_dma_buf_fd],
        )?;
        if let Some(refusal) = response.get("error").and_then(serde_json::Value::as_str) {
            return Err(Error::Configuration(format!("check_in: {refusal}")));
        }
        surface_id_of_check_in_answer(&response)
    }

    /// Look up a single-plane DMA-BUF registration and hand back its fd with
    /// the format, extent and plane layout it states, importing nothing — for
    /// a caller that reaches the pixels some other way than a Vulkan import.
    pub(crate) fn lookup_dma_buf_registration_without_importing_it(
        &self,
        surface_id: &str,
    ) -> Result<DmaBufRegistrationWithItsPlaneLayout> {
        let (response, reply_handles) = self.lookup_reply_and_its_handles(surface_id)?;
        if let Some(error) = response.get("error").and_then(serde_json::Value::as_str) {
            return Err(Error::Configuration(format!("lookup: {error}")));
        }
        refuse_a_registration_that_is_no_dma_buf("lookup", surface_id, &response)?;
        let plane_handles = plane_handles_of_reply("lookup", &response, reply_handles)?;
        let [dma_buf_fd] = <[OwnedFd; 1]>::try_from(plane_handles).map_err(|plane_handles| {
            Error::Configuration(format!(
                "lookup of '{surface_id}': {} plane fds, where one DMA-BUF holds every plane",
                plane_handles.len()
            ))
        })?;
        let allocation_byte_size = plane_sizes_of_reply(&response, 1)[0];
        if allocation_byte_size == 0 {
            return Err(Error::Configuration(format!(
                "lookup of '{surface_id}': the registration states no allocation size"
            )));
        }
        let (pixel_format, width, height, planes) = pixel_format_extent_and_planes_of_lookup_reply(
            surface_id,
            &response,
            allocation_byte_size,
        )?;
        Ok(DmaBufRegistrationWithItsPlaneLayout {
            dma_buf_fd,
            allocation_byte_size,
            pixel_format,
            width,
            height,
            planes,
        })
    }

    /// Look a texture up from the surface-share service
    /// and import it — through its DRM format modifier when the registration
    /// states a tiled one, as a linear image otherwise. Returns the imported
    /// [`Texture`] paired with the producer's last-published
    /// `current_image_layout`, the source layout of a cross-process
    /// consumer's first acquire barrier.
    pub(crate) fn lookup_texture(
        &self,
        surface_id: &str,
    ) -> Result<(Texture, streamlib_consumer_rhi::VulkanLayout)> {
        let (response, reply_handles) = self.lookup_reply_and_its_handles(surface_id)?;

        if let Some(error) = response
            .get("error")
            .and_then(|v: &serde_json::Value| v.as_str())
        {
            return Err(Error::Configuration(format!("lookup_texture: {}", error)));
        }

        // Refused by name before anything is parsed: a pool slot answers
        // this lookup too, in the pixel-buffer vocabulary, and it is not a
        // texture whatever its format string parses as.
        let resource_type = response
            .get("resource_type")
            .and_then(|v| v.as_str())
            .unwrap_or(SURFACE_RESOURCE_TYPE_PIXEL_BUFFER);
        if resource_type != SURFACE_RESOURCE_TYPE_TEXTURE {
            return Err(Error::Configuration(format!(
                "lookup_texture: {surface_id:?} is registered as a {resource_type}, not a texture"
            )));
        }

        refuse_a_registration_that_is_no_dma_buf("lookup_texture", surface_id, &response)?;

        // A texture registration carries one plane; anything past it closes
        // here.
        let dma_buf_fd = plane_handles_of_reply("lookup_texture", &response, reply_handles)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                Error::Configuration(format!(
                    "lookup_texture: '{surface_id}' came with no memory"
                ))
            })?;

        let width = response
            .get("width")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                Error::Configuration("lookup_texture: missing width in response".into())
            })? as u32;

        let height = response
            .get("height")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                Error::Configuration("lookup_texture: missing height in response".into())
            })? as u32;

        let format_str = response
            .get("format")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                Error::Configuration("lookup_texture: missing format in response".into())
            })?;

        use crate::core::rhi::TextureFormat;

        let format = TextureFormat::from_wire_name(format_str).ok_or_else(|| {
            Error::Configuration(format!("lookup_texture: unknown format '{}'", format_str))
        })?;

        let vulkan_device =
            crate::vulkan::rhi::memory_and_buffers::vulkan_buffer::VULKAN_DEVICE_FOR_IMPORT
                .get()
                .ok_or_else(|| {
                    Error::NotSupported(
                        "lookup_texture: HostVulkanDevice not initialized for import".into(),
                    )
                })?;

        let drm_format_modifier = response
            .get("drm_format_modifier")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let vulkan_texture = if drm_format_modifier == 0 {
            let allocation_size =
                (width as u64) * (height as u64) * (format.bytes_per_pixel() as u64);
            crate::vulkan::rhi::HostVulkanTexture::from_dma_buf_fd(
                vulkan_device,
                dma_buf_fd,
                width,
                height,
                format,
                allocation_size,
            )?
        } else {
            let tiled = TiledDmaBufTextureOfALookupReply::of(&response)?;
            crate::vulkan::rhi::HostVulkanTexture::import_dma_buf_with_drm_format_modifier(
                vulkan_device,
                vec![dma_buf_fd],
                &[tiled.plane_offset_bytes],
                &[tiled.plane_stride_bytes],
                drm_format_modifier,
                width,
                height,
                format,
                tiled.allocation_byte_size,
                tiled.usage,
            )?
        };

        // Absent or unparseable is UNDEFINED: the producer published no
        // layout.
        let current_image_layout = response
            .get("current_image_layout")
            .and_then(|v| v.as_i64())
            .map(|raw| streamlib_consumer_rhi::VulkanLayout(raw as i32))
            .unwrap_or(streamlib_consumer_rhi::VulkanLayout::UNDEFINED);

        Ok((Texture::from_vulkan(vulkan_texture), current_image_layout))
    }
}
