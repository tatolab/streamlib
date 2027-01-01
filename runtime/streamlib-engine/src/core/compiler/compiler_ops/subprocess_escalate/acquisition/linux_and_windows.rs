// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use uuid::Uuid;

use super::super::handle_lifecycle::RegisteredHandle;
use super::new_exportable_timeline_edge;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::context::{
    GpuContextFullAccess, PooledTextureHandle, TextureCrossProcessImportability,
    TexturePoolDescriptor,
};
use crate::core::rhi::{
    TextureFormat, TextureShape, TextureUsages, texture_never_crosses_a_process,
    texture_usages_to_wire,
};
use crate::host_rhi::HostSurfaceStoreExt;
use crate::vulkan::rhi::HostVulkanTexture;

/// Allocate one texture and register it for a helper — with the
/// surface-share service and the parent's texture cache — answering the id it
/// is registered under and what holds it alive.
pub(super) fn allocate_registered_texture_for_helper(
    full: &GpuContextFullAccess,
    width: u32,
    height: u32,
    parsed_format: TextureFormat,
    parsed_usage: TextureUsages,
    mip_level_count: u32,
    shape: TextureShape,
) -> crate::core::error::Result<(String, RegisteredHandle)> {
    // The importability flavor is derived engine-side from the request —
    // there is no Python dial for it. Where the device exports DMA-BUF, a
    // flavor the request cannot take falls back to NotImportable so a later
    // import refuses by name instead of the acquire failing; where it does
    // not, nothing else can carry the texture across, so the acquire refuses.
    let importability = match full.host_vulkan_device_arc() {
        Ok(device) => {
            let device_capabilities = TextureExportCapabilitiesOfTheDevice {
                exports_dma_buf: device.supports_dma_buf_export(),
                #[cfg(target_os = "linux")]
                has_a_render_target_modifier_for_the_format: device
                    .has_render_target_modifier_for_texture_format(parsed_format),
                #[cfg(target_os = "windows")]
                has_a_render_target_modifier_for_the_format: false,
                has_the_opaque_handle_image_pool: device.opaque_handle_image_pool().is_some(),
                exports_the_request_as_an_opaque_handle_image:
                    HostVulkanTexture::device_exports_an_opaque_handle_image_of_format_and_usage(
                        &device,
                        parsed_format,
                        parsed_usage,
                    ),
            };
            #[cfg(all(test, target_os = "linux"))]
            let device_capabilities =
                the_export_capabilities_a_test_gives_the_device().unwrap_or(device_capabilities);
            let importability = derive_texture_cross_process_importability(
                parsed_format,
                parsed_usage,
                mip_level_count,
                shape,
                device_capabilities,
            );
            if importability == TextureCrossProcessImportability::NotImportable
                && !device_capabilities.exports_dma_buf
                && !parsed_usage.contains(TextureUsages::SHADING_RATE)
                && !texture_never_crosses_a_process(parsed_format, mip_level_count, shape)
            {
                return Err(crate::core::error::Error::NotSupported(format!(
                    "acquire_texture: {} exports no DMA-BUF and cannot export a {} texture with \
                     usage {} as OPAQUE_FD, so it cannot cross to a node interpreter",
                    device.name(),
                    parsed_format.wire_name(),
                    texture_usages_to_wire(parsed_usage).join(" | "),
                )));
            }
            importability
        }
        Err(_) => TextureCrossProcessImportability::NotImportable,
    };
    let desc = TexturePoolDescriptor::new(width, height, parsed_format)
        .with_usage(parsed_usage)
        .with_mip_level_count(mip_level_count)
        .with_shape(shape)
        .with_cross_process_importability(importability);
    let texture = full.host_inner().acquire_texture(&desc)?;
    let (handle_id, produce_done, consume_done) = assign_texture_handle_id(full, &texture)?;
    texture.note_a_surface_share_id_naming_its_pool_slot(&handle_id);
    // The parent answers its own binding resolutions from the texture cache —
    // without this entry it would re-import its own allocation through the
    // surface-share socket, a path that cannot rebuild every flavor and
    // re-interprets the ones it can. A texture crossing with a `produce_done`
    // timeline is registered with it, so every batch writing the texture
    // signals it.
    full.register_texture_with_completion_timeline(
        &handle_id,
        texture.texture_clone(),
        produce_done.clone(),
    );
    Ok((
        handle_id,
        RegisteredHandle::Texture {
            texture,
            produce_done,
            consume_done,
            never_checked_in_with_surface_share: false,
        },
    ))
}

