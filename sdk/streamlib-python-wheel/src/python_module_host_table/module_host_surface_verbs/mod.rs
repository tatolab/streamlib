// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface verbs of the module host table: a foreign DMA-BUF, opaque
//! Windows handle or IOSurface import, a node output pool texture, a lend of a
//! surface a message names, the engine's color conversion between them, and a
//! write of host-memory pixels into a texture or a read of a surface's pixels
//! into host memory, each a round trip on the helper's native escalate channel
//! or its surface-share channel, with no Python on either end.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use tatolab_module_sdk::module_host_table_abi::MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES;
use tatolab_module_sdk::module_host_table_abi::{
    ModuleHostTableColorInfo, ModuleHostTableDmaBufImport, ModuleHostTableHostMemoryPixels,
    ModuleHostTableHostMemoryPixelsToFill, ModuleHostTableIOSurfaceImport,
    ModuleHostTableNodeOutputTextureRequest, ModuleHostTableOpaqueWin32HandleImport,
    ModuleHostTableSurfaceHandle, ModuleHostTableUtf8,
};

use streamlib::sdk::iceoryx2::{
    DataChannelPayloadDescriptor, DataChannelPayloadDescriptorKind, GpuPoolSlotFrameDescriptorBody,
    ImageFrameDescriptorBody,
};

use crate::helper_process_native_escalate_channel::HelperProcessNativeEscalateChannel;
use crate::python_helper_process_pixel_exchange::GpuPoolSlotFrameClaimOfThisImporter;
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// Where a surface lent to native code came from, which decides what giving
/// it back owes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceLentToNativeCodeOrigin {
    /// Foreign memory or a foreign IOSurface this helper registered; its registration
    /// is removed.
    AdoptedForeignSurface,
    /// A node output pool slot; the pool keeps it.
    NodeOutputPoolTexture,
    /// A surface a message named, such as an upstream node's frame; it stays
    /// its publisher's, and the parent never keeps it past a conversion.
    NamedByAMessage,
}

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

struct SurfaceLentToNativeCode {
    surface_id: String,
    origin: SurfaceLentToNativeCodeOrigin,
    /// The parent resolved it for a conversion and holds it until told.
    resolved_by_the_parent_for_a_conversion: bool,
    /// The GPU pool slot an output-pool texture was acquired in, as the
    /// parent's acquire answered it.
    gpu_pool_slot_frame: Option<GpuPoolSlotFrameDescriptorBody>,
    /// The claim that keeps a message's pooled frame from its producer's
    /// reuse while native code holds it.
    claim_held_while_lent: Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>,
}

/// One node's surfaces lent to native code, by the handle the table hands out,
/// and the channels their verbs ride.
pub(super) struct SurfacesLentToNativeCode {
    surfaces_by_handle_value: Mutex<HashMap<u64, SurfaceLentToNativeCode>>,
    /// Held across one host-memory read or write, so two never use the same
    /// staging rows at once.
    host_memory_copy_in_progress: Mutex<()>,
    next_handle_value: AtomicU64,
    native_escalate_channel: Option<Arc<HelperProcessNativeEscalateChannel>>,
    surface_share_client: Option<Arc<HelperProcessGpuExchangeClient>>,
}

