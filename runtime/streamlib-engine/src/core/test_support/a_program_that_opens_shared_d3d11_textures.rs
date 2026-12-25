// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a window does with a shared Direct3D 11 texture: open it on a device of its own.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    ID3D11Device1, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface as _;

use crate::vulkan::rhi::HostVulkanDevice;

/// A reader outside the engine: a Direct3D 11 device that shares nothing with it.
pub(crate) struct AProgramThatOpensSharedTextures {
    device: ID3D11Device1,
    context: ID3D11DeviceContext,
}

impl AProgramThatOpensSharedTextures {
    /// Started on `engine`'s graphics card, the only one its textures open on.
    pub(crate) fn start_on_the_graphics_card_of(engine: &HostVulkanDevice) -> Self {
        let device = engine
            .new_d3d11_device_on_its_graphics_card()
            .expect("a Direct3D 11 device");
        // SAFETY: a plain COM call.
        let context = unsafe { device.GetImmediateContext() }.expect("the device's context");
        Self {
            device: device.cast().expect("Direct3D 11.1"),
            context,
        }
    }

    /// The format and the tightly packed rows of the texture `texture_handle` names.
    pub(crate) fn read(
        &self,
        texture_handle: HANDLE,
        bytes_per_pixel: usize,
    ) -> (DXGI_FORMAT, Vec<u8>) {
        // SAFETY: the handle names a live shared texture, and the staging copy is mapped for as
        // long as its rows are read.
        unsafe {
            let shared: ID3D11Texture2D = self
                .device
                .OpenSharedResource1(texture_handle)
                .expect("another program opens the texture");
            let mut description = D3D11_TEXTURE2D_DESC::default();
            shared.GetDesc(&mut description);
            let format = description.Format;
            let (width, height) = (description.Width as usize, description.Height as usize);
            description.Usage = D3D11_USAGE_STAGING;
            description.BindFlags = 0;
            description.MiscFlags = 0;
            description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0.cast_unsigned();
            let mut readback = None;
            self.device
                .CreateTexture2D(&description, None, Some(&mut readback))
                .expect("a texture the CPU reads");
            let readback = readback.expect("the texture made");
            self.context.CopyResource(&readback, &shared);
            let mut mapped = Default::default();
            self.context
                .Map(&readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("the CPU maps the copy");
            let rows = (0..height)
                .flat_map(|row| {
                    std::slice::from_raw_parts(
                        mapped
                            .pData
                            .cast::<u8>()
                            .add(row * mapped.RowPitch as usize),
                        width * bytes_per_pixel,
                    )
                    .to_vec()
                })
                .collect();
            self.context.Unmap(&readback, 0);
            (format, rows)
        }
    }
}
