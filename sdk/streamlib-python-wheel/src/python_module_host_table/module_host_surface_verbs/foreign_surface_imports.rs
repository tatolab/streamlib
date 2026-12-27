// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The import verbs of the module host table: memory another device or API made, adopted as a
//! surface lent to native code.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use tatolab_module_sdk::module_host_table_abi::MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES;
use tatolab_module_sdk::module_host_table_abi::{
    ModuleHostTableD3D11TextureImport, ModuleHostTableDmaBufImport, ModuleHostTableIOSurfaceImport,
    ModuleHostTableOpaqueWin32HandleImport, ModuleHostTableSurfaceHandle, ModuleHostTableUtf8,
};

use streamlib::sdk::rhi::PixelFormat;

use super::{SurfaceLentToNativeCodeOrigin, SurfacesLentToNativeCode};
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// `stated_plane_count` as a length, or the refusal of a count the table's planes do not hold.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn count_of_planes_an_import_states(stated_plane_count: u32) -> Result<usize, String> {
    let plane_count = stated_plane_count as usize;
    if !(1..=MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES).contains(&plane_count) {
        return Err(format!(
            "an import states 1 to {MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES} planes, not \
             {plane_count}"
        ));
    }
    Ok(plane_count)
}

/// The pixel format an import names by its wire name.
fn pixel_format_an_import_names(
    pixel_format_name: &ModuleHostTableUtf8,
) -> Result<PixelFormat, String> {
    // SAFETY: the SDK hands a view live for the call.
    let pixel_format_name = unsafe { pixel_format_name.as_str() }
        .map_err(|not_utf8| format!("a pixel format name is UTF-8: {not_utf8}"))?;
    PixelFormat::parse_wire_name(pixel_format_name)
}

impl SurfacesLentToNativeCode {
    fn surface_share_client_adopting(
        &self,
        foreign_memory: &str,
    ) -> Result<&HelperProcessGpuExchangeClient, String> {
        self.surface_share_client.as_deref().ok_or_else(|| {
            format!(
                "this helper was started without its surface-share channel, so it adopts no \
                 {foreign_memory}"
            )
        })
    }

    fn lend_an_adopted_surface(&self, adopted_surface_id: String) -> ModuleHostTableSurfaceHandle {
        self.lend(
            adopted_surface_id,
            SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface,
        )
    }