impl SurfacesLentToNativeCode {
    pub(super) fn new(
        native_escalate_channel: Option<Arc<HelperProcessNativeEscalateChannel>>,
        surface_share_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> Self {
        Self {
            surfaces_by_handle_value: Mutex::new(HashMap::new()),
            host_memory_copy_in_progress: Mutex::new(()),
            next_handle_value: AtomicU64::new(1),
            native_escalate_channel,
            surface_share_client,
        }
    }

    fn native_escalate_channel(&self) -> Result<&HelperProcessNativeEscalateChannel, String> {
        self.native_escalate_channel.as_deref().ok_or_else(|| {
            "this helper was started without a native escalate channel to its parent, so \
             native code reaches no GPU"
                .to_string()
        })
    }

    fn lend(
        &self,
        surface_id: String,
        origin: SurfaceLentToNativeCodeOrigin,
    ) -> ModuleHostTableSurfaceHandle {
        self.lend_holding(surface_id, origin, |lent| lent)
    }

    fn lend_holding(
        &self,
        surface_id: String,
        origin: SurfaceLentToNativeCodeOrigin,
        what_the_lend_holds: impl FnOnce(SurfaceLentToNativeCode) -> SurfaceLentToNativeCode,
    ) -> ModuleHostTableSurfaceHandle {
        let value = self.next_handle_value.fetch_add(1, Ordering::Relaxed);
        self.surfaces_by_handle_value.lock().insert(
            value,
            what_the_lend_holds(SurfaceLentToNativeCode {
                surface_id,
                origin,
                resolved_by_the_parent_for_a_conversion: false,
                gpu_pool_slot_frame: None,
                claim_held_while_lent: None,
            }),
        );
        ModuleHostTableSurfaceHandle { value }
    }

    /// Lend the pooled GPU frame `payload_descriptor` names, an Image frame's
    /// slot or a GPU pool slot frame, claimed until native code releases it.
    pub(super) fn lend_the_pooled_gpu_frame_a_message_carries(
        &self,
        payload_descriptor: &DataChannelPayloadDescriptor,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        let pooled_frame = gpu_pool_slot_frame_a_message_names(payload_descriptor)?;
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share service, so it claims no \
             pooled frame"
                .to_string()
        })?;
        let claim = surface_share_client
            .note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message(pooled_frame)?;
        let surface_id = surface_share_client
            .published_frame_id_of_the_pooled_gpu_frame(&pooled_frame)
            .ok_or_else(|| {
                "the message names a GPU pool slot no claim table this helper holds covers"
                    .to_string()
            })?;
        Ok(self.lend_holding(
            surface_id,
            SurfaceLentToNativeCodeOrigin::NamedByAMessage,
            |lent| SurfaceLentToNativeCode {
                claim_held_while_lent: claim,
                ..lent
            },
        ))
    }

    /// The GPU pool slot an output-pool texture was acquired in.
    pub(super) fn gpu_pool_slot_frame_of_a_pool_texture(
        &self,
        surface: ModuleHostTableSurfaceHandle,
    ) -> Result<DataChannelPayloadDescriptor, String> {
        match self.surfaces_by_handle_value.lock().get(&surface.value) {
            Some(lent) if lent.origin == SurfaceLentToNativeCodeOrigin::NodeOutputPoolTexture => lent
                .gpu_pool_slot_frame
                .map(DataChannelPayloadDescriptor::gpu_pool_slot_frame)
                .ok_or_else(|| {
                    format!(
                        "output-pool texture {} sits in a pool with no claim table, so it has no \
                         GPU pool slot to name",
                        lent.surface_id
                    )
                }),
            Some(lent) => Err(format!(
                "surface {} is not a texture acquired from a node output pool, so it names no \
                 slot this node can write",
                lent.surface_id
            )),
            None => Err(format!(
                "surface handle {} names no surface this table lent",
                surface.value
            )),
        }
    }

    /// The surface id an output-pool texture's handle names; an imported
    /// foreign surface's handle is refused, because its pixels are its producer's.
    fn output_pool_texture_id_of_a_handle(
        &self,
        surface: ModuleHostTableSurfaceHandle,
    ) -> Result<String, String> {
        match self.surfaces_by_handle_value.lock().get(&surface.value) {
            Some(lent) if lent.origin == SurfaceLentToNativeCodeOrigin::NodeOutputPoolTexture => {
                Ok(lent.surface_id.clone())
            }
            Some(lent) => Err(format!(
                "surface {} is an imported foreign surface, which takes no write: acquire a texture \
                 from a node output pool",
                lent.surface_id
            )),
            None => Err(format!(
                "surface handle {} names no surface this table lent",
                surface.value
            )),
        }
    }

    fn surface_id_of_a_handle(
        &self,
        surface: ModuleHostTableSurfaceHandle,
    ) -> Result<String, String> {
        self.surfaces_by_handle_value
            .lock()
            .get(&surface.value)
            .map(|lent| lent.surface_id.clone())
            .ok_or_else(|| {
                format!(
                    "surface handle {} names no surface this table lent",
                    surface.value
                )
            })
    }

    /// Adopt the DMA-BUF `dma_buf_import` describes.
    #[cfg(target_os = "linux")]
    pub(super) fn import_dma_buf(
        &self,
        dma_buf_import: &ModuleHostTableDmaBufImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use crate::python_helper_process_pixel_exchange::{
            DRM_FORMAT_MOD_LINEAR, ForeignDmaBufTextureWithATiledModifier,
            foreign_dma_buf_plane_layout,
        };
        use streamlib::sdk::rhi::PixelFormat;

        let plane_count = count_of_planes_an_import_states(dma_buf_import.plane_count)?;
        // SAFETY: the SDK hands a view live for the call.
        let pixel_format_name = unsafe { dma_buf_import.pixel_format.as_str() }
            .map_err(|not_utf8| format!("a pixel format name is UTF-8: {not_utf8}"))?;
        let pixel_format = PixelFormat::parse_wire_name(pixel_format_name)?;
        let plane_offsets_bytes = &dma_buf_import.plane_offsets_bytes[..plane_count];
        let plane_strides_bytes = &dma_buf_import.plane_strides_bytes[..plane_count];
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share channel, so it adopts no \
             DMA-BUF"
                .to_string()
        })?;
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
        Ok(self.lend(
            adopted_surface_id,
            SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface,
        ))
    }

    /// Refuses by name: DMA-BUF is a Linux handle.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn import_dma_buf(
        &self,
        _dma_buf_import: &ModuleHostTableDmaBufImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err("surface_import_dma_buf is Linux-only: a DMA-BUF is a Linux fd".to_string())
    }

    /// Adopt the memory of the Vulkan buffer `opaque_win32_handle_import`
    /// describes.
    #[cfg(target_os = "windows")]
    pub(super) fn import_opaque_win32_handle(
        &self,
        opaque_win32_handle_import: &ModuleHostTableOpaqueWin32HandleImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use std::os::windows::io::BorrowedHandle;

        use streamlib::sdk::rhi::PixelFormat;

        use crate::python_helper_process_pixel_exchange::ForeignVulkanBufferBehindAnOpaqueHandle;

        let plane_count = count_of_planes_an_import_states(opaque_win32_handle_import.plane_count)?;
        if opaque_win32_handle_import.memory_handle.is_null() {
            return Err("an opaque Windows handle import names a null handle".to_string());
        }
        // SAFETY: the SDK hands a view live for the call.
        let pixel_format_name = unsafe { opaque_win32_handle_import.pixel_format.as_str() }
            .map_err(|not_utf8| format!("a pixel format name is UTF-8: {not_utf8}"))?;
        let buffer = ForeignVulkanBufferBehindAnOpaqueHandle {
            width: opaque_win32_handle_import.width,
            height: opaque_win32_handle_import.height,
            pixel_format: PixelFormat::parse_wire_name(pixel_format_name)?,
            allocation_byte_size: opaque_win32_handle_import.allocation_byte_size,
            memory_type_index: opaque_win32_handle_import.memory_type_index,
            plane_offsets_bytes: opaque_win32_handle_import.plane_offsets_bytes[..plane_count]
                .to_vec(),
            plane_strides_bytes: opaque_win32_handle_import.plane_strides_bytes[..plane_count]
                .to_vec(),
        };
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share channel, so it adopts no memory \
             behind an opaque Windows handle"
                .to_string()
        })?;
        // SAFETY: the SDK's contract is a handle the caller keeps open for the
        // call; one that names nothing open is refused as it is duplicated.
        let foreign_memory = unsafe {
            BorrowedHandle::borrow_raw(opaque_win32_handle_import.memory_handle.cast_mut())
        };
        let adopted_surface_id = surface_share_client
            .register_a_foreign_vulkan_buffer(foreign_memory, &buffer)
            .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend(
            adopted_surface_id,
            SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface,
        ))
    }

    /// Refuses by name: an opaque NT handle is a Windows handle.
    #[cfg(not(target_os = "windows"))]
    pub(super) fn import_opaque_win32_handle(
        &self,
        _opaque_win32_handle_import: &ModuleHostTableOpaqueWin32HandleImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err(
            "surface_import_opaque_win32_handle is Windows-only: an NT handle is a Windows handle"
                .to_string(),
        )
    }

    /// Adopt the IOSurface `iosurface_import` names.
    #[cfg(target_os = "macos")]
    pub(super) fn import_iosurface(
        &self,
        iosurface_import: &ModuleHostTableIOSurfaceImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        use streamlib::sdk::rhi::PixelFormat;

        // SAFETY: the SDK hands a view live for the call.
        let pixel_format_name = unsafe { iosurface_import.pixel_format.as_str() }
            .map_err(|not_utf8| format!("a pixel format name is UTF-8: {not_utf8}"))?;
        let pixel_format = PixelFormat::parse_wire_name(pixel_format_name)?;
        let iosurface = std::ptr::NonNull::new(iosurface_import.iosurface.cast_mut())
            .ok_or_else(|| "an IOSurface import names a null IOSurfaceRef".to_string())?;
        // SAFETY: the SDK's contract is a live IOSurfaceRef the caller keeps
        // for the call; this borrows it without taking a reference.
        let iosurface: &objc2_io_surface::IOSurfaceRef = unsafe { iosurface.cast().as_ref() };
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share service, so it adopts no \
             IOSurface"
                .to_string()
        })?;
        let adopted_surface_id = surface_share_client
            .register_foreign_iosurface(
                iosurface,
                iosurface_import.width,
                iosurface_import.height,
                pixel_format,
            )
            .map_err(|refusal| refusal.to_string())?;
        Ok(self.lend(
            adopted_surface_id,
            SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface,
        ))
    }

    /// Refuses by name: an IOSurface is a macOS handle.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn import_iosurface(
        &self,
        _iosurface_import: &ModuleHostTableIOSurfaceImport,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        Err("surface_import_iosurface is macOS-only: an IOSurface is a macOS handle".to_string())
    }

    /// Lend the surface `surface_id` names, as a message named it.
    pub(super) fn lend_surface_a_message_names(
        &self,
        surface_id: &str,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        if surface_id.is_empty() {
            return Err("a lend by surface id names no surface id".to_string());
        }
        Ok(self.lend(
            surface_id.to_string(),
            SurfaceLentToNativeCodeOrigin::NamedByAMessage,
        ))
    }

    /// Take the next texture out of the node output pool `request` names.
    pub(super) fn acquire_texture_from_node_output_pool(
        &self,
        request: &ModuleHostTableNodeOutputTextureRequest,
    ) -> Result<ModuleHostTableSurfaceHandle, String> {
        // SAFETY: the SDK hands views live for the call.
        let (pool_key, texture_format, usage) = unsafe {
            (
                request.pool_key.as_str(),
                request.texture_format.as_str(),
                request.usage.as_str(),
            )
        };
        let not_utf8 =
            |not_utf8: std::str::Utf8Error| format!("a texture request is UTF-8: {not_utf8}");
        let (pool_key, texture_format, usage) = (
            pool_key.map_err(not_utf8)?,
            texture_format.map_err(not_utf8)?,
            usage.map_err(not_utf8)?,
        );
        let usage: Vec<&str> = usage
            .split(',')
            .map(str::trim)
            .filter(|usage_name| !usage_name.is_empty())
            .collect();
        let answer = self
            .native_escalate_channel()?
            .request_from_parent(serde_json::json!({
                "op": "acquire_texture",
                "width": request.width,
                "height": request.height,
                "format": texture_format,
                "usage": usage,
                "node_output_pool": {
                    "pool_key": pool_key,
                    "rotation_depth": request.rotation_depth,
                },
            }))?;
        let surface_id = answer
            .get("handle_id")
            .and_then(|handle_id| handle_id.as_str())
            .ok_or_else(|| {
                format!("the parent's acquire_texture answer named no handle_id: {answer}")
            })?
            .to_string();
        let gpu_pool_slot_frame = gpu_pool_slot_frame_an_acquire_answered(&answer)?;
        Ok(self.lend_holding(
            surface_id,
            SurfaceLentToNativeCodeOrigin::NodeOutputPoolTexture,
            |lent| SurfaceLentToNativeCode {
                gpu_pool_slot_frame,
                ..lent
            },
        ))
    }

    /// Convert `source` into `destination` with the engine's color converter;
    /// `ycbcr_side_color` describes whichever side is YCbCr.
    pub(super) fn convert_surface_into(
        &self,
        source: ModuleHostTableSurfaceHandle,
        destination: ModuleHostTableSurfaceHandle,
        ycbcr_side_color: &ModuleHostTableColorInfo,
    ) -> Result<(), String> {
        let source_surface_id = self.surface_id_of_a_handle(source)?;
        let destination_surface_id = self.surface_id_of_a_handle(destination)?;
        let mut ycbcr_side_color_names = serde_json::Map::new();
        for (axis, name) in [
            ("primaries", ycbcr_side_color.primaries),
            ("transfer", ycbcr_side_color.transfer),
            ("matrix", ycbcr_side_color.matrix),
            ("range", ycbcr_side_color.range),
        ] {
            let name = color_axis_name(axis, name)?;
            if !name.is_empty() {
                ycbcr_side_color_names.insert(axis.to_string(), name.into());
            }
        }
        {
            let mut surfaces_by_handle_value = self.surfaces_by_handle_value.lock();
            if let Some(lent) = surfaces_by_handle_value.get_mut(&source.value)
                && lent.origin != SurfaceLentToNativeCodeOrigin::NamedByAMessage
            {
                lent.resolved_by_the_parent_for_a_conversion = true;
            }
            if let Some(lent) = surfaces_by_handle_value.get_mut(&destination.value)
                && lent.origin == SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface
            {
                lent.resolved_by_the_parent_for_a_conversion = true;
            }
        }
        if let Some(surface_share_client) = &self.surface_share_client {
            surface_share_client.note_the_engine_writes_a_brought_frame(&destination_surface_id);
        }
        self.native_escalate_channel()?
            .request_from_parent(serde_json::json!({
                "op": "convert_surface_into",
                "source_surface_id": source_surface_id,
                "destination_surface_id": destination_surface_id,
                "ycbcr_side_color": ycbcr_side_color_names,
            }))
            .map(|_answer| ())
    }

    /// Write `pixels` over every pixel of `destination`: the rows into the
    /// surface's host-visible staging, then the staging over the texture.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn write_from_host_memory(
        &self,
        destination: ModuleHostTableSurfaceHandle,
        pixels: &ModuleHostTableHostMemoryPixels,
    ) -> Result<(), String> {
        use super::host_memory_pixel_rows::copy_four_byte_pixel_rows;
        use crate::python_helper_process_pixel_exchange::CpuReadbackCopyDirection;

        let destination_surface_id = self.output_pool_texture_id_of_a_handle(destination)?;
        let source = four_byte_pixel_rows_handed_by_the_module(pixels)?;
        let native_escalate_channel = self.native_escalate_channel()?;
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share channel, so it reaches no \
             staging to write host memory through"
                .to_string()
        })?;
        let _only_write_through_this_nodes_stagings = self.host_memory_copy_in_progress.lock();
        surface_share_client
            .pool_slots_holding_a_staged_edit()
            .before_native_code_writes_over_the_surface(&destination_surface_id)?;
        let staging = surface_share_client.open_cpu_readback_export_from_native_code(
            native_escalate_channel,
            &destination_surface_id,
        )?;
        if !staging.writable {
            return Err(format!(
                "surface {destination_surface_id} takes no write: acquire it from a node \
                 output pool, whose textures take one"
            ));
        }
        let geometry = staging.pixel_geometry(&destination_surface_id)?;
        let staging_byte_size = staging.consumer_buffer.size() as usize;
        // SAFETY: the mapping spans the staging's whole allocation and lives
        // as long as the memoised import; the write lock above keeps every
        // other host-memory write of this node out of it, and the parent reads
        // the staging only inside the copy below, after this borrow ends.
        let staging_bytes = unsafe {
            std::slice::from_raw_parts_mut(staging.consumer_buffer.mapped_ptr(), staging_byte_size)
        };
        copy_four_byte_pixel_rows(
            &source,
            geometry.format,
            geometry.bytes_per_row,
            geometry.width,
            geometry.height,
            staging_bytes,
        )?;
        surface_share_client.run_cpu_readback_copy_from_native_code(
            native_escalate_channel,
            CpuReadbackCopyDirection::WholeStagingOverTheSurface,
            &destination_surface_id,
            &staging,
        )
    }

    /// Write `pixels` over every pixel of `destination`: the rows straight into
    /// the texture's IOSurface under its read-write lock, which its next reader
    /// sees once the check-out is released.
    #[cfg(target_os = "macos")]
    pub(super) fn write_from_host_memory(
        &self,
        destination: ModuleHostTableSurfaceHandle,
        pixels: &ModuleHostTableHostMemoryPixels,
    ) -> Result<(), String> {
        use super::host_memory_pixel_rows::copy_four_byte_pixel_rows;
        use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;

        let destination_surface_id = self.output_pool_texture_id_of_a_handle(destination)?;
        let source = four_byte_pixel_rows_handed_by_the_module(pixels)?;
        let surface_share_client = self.surface_share_client.as_ref().ok_or_else(|| {
            "this helper was started without its surface-share connection, so it reaches no \
             IOSurface to write host memory into"
                .to_string()
        })?;
        let _only_write_through_this_nodes_surfaces = self.host_memory_copy_in_progress.lock();
        let checked_out = surface_share_client
            .check_out_and_import(&destination_surface_id)
            .map_err(|check_out_failure| check_out_failure.to_string())?;
        let destination_view = match &checked_out {
            HelperCheckedOutSurface::Texture(texture_surface) => {
                texture_surface
                    .lock_the_iosurface_for_cpu_access_once(false)
                    .map_err(|lock_failure| lock_failure.to_string())?;
                texture_surface
                    .host_visible_pixel_plane_view()
                    .map_err(|view_failure| view_failure.to_string())?
            }
            HelperCheckedOutSurface::PixelBuffer(pixel_surface) => {
                pixel_surface
                    .lock_the_iosurface_for_cpu_access_once(false)
                    .map_err(|lock_failure| lock_failure.to_string())?;
                pixel_surface.host_visible_pixel_plane_view()
            }
            HelperCheckedOutSurface::ParentOnlyTexture(_) => {
                return Err(format!(
                    "surface {destination_surface_id} is a depth texture, which takes no pixel \
                     rows"
                ));
            }
            HelperCheckedOutSurface::StorageBuffer(_) => {
                return Err(format!(
                    "surface {destination_surface_id} is a tensor, which takes no pixel rows"
                ));
            }
        };
        if destination_view.base_address.is_null() {
            return Err(format!(
                "surface {destination_surface_id}'s IOSurface has no host mapping to write into"
            ));
        }
        let destination_byte_size =
            destination_view.bytes_per_row as usize * destination_view.height as usize;
        // SAFETY: the IOSurface holds `height` rows of `bytes_per_row` bytes at
        // its base address, mapped for as long as the check-out lives; the
        // read-write lock taken above and this node's write lock keep every
        // other writer out until the check-out drops below.
        let destination_bytes = unsafe {
            std::slice::from_raw_parts_mut(destination_view.base_address, destination_byte_size)
        };
        copy_four_byte_pixel_rows(
            &source,
            destination_view.format,
            destination_view.bytes_per_row,
            destination_view.width,
            destination_view.height,
            destination_bytes,
        )?;
        drop(checked_out);
        Ok(())
    }

    /// Read every pixel of `source` into the module's memory: the surface into
    /// its host-visible staging, then the staging's rows out.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn read_into_host_memory(
        &self,
        source: ModuleHostTableSurfaceHandle,
        pixels_to_fill: &ModuleHostTableHostMemoryPixelsToFill,
    ) -> Result<(), String> {
        use super::host_memory_pixel_rows::{FourBytePixelRows, copy_four_byte_pixel_rows};
        use crate::python_helper_process_pixel_exchange::CpuReadbackCopyDirection;

        let source_surface_id = self.surface_id_of_a_handle(source)?;
        // SAFETY: the module host table lends the memory to fill for this verb
        // alone, and nothing else views it while the verb runs.
        let (destination_format, destination_bytes) =
            unsafe { four_byte_pixel_memory_handed_by_the_module_to_fill(*pixels_to_fill) }?;
        let native_escalate_channel = self.native_escalate_channel()?;
        let surface_share_client = self.surface_share_client.as_deref().ok_or_else(|| {
            "this helper was started without its surface-share channel, so it reaches no \
             staging to read host memory through"
                .to_string()
        })?;
        let _only_read_through_this_nodes_stagings = self.host_memory_copy_in_progress.lock();
        surface_share_client
            .pool_slots_holding_a_staged_edit()
            .before_native_code_reads_the_frame_in(&source_surface_id)?;
        let staging = surface_share_client.open_cpu_readback_export_from_native_code(
            native_escalate_channel,
            &source_surface_id,
        )?;
        surface_share_client.run_cpu_readback_copy_from_native_code(
            native_escalate_channel,
            CpuReadbackCopyDirection::SurfaceIntoStaging,
            &source_surface_id,
            &staging,
        )?;
        let geometry = staging.pixel_geometry(&source_surface_id)?;
        let staging_byte_size = staging.consumer_buffer.size() as usize;
        // SAFETY: the mapping spans the staging's whole allocation and lives
        // as long as the memoised import; the copy above has completed, and the
        // lock above keeps every other host-memory copy of this node out of it.
        let staging_bytes = unsafe {
            std::slice::from_raw_parts(staging.consumer_buffer.mapped_ptr(), staging_byte_size)
        };
        copy_four_byte_pixel_rows(
            &FourBytePixelRows {
                bytes: staging_bytes,
                format: geometry.format,
                width: geometry.width,
                height: geometry.height,
                row_stride_bytes: geometry.bytes_per_row,
            },
            destination_format,
            pixels_to_fill.row_stride_bytes,
            pixels_to_fill.width,
            pixels_to_fill.height,
            destination_bytes,
        )
    }

    /// Read every pixel of `source` into the module's memory: the rows straight
    /// out of its IOSurface under a read-only lock.
    #[cfg(target_os = "macos")]
    pub(super) fn read_into_host_memory(
        &self,
        source: ModuleHostTableSurfaceHandle,
        pixels_to_fill: &ModuleHostTableHostMemoryPixelsToFill,
    ) -> Result<(), String> {
        use super::host_memory_pixel_rows::{FourBytePixelRows, copy_four_byte_pixel_rows};
        use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;

        let source_surface_id = self.surface_id_of_a_handle(source)?;
        // SAFETY: the module host table lends the memory to fill for this verb
        // alone, and nothing else views it while the verb runs.
        let (destination_format, destination_bytes) =
            unsafe { four_byte_pixel_memory_handed_by_the_module_to_fill(*pixels_to_fill) }?;
        let surface_share_client = self.surface_share_client.as_ref().ok_or_else(|| {
            "this helper was started without its surface-share connection, so it reaches no \
             IOSurface to read host memory from"
                .to_string()
        })?;
        let _only_read_through_this_nodes_surfaces = self.host_memory_copy_in_progress.lock();
        let checked_out = surface_share_client
            .check_out_and_import(&source_surface_id)
            .map_err(|check_out_failure| check_out_failure.to_string())?;
        let source_view = match &checked_out {
            HelperCheckedOutSurface::Texture(texture_surface) => {
                texture_surface
                    .lock_the_iosurface_for_cpu_access_once(true)
                    .map_err(|lock_failure| lock_failure.to_string())?;
                texture_surface
                    .host_visible_pixel_plane_view()
                    .map_err(|view_failure| view_failure.to_string())?
            }
            HelperCheckedOutSurface::PixelBuffer(pixel_surface) => {
                pixel_surface
                    .lock_the_iosurface_for_cpu_access_once(true)
                    .map_err(|lock_failure| lock_failure.to_string())?;
                pixel_surface.host_visible_pixel_plane_view()
            }
            HelperCheckedOutSurface::ParentOnlyTexture(_) => {
                return Err(format!(
                    "surface {source_surface_id} is a depth texture, which holds no pixel rows"
                ));
            }
            HelperCheckedOutSurface::StorageBuffer(_) => {
                return Err(format!(
                    "surface {source_surface_id} is a tensor, which holds no pixel rows"
                ));
            }
        };
        if source_view.base_address.is_null() {
            return Err(format!(
                "surface {source_surface_id}'s IOSurface has no host mapping to read from"
            ));
        }
        let source_byte_size = source_view.bytes_per_row as usize * source_view.height as usize;
        // SAFETY: the IOSurface holds `height` rows of `bytes_per_row` bytes at
        // its base address, mapped and read-locked for as long as the
        // check-out lives, which outlasts this borrow.
        let source_bytes =
            unsafe { std::slice::from_raw_parts(source_view.base_address, source_byte_size) };
        copy_four_byte_pixel_rows(
            &FourBytePixelRows {
                bytes: source_bytes,
                format: source_view.format,
                width: source_view.width,
                height: source_view.height,
                row_stride_bytes: source_view.bytes_per_row,
            },
            destination_format,
            pixels_to_fill.row_stride_bytes,
            pixels_to_fill.width,
            pixels_to_fill.height,
            destination_bytes,
        )?;
        drop(checked_out);
        Ok(())
    }

    /// The surface id a handle names, as a view the map keeps alive until the
    /// handle is released; empty for a handle that names nothing.
    pub(super) fn surface_id_view(
        &self,
        surface: ModuleHostTableSurfaceHandle,
    ) -> ModuleHostTableUtf8 {
        match self.surfaces_by_handle_value.lock().get(&surface.value) {
            // The text lives on the heap the entry owns, which stays put until
            // the entry is removed.
            Some(lent) => ModuleHostTableUtf8 {
                bytes: lent.surface_id.as_ptr(),
                length: lent.surface_id.len(),
            },
            None => ModuleHostTableUtf8::of(""),
        }
    }

    /// Give `surface` back, paying what its origin owes.
    pub(super) fn release(&self, surface: ModuleHostTableSurfaceHandle) {
        let Some(lent) = self.surfaces_by_handle_value.lock().remove(&surface.value) else {
            return;
        };
        self.pay_what_a_released_surface_owes(lent);
    }

    fn pay_what_a_released_surface_owes(&self, lent: SurfaceLentToNativeCode) {
        if lent.resolved_by_the_parent_for_a_conversion
            && let Ok(native_escalate_channel) = self.native_escalate_channel()
            && let Err(release_failure) =
                native_escalate_channel.request_from_parent(serde_json::json!({
                    "op": "release_handle",
                    "handle_id": lent.surface_id,
                }))
        {
            tracing::warn!(
                "the parent did not take the release of conversion surface {} ({release_failure}); \
                 it holds the import until this node stops",
                lent.surface_id
            );
        }
        if lent.origin == SurfaceLentToNativeCodeOrigin::AdoptedForeignSurface {
            self.unregister_an_adoption(&lent.surface_id);
        }
        drop(lent.claim_held_while_lent);
    }

    fn unregister_an_adoption(&self, surface_id: &str) {
        let Some(surface_share_client) = &self.surface_share_client else {
            return;
        };
        if let Err(release_failure) = surface_share_client.unregister_foreign_surface(surface_id) {
            tracing::warn!(
                "unregistering adopted surface {surface_id} failed ({release_failure}); the \
                 service's reference to the foreign surface stays until this node stops"
            );
        }
    }
}

