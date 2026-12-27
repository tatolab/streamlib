// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::windows::io::BorrowedHandle;

use pyo3::prelude::*;
use streamlib::sdk::rhi::{PixelFormat, TextureFormat};

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// `VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_SAMPLED_BIT`: a texture another program draws
/// into is only ever read.
const FOREIGN_D3D11_TEXTURE_VK_IMAGE_USAGE: u32 = 0x01 | 0x04;

/// `VK_IMAGE_LAYOUT_GENERAL`, the layout Vulkan reads another API's image from without discarding
/// what that API wrote.
const FOREIGN_D3D11_TEXTURE_VK_IMAGE_LAYOUT: i32 = 1;

/// `D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION`.
const MOST_D3D11_TEXTURE_EXTENT: u32 = 16384;

/// A shared Direct3D 11 texture as it registers: one the parent imports and samples, never a pixel
/// buffer read row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignD3D11Texture {
    texture_format: TextureFormat,
    width: u32,
    height: u32,
}

impl ForeignD3D11Texture {
    /// Refused unless it is an `rgba32` or `bgra32` texture of a size Direct3D 11 makes.
    pub(crate) fn described_by(
        pixel_format: PixelFormat,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let texture_format = match pixel_format {
            PixelFormat::Rgba32 => TextureFormat::Rgba8Unorm,
            PixelFormat::Bgra32 => TextureFormat::Bgra8Unorm,
            other => {
                return Err(format!(
                    "a Direct3D 11 texture is imported as rgba32 or bgra32, not {}",
                    other.wire_name()
                ));
            }
        };
        let is_a_texture_extent = |extent| (1..=MOST_D3D11_TEXTURE_EXTENT).contains(&extent);
        if !is_a_texture_extent(width) || !is_a_texture_extent(height) {
            return Err(format!(
                "a Direct3D 11 texture import states a {width}x{height} texture, and one is 1 to \
                 {MOST_D3D11_TEXTURE_EXTENT} texels each way"
            ));
        }
        Ok(Self {
            texture_format,
            width,
            height,
        })
    }
}

impl HelperProcessGpuExchangeClient {
    /// Register the texture `texture_handle` opens with the surface-share service, and return the
    /// surface id the service minted. The caller owes the registration its
    /// [`Self::unregister_foreign_surface`].
    pub(crate) fn register_a_foreign_d3d11_texture(
        &self,
        texture_handle: BorrowedHandle<'_>,
        texture: &ForeignD3D11Texture,
    ) -> PyResult<String> {
        let row_byte_size =
            u64::from(texture.width) * u64::from(texture.texture_format.bytes_per_pixel());
        let texel_byte_size = row_byte_size * u64::from(texture.height);
        self.check_in_foreign_memory(
            &serde_json::json!({
                "op": "check_in",
                "runtime_id": self.foreign_surface_registration_runtime_id,
                "width": texture.width,
                "height": texture.height,
                "format": texture.texture_format.wire_name(),
                "resource_type": "texture",
                "handle_type": "d3d11_texture",
                "plane_sizes": [texel_byte_size],
                "plane_offsets": [0u64],
                "plane_strides": [row_byte_size],
                "current_image_layout": FOREIGN_D3D11_TEXTURE_VK_IMAGE_LAYOUT,
                "vk_image_usage": FOREIGN_D3D11_TEXTURE_VK_IMAGE_USAGE,
                "vk_image_allocation_size": texel_byte_size,
            }),
            texture_handle,
            "the foreign Direct3D 11 texture",
        )
    }
}
