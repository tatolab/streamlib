// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a window does with a shared Direct3D 11 texture: open it on a device of its own.

use windows::Win32::Foundation::{HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11Device1,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface as _;

/// A reader outside the engine: a Direct3D 11 device that shares nothing with it.
pub(crate) struct AProgramThatOpensSharedTextures {
    device: ID3D11Device1,
    context: ID3D11DeviceContext,
}

impl AProgramThatOpensSharedTextures {
    pub(crate) fn start() -> Self {
        let (mut device, mut context): (Option<ID3D11Device>, Option<ID3D11DeviceContext>) =
            (None, None);
        // SAFETY: the out pointers live past the call.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .expect("a Direct3D 11 device");
        Self {
            device: device
                .expect("the device made")
                .cast()
                .expect("Direct3D 11.1"),
            context: context.expect("the context made"),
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