/// Resolve the `handle_id` returned to the subprocess for a pooled texture.
///
/// Registers the texture's memory with the surface-share service under a fresh UUID so the
/// subprocess can `check_out` it.
///
/// Also allocates and registers a single-writer-per-edge
/// timeline pair (`produce_done` + `consume_done` per
/// the single-writer-per-edge timeline rule) where the device
/// exports a timeline semaphore; a device that exports none registers no
/// edge. The timelines are returned so the caller can stash them in the
/// [`EscalateHandleRegistry`](super::super::handle_lifecycle::EscalateHandleRegistry); the
/// host-side Arcs must outlive the registration.
pub(super) fn assign_texture_handle_id(
    full: &crate::core::context::GpuContextFullAccess,
    texture: &PooledTextureHandle,
) -> crate::core::error::Result<(
    String,
    Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
    Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
)> {
    let handle_id = Uuid::new_v4().to_string();
    // A depth texture never crosses: only the draw that attaches it reads it,
    // in this process, so there is no memory to export and nothing for a
    // helper to check out. A mip chain or a cube is the same: only this
    // process's kernels sample and fill it.
    let held = texture.texture();
    if held.never_crosses_a_process() {
        return Ok((handle_id, None, None));
    }
    if let Some(store) = full.surface_store() {
        let host_device = full.host_vulkan_device_arc()?;
        // Single-writer-per-edge timelines. Escalate-IPC consumers
        // (CPU-readback bridge today) handle sync via the
        // per-acquire response and don't drive these timelines,
        // but the surface-share IPC delivers both FDs to the
        // cdylib so future consumers riding the dual-timeline
        // contract see them.
        let (produce_done, consume_done) = timeline_edge_pair_where_the_device_exports_one(
            &host_device,
            "assign_texture_handle_id",
        )?
        .unzip();
        // UNDEFINED at registration: pooled textures sit in the
        // texture pool unowned until the first acquire. The host
        // adapter or escalate-IPC bridge transitions to its
        // workload-specific layout on first use; subsequent
        // releases publish the post-release layout via
        // `update_image_layout`.
        store.register_texture(
            &handle_id,
            texture.texture(),
            produce_done.as_deref(),
            consume_done.as_deref(),
            streamlib_consumer_rhi::VulkanLayout::UNDEFINED,
        )?;
        Ok((handle_id, produce_done, consume_done))
    } else {
        Ok((handle_id, None, None))
    }
}

/// Give `tensor`, a storage buffer another process imports, a completion
/// timeline every batch binding it signals, which crosses with it as its
/// `produce_done`, where the device exports a timeline semaphore. On a device
/// that exports none it carries none, and a batch writing it is waited on
/// before its reply instead.
pub(super) fn give_a_tensor_its_completion_timeline_where_the_device_exports_one(
    full: &GpuContextFullAccess,
    tensor: &crate::core::rhi::Buffer,
) -> crate::core::error::Result<()> {
    #[cfg(test)]
    if full
        .host_inner()
        .tensors_acquired_carry_no_completion_timeline_under_test()
    {
        return Ok(());
    }
    let host_device = full.host_vulkan_device_arc()?;
    if !host_device.supports_semaphore_export() {
        return Ok(());
    }
    let produce_done =
        new_exportable_timeline_edge(&host_device, "acquire_storage_buffer", "produce_done")?;
    tensor
        .host_inner()
        .carry_a_completion_timeline(Arc::new(SurfaceCompletionTimeline::over(produce_done)))
}

