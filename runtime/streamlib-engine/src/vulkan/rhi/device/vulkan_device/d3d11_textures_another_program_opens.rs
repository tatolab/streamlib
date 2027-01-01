// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Direct3D 11 textures on the engine's graphics card: those allocated for the image a window in
//! another program opens, and those another program draws into and the engine reads. Chromium opens
//! a shared Direct3D 11 texture and no Vulkan memory, and Vulkan can import such a texture but
//! export none.

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrExternalMemoryWin32ExtensionDeviceCommands as _;
use windows::Win32::Foundation::{HANDLE, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11Device1, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter1,
    IDXGIFactory4, IDXGIResource1,
};
use windows::core::{Interface as _, PCWSTR};

use super::HostVulkanDevice;
use crate::core::rhi::TextureFormat;
use crate::core::{Error, Result};

/// The Direct3D 11 format of a shared texture holding `format`'s texels, `None` for one Chromium
/// opens no shared texture in.
fn dxgi_format_of_a_shared_texture(format: TextureFormat) -> Option<DXGI_FORMAT> {
    match format {
        TextureFormat::Rgba8Unorm => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        TextureFormat::Bgra8Unorm => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        TextureFormat::Rgba16Float => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        _ => None,
    }
}

/// A Direct3D 11 device on the graphics card `luid` names, which must be the engine's: a texture of
/// another card imports into no Vulkan device of this one.
fn d3d11_device_on_the_card(luid: [u8; 8]) -> windows::core::Result<ID3D11Device> {
    let [low_0, low_1, low_2, low_3, high_0, high_1, high_2, high_3] = luid;
    let luid = LUID {
        LowPart: u32::from_ne_bytes([low_0, low_1, low_2, low_3]),
        HighPart: i32::from_ne_bytes([high_0, high_1, high_2, high_3]),
    };
    // SAFETY: plain COM calls, whose out pointers live past them.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(luid)?;
        let mut device = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        device.ok_or_else(windows::core::Error::empty)
    }
}

