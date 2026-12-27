// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a surface store looks up as a Direct3D 11 texture another program shares.

use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::parse_vk_image_create_info_fields;
use crate::core::rhi::Texture;
use crate::core::{Error, Result};
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::HostVulkanTexture;
use crate::vulkan::rhi::memory_and_buffers::vulkan_buffer::VULKAN_DEVICE_FOR_IMPORT;

use super::surface_share_replies::{TextureOfALookupReply, plane_handles_of_reply};
use super::{SURFACE_HANDLE_TYPE_D3D11_TEXTURE, SurfaceStoreInner};

impl SurfaceStoreInner {
    /// Look a texture up from the surface-share service and import it, paired with the layout its
    /// registration states. Only a shared Direct3D 11 texture is imported: any other texture here
    /// is one the engine made itself.
    pub(super) fn lookup_texture(
        &self,
        surface_id: &str,
    ) -> Result<(Texture, streamlib_consumer_rhi::VulkanLayout)> {
        let (response, reply_handles) = self.lookup_reply_and_its_handles(surface_id)?;
        let stated = TextureOfALookupReply::of(surface_id, &response)?;
        let handle_type = response
            .get("handle_type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if handle_type != SURFACE_HANDLE_TYPE_D3D11_TEXTURE {
            return Err(Error::NotSupported(format!(
                "lookup_texture of '{surface_id}': registered as {handle_type:?}, and on Windows \
                 the engine imports only a shared Direct3D 11 texture"
            )));
        }
        let texture_handle = plane_handles_of_reply("lookup_texture", &response, reply_handles)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                Error::Configuration(format!(
                    "lookup_texture: '{surface_id}' came with no memory"
                ))
            })?;
        let vulkan_device = VULKAN_DEVICE_FOR_IMPORT.get().ok_or_else(|| {
            Error::NotSupported(
                "lookup_texture: HostVulkanDevice not initialized for import".into(),
            )
        })?;
        let imported = HostVulkanTexture::import_a_d3d11_texture(
            vulkan_device,
            &texture_handle,
            (stated.width, stated.height),
            stated.format,
            parse_vk_image_create_info_fields(&response).vk_image_usage,
        )?;
        Ok((Texture::from_vulkan(imported), stated.current_image_layout))
    }

    /// Register the texture `texture_handle` names the way a helper adopts one another program
    /// draws into.
    #[cfg(test)]
    pub(super) fn check_in_a_d3d11_texture_another_program_shares(
        &self,
        texture_handle: std::os::windows::io::OwnedHandle,
        (width, height): (u32, u32),
        format: crate::core::rhi::TextureFormat,
    ) -> Result<String> {
        const VK_IMAGE_USAGE_TRANSFER_SRC: u32 = 0x1;
        const VK_IMAGE_USAGE_SAMPLED: u32 = 0x4;
        let response = self.send_surface_share_request_owning_handles(
            "check_in",
            &serde_json::json!({
                "op": "check_in",
                "runtime_id": self.runtime_id,
                "width": width,
                "height": height,
                "format": format.wire_name(),
                "resource_type": "texture",
                "handle_type": SURFACE_HANDLE_TYPE_D3D11_TEXTURE,
                "plane_sizes": [u64::from(width) * u64::from(height) * 4],
                "plane_offsets": [0u64],
                "plane_strides": [u64::from(width) * 4],
                "current_image_layout": streamlib_consumer_rhi::VulkanLayout::GENERAL.0,
                "vk_image_usage": VK_IMAGE_USAGE_TRANSFER_SRC | VK_IMAGE_USAGE_SAMPLED,
            }),
            vec![texture_handle],
        )?;
        if let Some(refusal) = response.get("error").and_then(serde_json::Value::as_str) {
            return Err(Error::Configuration(format!("check_in: {refusal}")));
        }
        super::surface_id_of_check_in_answer(&response)
    }
}