impl Drop for SurfacesLentToNativeCode {
    /// Native code that never gave a surface back has it given back here, when
    /// the last count on the node host goes.
    fn drop(&mut self) {
        let still_lent: Vec<SurfaceLentToNativeCode> = self
            .surfaces_by_handle_value
            .lock()
            .drain()
            .map(|(_handle_value, lent)| lent)
            .collect();
        for lent in still_lent {
            self.pay_what_a_released_surface_owes(lent);
        }
    }
}

/// The pixel rows a module handed, read from its description.
fn four_byte_pixel_rows_handed_by_the_module(
    pixels: &ModuleHostTableHostMemoryPixels,
) -> Result<super::host_memory_pixel_rows::FourBytePixelRows<'_>, String> {
    // SAFETY: the SDK hands views live for the call.
    let (pixel_format_name, pixel_bytes) =
        unsafe { (pixels.pixel_format.as_str(), pixels.pixels.as_slice()) };
    let pixel_format_name = pixel_format_name
        .map_err(|not_utf8| format!("a pixel format name is UTF-8: {not_utf8}"))?;
    Ok(super::host_memory_pixel_rows::FourBytePixelRows {
        bytes: pixel_bytes,
        format: streamlib::sdk::rhi::PixelFormat::parse_wire_name(pixel_format_name)?,
        width: pixels.width,
        height: pixels.height,
        row_stride_bytes: pixels.row_stride_bytes,
    })
}