    /// Adopt the DMA-BUF `dma_buf_import` describes.
    #[cfg(target_os = "linux")]
    pub(in crate::python_module_host_table) fn import_dma_buf(
        &self,
        dma_buf_import: &ModuleHostTableDmaBufImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use crate::python_helper_process_pixel_exchange::{
            DRM_FORMAT_MOD_LINEAR, ForeignDmaBufTextureWithATiledModifier,
            foreign_dma_buf_plane_layout,
        };
        let plane_count = count_of_planes_an_import_states(dma_buf_import.plane_count)?;
        let pixel_format = pixel_format_an_import_names(&dma_buf_import.pixel_format)?;
        let plane_offsets_bytes = &dma_buf_import.plane_offsets_bytes[..plane_count];
        let plane_strides_bytes = &dma_buf_import.plane_strides_bytes[..plane_count];
        let surface_share_client = self.surface_share_client_adopting("DMA-BUF")?;
        let adopted_surface_id = if dma_buf_import.drm_format_modifier == DRM_FORMAT_MOD_LINEAR {
            let (allocation_byte_size, planes) = foreign_dma_buf_plane_layout(
                pixel_format,
                dma_buf_import.width,
                dma_buf_import.height,
                Some(dma_buf_import.allocation_byte_size),
                Some(plane_offsets_bytes.to_vec()),
                Some(plane_strides_bytes.to_vec()),
                dma_buf_import.drm_format_modifier,
            )?;
            surface_share_client.register_foreign_dma_buf(
                dma_buf_import.fd,
                dma_buf_import.width,
                dma_buf_import.height,
                pixel_format,
                allocation_byte_size,
                &planes,
            )
        } else {
            let texture = ForeignDmaBufTextureWithATiledModifier::described_by(
                pixel_format,
                dma_buf_import.width,
                dma_buf_import.height,
                dma_buf_import.allocation_byte_size,
                plane_offsets_bytes,
                plane_strides_bytes,
                dma_buf_import.drm_format_modifier,
            )?;
            surface_share_client
                .register_foreign_dma_buf_texture_with_a_tiled_modifier(dma_buf_import.fd, &texture)
        }
        .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend_an_adopted_surface(adopted_surface_id))
    }

    /// Refuses by name: DMA-BUF is a Linux handle.
    #[cfg(not(target_os = "linux"))]
    pub(in crate::python_module_host_table) fn import_dma_buf(
        &self,
        _dma_buf_import: &ModuleHostTableDmaBufImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err("surface_import_dma_buf is Linux-only: a DMA-BUF is a Linux fd".to_string())
    }

    /// Adopt the memory of the Vulkan buffer `opaque_win32_handle_import`
    /// describes.
    #[cfg(target_os = "windows")]
    pub(in crate::python_module_host_table) fn import_opaque_win32_handle(
        &self,
        opaque_win32_handle_import: &ModuleHostTableOpaqueWin32HandleImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use std::os::windows::io::BorrowedHandle;

        use crate::python_helper_process_pixel_exchange::ForeignVulkanBufferBehindAnOpaqueHandle;

        let plane_count = count_of_planes_an_import_states(opaque_win32_handle_import.plane_count)?;
        if opaque_win32_handle_import.memory_handle.is_null() {
            return Err("an opaque Windows handle import names a null handle".to_string());
        }
        let pixel_format = pixel_format_an_import_names(&opaque_win32_handle_import.pixel_format)?;
        let buffer = ForeignVulkanBufferBehindAnOpaqueHandle {
            width: opaque_win32_handle_import.width,
            height: opaque_win32_handle_import.height,
            pixel_format,
            allocation_byte_size: opaque_win32_handle_import.allocation_byte_size,
            memory_type_index: opaque_win32_handle_import.memory_type_index,
            plane_offsets_bytes: opaque_win32_handle_import.plane_offsets_bytes[..plane_count]
                .to_vec(),
            plane_strides_bytes: opaque_win32_handle_import.plane_strides_bytes[..plane_count]
                .to_vec(),
        };
        let surface_share_client =
            self.surface_share_client_adopting("memory behind an opaque Windows handle")?;
        // SAFETY: the SDK's contract is a handle the caller keeps open for the
        // call; one that names nothing open is refused as it is duplicated.
        let foreign_memory = unsafe {
            BorrowedHandle::borrow_raw(opaque_win32_handle_import.memory_handle.cast_mut())
        };
        let adopted_surface_id = surface_share_client
            .register_a_foreign_vulkan_buffer(foreign_memory, &buffer)
            .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend_an_adopted_surface(adopted_surface_id))
    }

    /// Refuses by name: an opaque NT handle is a Windows handle.
    #[cfg(not(target_os = "windows"))]
    pub(in crate::python_module_host_table) fn import_opaque_win32_handle(
        &self,
        _opaque_win32_handle_import: &ModuleHostTableOpaqueWin32HandleImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err(
            "surface_import_opaque_win32_handle is Windows-only: an NT handle is a Windows handle"
                .to_string(),
        )
    }

    /// Adopt the shared texture `d3d11_texture_import` describes.
    #[cfg(target_os = "windows")]
    pub(in crate::python_module_host_table) fn import_d3d11_texture(
        &self,
        d3d11_texture_import: &ModuleHostTableD3D11TextureImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use std::os::windows::io::BorrowedHandle;

        use crate::python_helper_process_pixel_exchange::ForeignD3D11Texture;

        if d3d11_texture_import.texture_handle.is_null() {
            return Err("a Direct3D 11 texture import names a null handle".to_string());
        }
        let pixel_format = pixel_format_an_import_names(&d3d11_texture_import.pixel_format)?;
        let texture = ForeignD3D11Texture::described_by(
            pixel_format,
            d3d11_texture_import.width,
            d3d11_texture_import.height,
        )?;
        let surface_share_client = self.surface_share_client_adopting("Direct3D 11 texture")?;
        // SAFETY: the SDK's contract is a handle the caller keeps open for the
        // call; one that names nothing open is refused as it is duplicated.
        let texture_handle =
            unsafe { BorrowedHandle::borrow_raw(d3d11_texture_import.texture_handle.cast_mut()) };
        let adopted_surface_id = surface_share_client
            .register_a_foreign_d3d11_texture(texture_handle, &texture)
            .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend_an_adopted_surface(adopted_surface_id))
    }

    /// Refuses by name: Direct3D 11 is Windows'.
    #[cfg(not(target_os = "windows"))]
    pub(in crate::python_module_host_table) fn import_d3d11_texture(
        &self,
        _d3d11_texture_import: &ModuleHostTableD3D11TextureImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err(
            "surface_import_d3d11_texture is Windows-only: Direct3D 11 is a Windows API"
                .to_string(),
        )
    }

    /// Adopt the IOSurface `iosurface_import` names.
    #[cfg(target_os = "macos")]
    pub(in crate::python_module_host_table) fn import_iosurface(
        &self,
        iosurface_import: &ModuleHostTableIOSurfaceImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        let pixel_format = pixel_format_an_import_names(&iosurface_import.pixel_format)?;
        let iosurface = std::ptr::NonNull::new(iosurface_import.iosurface.cast_mut())
            .ok_or_else(|| "an IOSurface import names a null IOSurfaceRef".to_string())?;
        // SAFETY: the SDK's contract is a live IOSurfaceRef the caller keeps
        // for the call; this borrows it without taking a reference.
        let iosurface: &objc2_io_surface::IOSurfaceRef = unsafe { iosurface.cast().as_ref() };
        let surface_share_client = self.surface_share_client_adopting("IOSurface")?;
        let adopted_surface_id = surface_share_client
            .register_foreign_iosurface(
                iosurface,
                iosurface_import.width,
                iosurface_import.height,
                pixel_format,
            )
            .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend_an_adopted_surface(adopted_surface_id))
    }

    /// Refuses by name: an IOSurface is a macOS handle.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(in crate::python_module_host_table) fn import_iosurface(
        &self,
        _iosurface_import: &ModuleHostTableIOSurfaceImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err("surface_import_iosurface is macOS-only: an IOSurface is a macOS handle".to_string())
    }
}