/// The `produce_done` / `consume_done` pair for one cross-process
/// registration, or `None` where the device exports no timeline semaphore —
/// the software device refuses an exportable one at creation, and crosses no
/// edge.
pub(super) fn timeline_edge_pair_where_the_device_exports_one(
    host_device: &crate::vulkan::rhi::HostVulkanDevice,
    caller: &str,
) -> crate::core::error::Result<
    Option<(
        Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
    )>,
> {
    if !host_device.supports_semaphore_export() {
        return Ok(None);
    }
    Ok(Some((
        new_exportable_timeline_edge(host_device, caller, "produce_done")?,
        new_exportable_timeline_edge(host_device, caller, "consume_done")?,
    )))
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    /// The export capabilities a test gives the device for the textures this
    /// thread allocates for a helper; `None` leaves the device's own.
    static EXPORT_CAPABILITIES_A_TEST_GIVES_THE_DEVICE:
        std::cell::Cell<Option<TextureExportCapabilitiesOfTheDevice>> =
        const { std::cell::Cell::new(None) };
}

/// The export capabilities a test gives the device on this thread, if any.
#[cfg(all(test, target_os = "linux"))]
fn the_export_capabilities_a_test_gives_the_device() -> Option<TextureExportCapabilitiesOfTheDevice>
{
    EXPORT_CAPABILITIES_A_TEST_GIVES_THE_DEVICE.with(std::cell::Cell::get)
}

/// Run `allocate` with the device offering no export to every texture this
/// thread allocates for a helper, whatever the device itself offers.
#[cfg(all(test, target_os = "linux"))]
pub(in super::super) fn with_the_device_exporting_nothing<Allocated>(
    allocate: impl FnOnce() -> Allocated,
) -> Allocated {
    with_the_device_offering(
        TextureExportCapabilitiesOfTheDevice::of_a_device_exporting_nothing(),
        allocate,
    )
}

/// Run `allocate` with the device offering `capabilities` to every texture
/// this thread allocates for a helper, whatever the device itself offers.
/// The thread's previous capabilities come back once `allocate` returns or
/// unwinds.
#[cfg(all(test, target_os = "linux"))]
fn with_the_device_offering<Allocated>(
    capabilities: TextureExportCapabilitiesOfTheDevice,
    allocate: impl FnOnce() -> Allocated,
) -> Allocated {
    let _restores_the_previous_capabilities = RestoresTheExportCapabilitiesOfferedBefore {
        before: EXPORT_CAPABILITIES_A_TEST_GIVES_THE_DEVICE
            .with(|given| given.replace(Some(capabilities))),
    };
    allocate()
}

/// The export capabilities this thread's device offered before a test gave
/// it others, which come back when this drops.
#[cfg(all(test, target_os = "linux"))]
struct RestoresTheExportCapabilitiesOfferedBefore {
    before: Option<TextureExportCapabilitiesOfTheDevice>,
}

#[cfg(all(test, target_os = "linux"))]
impl Drop for RestoresTheExportCapabilitiesOfferedBefore {
    fn drop(&mut self) {
        let before = self.before;
        EXPORT_CAPABILITIES_A_TEST_GIVES_THE_DEVICE.with(|given| given.set(before));
    }
}

/// What a device offers a texture that must cross to another process.
#[derive(Clone, Copy, Debug)]
pub(super) struct TextureExportCapabilitiesOfTheDevice {
    /// The device exports DMA-BUF — never so on the software device.
    pub(super) exports_dma_buf: bool,
    /// The render-target probe found an explicit DRM modifier for the
    /// requested format.
    pub(super) has_a_render_target_modifier_for_the_format: bool,
    /// The device built its OPAQUE_FD image pool.
    pub(super) has_the_opaque_handle_image_pool: bool,
    /// The device reports it can export an optimal image of the requested
    /// format and usage as OPAQUE_FD.
    pub(super) exports_the_request_as_an_opaque_handle_image: bool,
}

