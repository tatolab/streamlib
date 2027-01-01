// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What another program does with shared Direct3D 11 textures: open one of the engine's on a device
//! of its own, as a window does, and draw into one it shares, as a browser does.

use std::os::windows::io::{FromRawHandle as _, OwnedHandle};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
    D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, ID3D11Device1, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIResource1,
};
use windows::core::{BOOL, Interface as _, PCWSTR};

use crate::vulkan::rhi::HostVulkanDevice;

/// A texture [`AProgramThatOpensSharedTextures`] made, which another device opens by its handle.
pub(crate) struct ATextureTheProgramShares {
    texture: ID3D11Texture2D,
    width: u32,
}

/// A program outside the engine: a Direct3D 11 device that shares nothing with it.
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

    /// A new texture of 4-byte texels this program draws into, with the handle others open it by.
    pub(crate) fn make_a_texture_it_shares(
        &self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> (ATextureTheProgramShares, OwnedHandle) {
        let description = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0).cast_unsigned(),
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                .cast_unsigned(),
        };
        // SAFETY: the description and the out pointer live past the calls, and the NT handle is
        // this function's to close.
        unsafe {
            let mut texture = None;
            self.device
                .CreateTexture2D(&description, None, Some(&mut texture))
                .expect("a texture to share");
            let texture = texture.expect("the texture made");
            let handle = texture
                .cast::<IDXGIResource1>()
                .and_then(|shared| {
                    shared.CreateSharedHandle(
                        None,
                        (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                        PCWSTR::null(),
                    )
                })
                .expect("the texture's handle");
            (
                ATextureTheProgramShares { texture, width },
                OwnedHandle::from_raw_handle(handle.0),
            )
        }
    }

    /// Write `rows`, tightly packed 4-byte texels, over the whole of `shared`, and return once the
    /// graphics card has written them.
    pub(crate) fn draw(&self, shared: &ATextureTheProgramShares, rows: &[u8]) {
        // SAFETY: `rows` holds the whole texture and outlives the call that copies it, and the
        // query's answer outlives each call that writes it.
        unsafe {
            self.context.UpdateSubresource(
                &shared.texture,
                0,
                None,
                rows.as_ptr().cast(),
                shared.width * 4,
                0,
            );
            let mut written = None;
            self.device
                .CreateQuery(
                    &D3D11_QUERY_DESC {
                        Query: D3D11_QUERY_EVENT,
                        MiscFlags: 0,
                    },
                    Some(&mut written),
                )
                .expect("a query of the writes");
            let written = written.expect("the query made");
            self.context.End(&written);
            let mut is_written = BOOL(0);
            while !is_written.as_bool() {
                self.context
                    .GetData(
                        &written,
                        Some((&raw mut is_written).cast()),
                        size_of::<BOOL>() as u32,
                        0,
                    )
                    .expect("the graphics card answers");
                std::thread::yield_now();
            }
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