/// An NT handle to a new texture of `width` by `height` on `device`, which keeps the texture alive.
fn shared_texture_handle(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> windows::core::Result<OwnedHandle> {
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
    // SAFETY: the description and the out pointer live past the calls, and the NT handle returned
    // is this function's to close.
    unsafe {
        let mut texture = None;
        device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let shared: IDXGIResource1 = texture.ok_or_else(windows::core::Error::empty)?.cast()?;
        let handle = shared.CreateSharedHandle(
            None,
            (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
            PCWSTR::null(),
        )?;
        drop(shared);
        // Direct3D 11 lets go of a released texture only once its device's context is flushed.
        device.GetImmediateContext()?.Flush();
        Ok(OwnedHandle::from_raw_handle(handle.0))
    }
}

impl HostVulkanDevice {
    /// A new Direct3D 11 device on this device's graphics card, the only one whose textures it
    /// imports.
    pub(crate) fn new_d3d11_device_on_its_graphics_card(&self) -> Result<ID3D11Device> {
        let luid = self.physical_device_luid.ok_or_else(|| {
            Error::NotSupported(format!(
                "{} is no graphics card Direct3D knows, so no window opens its pictures",
                self.device_name
            ))
        })?;
        d3d11_device_on_the_card(luid).map_err(|failure| {
            Error::GpuError(format!(
                "Direct3D 11 did not start on {}: {failure}",
                self.device_name
            ))
        })
    }

    /// An NT handle to a new Direct3D 11 texture on this device's graphics card, for
    /// [`Self::import_the_memory_of_a_d3d11_texture`] and for a window in another program to open.
    /// Refused for a format no window opens.
    pub(crate) fn new_d3d11_texture_another_program_opens(
        &self,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Result<OwnedHandle> {
        let dxgi_format = dxgi_format_of_a_shared_texture(format).ok_or_else(|| {
            Error::NotSupported(format!(
                "a window opens no shared Direct3D 11 texture holding {}",
                format.wire_name()
            ))
        })?;
        let device_failed = |failure: windows::core::Error| {
            Error::GpuError(format!(
                "Direct3D 11 did not make a {width}x{height} {} texture on {}: {failure}",
                format.wire_name(),
                self.device_name
            ))
        };
        shared_texture_handle(
            &self.d3d11_device_shared_textures_are_reached_through()?,
            width,
            height,
            dxgi_format,
        )
        .map_err(device_failed)
    }

    /// This device's own Direct3D 11 device, made at the first call and again once its graphics
    /// card was removed or reset.
    fn d3d11_device_shared_textures_are_reached_through(&self) -> Result<ID3D11Device> {
        let mut d3d11_device = self.d3d11_device_shared_textures_are_reached_through.lock();
        if let Some(device) = d3d11_device.as_ref() {
            // SAFETY: a plain COM call.
            if unsafe { device.GetDeviceRemovedReason() }.is_ok() {
                return Ok(device.clone());
            }
        }
        let device = self.new_d3d11_device_on_its_graphics_card()?;
        *d3d11_device = Some(device.clone());
        Ok(device)
    }

    /// Refuse the shared texture `texture_handle` names unless it opens on this device's graphics
    /// card and is `width` by `height` of `format`, with one mip level, one array layer, one sample
    /// and no keyed mutex: Vulkan is told a texture's shape and never checks it.
    pub(crate) fn refuse_a_d3d11_texture_that_is_not(
        &self,
        texture_handle: &OwnedHandle,
        (width, height): (u32, u32),
        format: TextureFormat,
    ) -> Result<()> {
        let device = self.d3d11_device_shared_textures_are_reached_through()?;
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the handle is live, and the description outlives the call that fills it.
        unsafe {
            device
                .cast::<ID3D11Device1>()
                .and_then(|device| {
                    device.OpenSharedResource1::<ID3D11Texture2D>(HANDLE(
                        texture_handle.as_raw_handle(),
                    ))
                })
                .map_err(|failure| {
                    Error::GpuError(format!(
                        "{} opens no Direct3D 11 texture by the handle: {failure}",
                        self.device_name
                    ))
                })?
                .GetDesc(&mut description);
        }
        let has_a_keyed_mutex =
            description.MiscFlags & D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0.cast_unsigned() != 0;
        if (description.Width, description.Height) == (width, height)
            && Some(description.Format) == dxgi_format_of_a_shared_texture(format)
            && (description.MipLevels, description.ArraySize) == (1, 1)
            && description.SampleDesc.Count == 1
            && !has_a_keyed_mutex
        {
            return Ok(());
        }
        Err(Error::Configuration(format!(
            "a shared Direct3D 11 texture was stated as {width}x{height} {}, and it is {}x{} of \
             DXGI format {} with {} mip levels, {} array layers, {} samples and {} keyed mutex",
            format.wire_name(),
            description.Width,
            description.Height,
            description.Format.0,
            description.MipLevels,
            description.ArraySize,
            description.SampleDesc.Count,
            if has_a_keyed_mutex { "a" } else { "no" },
        )))
    }

    /// Import the memory of the Direct3D 11 texture `texture_handle` names, dedicated to `image`,
    /// with its size. The memory holds a reference of its own.
    ///
    /// Free it with [`Self::free_imported_memory`].
    pub(crate) fn import_the_memory_of_a_d3d11_texture(
        &self,
        texture_handle: &OwnedHandle,
        image: vk::Image,
    ) -> Result<(vk::DeviceMemory, vk::DeviceSize)> {
        const HANDLE_TYPE: vk::ExternalMemoryHandleTypeFlags =
            vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE;
        if !self.supports_external_memory {
            return Err(Error::NotSupported(format!(
                "{} imports no Direct3D 11 texture: it did not enable {}",
                self.device_name,
                vk::KHR_EXTERNAL_MEMORY_WIN32_EXTENSION.name
            )));
        }
        // SAFETY: the image is this device's, and the handle is live and names a Direct3D 11 texture.
        let (image_requirements, handle_properties) = unsafe {
            let mut handle_properties = vk::MemoryWin32HandlePropertiesKHR::default();
            self.device
                .get_memory_win32_handle_properties_khr(
                    HANDLE_TYPE,
                    texture_handle.as_raw_handle(),
                    &mut handle_properties,
                )
                .map_err(|refusal| {
                    Error::GpuError(format!(
                        "{} takes no memory from a Direct3D 11 texture: {refusal}",
                        self.device_name
                    ))
                })?;
            (
                self.device.get_image_memory_requirements(image),
                handle_properties,
            )
        };
        let memory_type_index = self.find_memory_type(
            image_requirements.memory_type_bits & handle_properties.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
        let mut dedicated_to_the_image = vk::MemoryDedicatedAllocateInfo::builder().image(image);
        let mut import_info = vk::ImportMemoryWin32HandleInfoKHR::builder()
            .handle_type(HANDLE_TYPE)
            .handle(texture_handle.as_raw_handle());
        let allocate_info = vk::MemoryAllocateInfo::builder()
            .allocation_size(image_requirements.size)
            .memory_type_index(memory_type_index)
            .push_next(&mut dedicated_to_the_image)
            .push_next(&mut import_info);
        // SAFETY: the extension is enabled, and the chained structs outlive the call.
        let memory =
            unsafe { self.device.allocate_memory(&allocate_info, None) }.map_err(|refusal| {
                Error::GpuError(format!(
                    "{} did not import a Direct3D 11 texture's memory: {refusal}",
                    self.device_name
                ))
            })?;
        self.count_one_more_live_raw_allocation();
        Ok((memory, image_requirements.size))
    }
}