impl TextureExportCapabilitiesOfTheDevice {
    /// A device that exports no DMA-BUF and no OPAQUE_FD image.
    #[cfg(all(test, target_os = "linux"))]
    fn of_a_device_exporting_nothing() -> Self {
        Self {
            exports_dma_buf: false,
            has_a_render_target_modifier_for_the_format: false,
            has_the_opaque_handle_image_pool: false,
            exports_the_request_as_an_opaque_handle_image: false,
        }
    }

    fn allocates_the_request_as_an_opaque_handle_image(self) -> bool {
        self.has_the_opaque_handle_image_pool && self.exports_the_request_as_an_opaque_handle_image
    }
}

/// Which cross-process-importable allocation flavor an `acquire_texture`
/// request can take, derived from the request and the device alone — never
/// a Python dial.
///
/// OPAQUE_FD is offered only for a request the device reports exportable
/// that way. Where the device exports no DMA-BUF, it is the one flavor that
/// crosses a process, and every such single-plane request takes it. Where
/// it does, a render-attachment request of 8-bit color takes the
/// explicit-modifier DMA-BUF flavor where EGL offers a render-target
/// modifier for its format, and OPAQUE_FD otherwise; any other request
/// takes OPAQUE_FD only for the CUDA-mappable formats within its fixed
/// usage set. Only single-plane formats cross either way — a
/// multi-plane registration ships one fd against N plane offsets, which
/// every consumer import rejects. A depth texture never crosses: only the
/// draw that attaches it reads it, and a mip chain or a cube never crosses:
/// only the parent's kernels sample and fill it. Nor does a texture of shading
/// rates, which only the parent's draws read. Everything else keeps the
/// non-importable allocation, which the acquisition refuses where DMA-BUF is
/// absent and a later cross-process import refuses by naming the flavor
/// elsewhere.
pub(super) fn derive_texture_cross_process_importability(
    format: TextureFormat,
    usage: TextureUsages,
    mip_level_count: u32,
    shape: TextureShape,
    device: TextureExportCapabilitiesOfTheDevice,
) -> TextureCrossProcessImportability {
    if usage.contains(TextureUsages::SHADING_RATE)
        || texture_never_crosses_a_process(format, mip_level_count, shape)
    {
        return TextureCrossProcessImportability::NotImportable;
    }
    let format_is_single_plane = format.plane_count() == 1;
    if !device.exports_dma_buf {
        return if device.allocates_the_request_as_an_opaque_handle_image() && format_is_single_plane
        {
            TextureCrossProcessImportability::OpaqueHandle
        } else {
            TextureCrossProcessImportability::NotImportable
        };
    }
    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
        return if !format_is_single_plane {
            TextureCrossProcessImportability::NotImportable
        } else if device.has_a_render_target_modifier_for_the_format
            && format.is_8_bit_per_channel()
        {
            TextureCrossProcessImportability::RenderTargetDmaBuf
        } else if device.allocates_the_request_as_an_opaque_handle_image() {
            // CUDA and a Python node map OPAQUE_FD, so a picture that is not
            // 8-bit color crosses that way even where EGL offers a modifier
            // for it; only a viewer's display is handed a DMA-BUF copy.
            TextureCrossProcessImportability::OpaqueHandle
        } else {
            TextureCrossProcessImportability::NotImportable
        };
    }
    if format.is_cuda_mappable()
        && device.allocates_the_request_as_an_opaque_handle_image()
        && TextureUsages::EVERY_USAGE_A_CUDA_MAPPED_IMAGE_CARRIES.contains(usage)
    {
        return TextureCrossProcessImportability::OpaqueHandle;
    }
    TextureCrossProcessImportability::NotImportable
}