/// # Safety
/// The module lends `pixels_to_fill.pixels` mutably for the call, and no other
/// view of those bytes is live while the returned slice is, which lives no
/// longer than the call.
unsafe fn four_byte_pixel_memory_handed_by_the_module_to_fill<'lent>(
    pixels_to_fill: ModuleHostTableHostMemoryPixelsToFill,
) -> Result<(streamlib::sdk::rhi::PixelFormat, &'lent mut [u8]), String> {
    // SAFETY: the SDK hands a view live for the call.
    let format_name = unsafe { pixels_to_fill.pixel_format.as_str() }
        .map_err(|_| "the pixel format name is not UTF-8".to_string())?;
    let format = streamlib::sdk::rhi::PixelFormat::parse_wire_name(format_name)?;
    if pixels_to_fill.pixels.bytes.is_null() {
        return Err("no memory was handed to fill".to_string());
    }
    // SAFETY: the SDK lends `length` bytes at `bytes` mutably for the call,
    // and no other view of them is live while the verb runs.
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(pixels_to_fill.pixels.bytes, pixels_to_fill.pixels.length)
    };
    Ok((format, bytes))
}

fn color_axis_name(axis: &str, name: ModuleHostTableUtf8) -> Result<&str, String> {
    if name.length == 0 {
        return Ok("");
    }
    // SAFETY: the SDK hands views live for the call.
    unsafe { name.as_str() }.map_err(|not_utf8| format!("a {axis} name is UTF-8: {not_utf8}"))
}

/// The GPU pool slot frame a message's Image frame or GPU pool slot frame
/// descriptor names, refusing a message of any other kind by its kind.
fn gpu_pool_slot_frame_a_message_names(
    payload_descriptor: &DataChannelPayloadDescriptor,
) -> Result<GpuPoolSlotFrameDescriptorBody, String> {
    match DataChannelPayloadDescriptorKind::from_wire(payload_descriptor.kind) {
        Some(DataChannelPayloadDescriptorKind::ImageFrame) => {
            Ok(ImageFrameDescriptorBody::from_descriptor_body(&payload_descriptor.body).slot)
        }
        Some(DataChannelPayloadDescriptorKind::GpuPoolSlotFrame) => Ok(
            GpuPoolSlotFrameDescriptorBody::from_descriptor_body(&payload_descriptor.body),
        ),
        _ => Err(format!(
            "the message is described as kind {}, and only an Image frame or a GPU pool slot \
             frame names a pooled frame",
            payload_descriptor.kind
        )),
    }
}

/// The slot the parent's acquire answer names, as `{pool, slot, generation}`;
/// `None` for a pool with no claim table.
fn gpu_pool_slot_frame_an_acquire_answered(
    answer: &serde_json::Value,
) -> Result<Option<GpuPoolSlotFrameDescriptorBody>, String> {
    let Some(pooled_frame) = answer
        .get("gpu_pool_slot_frame")
        .filter(|pooled_frame| !pooled_frame.is_null())
    else {
        return Ok(None);
    };
    let field_text = |field: &str| {
        pooled_frame
            .get(field)
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("the parent's acquire named no {field} text: {pooled_frame}"))
    };
    let pool_wire_name = field_text("pool")?;
    let pool = streamlib_surface_client::gpu_pool_uuid_of_its_wire_name(pool_wire_name)
        .ok_or_else(|| {
            format!(
                "the parent's acquire named GPU pool {pool_wire_name:?}, which is not 32 hex digits"
            )
        })?;
    let generation_digits = field_text("generation")?;
    let generation = generation_digits.parse::<u64>().map_err(|_| {
        format!(
            "the parent's acquire named frame generation {generation_digits:?}, which is not a \
             decimal u64"
        )
    })?;
    let slot = pooled_frame
        .get("slot")
        .and_then(|slot| slot.as_u64())
        .and_then(|slot| u32::try_from(slot).ok())
        .ok_or_else(|| format!("the parent's acquire named no slot index: {pooled_frame}"))?;
    Ok(Some(GpuPoolSlotFrameDescriptorBody {
        pool,
        slot,
        generation,
        timeline_value: 0,
        image_layout: 0,
    }))
}

#[cfg(test)]
mod tests;
