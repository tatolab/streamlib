// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pixel buffers, pooled textures, tensor storage buffers and render-target
//! images a helper process acquires, each held until the helper releases it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod linux_and_windows;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod tests;
#[cfg(target_os = "windows")]
mod windows;

use std::sync::Arc;

#[cfg(target_os = "linux")]
pub(super) use linux::handle_acquire_image;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use linux_and_windows::allocate_registered_texture_for_helper;
#[cfg(all(test, target_os = "linux"))]
pub(super) use linux_and_windows::with_the_device_exporting_nothing;
#[cfg(target_os = "macos")]
use macos::allocate_registered_texture_for_helper;
#[cfg(target_os = "macos")]
pub(super) use macos::handle_acquire_image;
#[cfg(target_os = "windows")]
pub(super) use windows::handle_acquire_image;

use super::handle_lifecycle::{
    EscalateHandleRegistry, NodeOutputFrameHandOff, NodeOutputFramePublished,
    NodeOutputFreshSlotHandOff, NodeOutputSlotDescriptor, NodeOutputTextureDescriptor,
    RegisteredHandle, ReleasedNodeOutputPoolSlot, release_node_output_pool_slot,
    release_node_output_pool_slot_freed_as_soon_as_unheld,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquirePixelBuffer, EscalateRequestAcquireStorageBuffer,
    EscalateRequestAcquireTexture, EscalateRequestAcquireTextureShape,
    EscalateRequestNodeOutputPool,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseGpuPoolSlotFrame, EscalateResponseOk,
};
use crate::core::context::{GpuContextLimitedAccess, OneOffAcquisitionShape};
use crate::core::context::{TextureCrossProcessImportability, TexturePoolDescriptor};
use crate::core::rhi::{
    PixelBuffer, PixelFormat, TensorStorageBufferLayout, TextureFormat, TextureShape,
    TextureUsages, texture_usages_to_wire,
};

/// Acquire a pixel buffer on behalf of a helper process, holding it in
/// `registry` until the helper releases it; counted against the node's
/// one-off acquisitions of its shape.
pub(super) fn handle_acquire_pixel_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestAcquirePixelBuffer,
) -> EscalateResponse {
    let EscalateRequestAcquirePixelBuffer {
        request_id: _,
        width,
        height,
        format,
    } = request;
    match PixelFormat::parse_wire_name(&format) {
        Ok(parsed) => {
            let acquired = registry.acquire_a_one_off_for_the_helper_counted_under_its_shape(
                sandbox,
                OneOffAcquisitionShape::PixelBuffer {
                    width,
                    height,
                    format: parsed,
                },
                |full| {
                    let (published_frame_id, buffer) = full
                        .host_inner()
                        .acquire_pixel_buffer(width, height, parsed)?;
                    let handle_id = assign_buffer_handle_id(full, &published_frame_id, &buffer)?;
                    Ok((handle_id, RegisteredHandle::PixelBuffer(buffer)))
                },
            );
            match acquired {
                Ok(handle_id) => EscalateResponse::Ok(EscalateResponseOk {
                    request_id: rid,
                    handle_id,
                    width: Some(width),
                    height: Some(height),
                    format: Some(parsed.wire_name().to_string()),
                    ..Default::default()
                }),
                Err(e) => EscalateResponse::Err(EscalateResponseErr {
                    request_id: rid,
                    message: format!("acquire_pixel_buffer failed: {e}"),
                }),
            }
        }
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: e,
        }),
    }
}

/// Hand the helper running in the process `process_id_of_the_helper` the
/// texture `request` describes, which only that process's own renderer may draw
/// into; refused where no process is recorded for the helper.
pub(super) fn handle_acquire_texture(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    process_id_of_the_helper: Option<u32>,
    rid: String,
    request: EscalateRequestAcquireTexture,
) -> EscalateResponse {
    let EscalateRequestAcquireTexture {
        request_id: _,
        width,
        height,
        format,
        mip_level_count,
        depth,
        node_output_pool,
        copied_into_by_a_frame_program,
        stays_in_the_node,
        texture_shape,
        usage,
    } = request;
    let published = match node_output_pool {
        Some(_) => PublishedThroughAPool::Published,
        None => PublishedThroughAPool::NeverPublished,
    };
    let (parsed_format, parsed_usage) =
        match texture_format_and_usage_of_the_wire(&format, &usage, published) {
            Ok(parsed) => parsed,
            Err(message) => {
                return EscalateResponse::Err(EscalateResponseErr {
                    request_id: rid,
                    message,
                });
            }
        };
    let shape = match texture_shape_named_by(texture_shape, depth) {
        Ok(shape) => shape,
        Err(message) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message,
            });
        }
    };
    let mip_level_count = match refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
        mip_level_count,
        shape,
        node_output_pool.is_some(),
    ) {
        Ok(mip_level_count) => mip_level_count,
        Err(message) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message,
            });
        }
    };
    let kept_in_the_engine =
        mip_level_count > 1 || !shape.is_flat() || parsed_format.is_block_compressed();
    if copied_into_by_a_frame_program && (node_output_pool.is_some() || kept_in_the_engine) {
        return EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: "acquire_texture: a texture a frame program copies into is a flat texture \
                      of one level, from no node output pool"
                .to_string(),
        });
    }
    if stays_in_the_node && node_output_pool.is_some() {
        return EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: "acquire_texture: a texture that stays in the node is never published, so \
                      it comes from no node output pool"
                .to_string(),
        });
    }
    let Some(helper_process_id) = process_id_of_the_helper else {
        return EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: "acquire_texture: the engine recorded no process for the helper asking, so \
                      it could not tell whose renderer may draw into the texture"
                .to_string(),
        });
    };
    let acquired = match node_output_pool {
        None => registry
            .acquire_a_one_off_for_the_helper_counted_under_its_shape(
                sandbox,
                if copied_into_by_a_frame_program {
                    OneOffAcquisitionShape::TextureAFrameProgramCopiesInto {
                        width,
                        height,
                        format: parsed_format,
                        usage: parsed_usage,
                    }
                } else if kept_in_the_engine {
                    OneOffAcquisitionShape::TextureKeptInTheEngine {
                        width,
                        height,
                        format: parsed_format,
                        mip_level_count,
                        shape,
                    }
                } else {
                    OneOffAcquisitionShape::Texture {
                        width,
                        height,
                        format: parsed_format,
                        usage: parsed_usage,
                    }
                },
                |full| {
                    // On macOS the node's CPU reads and writes the texture
                    // through the IOSurface it is allocated over.
                    #[cfg(target_os = "linux")]
                    if stays_in_the_node && !kept_in_the_engine {
                        return allocate_a_flat_texture_no_other_process_imports(
                            full,
                            width,
                            height,
                            parsed_format,
                            parsed_usage,
                        );
                    }
                    allocate_registered_texture_for_helper(
                        full,
                        width,
                        height,
                        parsed_format,
                        parsed_usage,
                        mip_level_count,
                        shape,
                    )
                },
            )
            .map(NodeOutputFramePublished::of_a_one_off),
        Some(node_output_pool) => hand_off_node_output_frame(
            sandbox,
            registry,
            node_output_pool,
            &NodeOutputSlotDescriptor::Texture(NodeOutputTextureDescriptor {
                width,
                height,
                format: parsed_format,
                usage: parsed_usage,
            }),
        ),
    };
    if let Ok(published) = &acquired {
        note_the_helper_may_signal_the_texture(
            sandbox,
            helper_process_id,
            &published.published_frame_id,
        );
    }
    match acquired {
        Ok(NodeOutputFramePublished {
            published_frame_id: handle_id,
            gpu_pool_slot_frame,
        }) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id,
            gpu_pool_slot_frame: gpu_pool_slot_frame
                .map(EscalateResponseGpuPoolSlotFrame::of_the_body),
            width: Some(width),
            height: Some(height),
            format: Some(parsed_format.wire_name().to_string()),
            usage: Some(texture_usages_to_wire(parsed_usage)),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("acquire_texture failed: {e}"),
        }),
    }
}

/// Note that the helper running in the process `helper_process_id` may signal
/// the completion timeline of the texture registered under `surface_id`
/// itself: a renderer in its process draws into a texture it acquired. A frame
/// program exporting that slot of its pool later takes the slot's completion
/// value as it is submitted, reserving none.
fn note_the_helper_may_signal_the_texture(
    sandbox: &GpuContextLimitedAccess,
    helper_process_id: u32,
    surface_id: &str,
) {
    if let Some(registration) = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(surface_id)
        && let Some(completion_timeline) = registration.completion_timeline()
    {
        completion_timeline.note_the_helper_process_may_signal_it(helper_process_id);
    }
}

pub(super) fn handle_acquire_storage_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestAcquireStorageBuffer,
) -> EscalateResponse {
    let EscalateRequestAcquireStorageBuffer {
        request_id: _,
        shape,
        dtype,
        node_output_pool,
    } = request;
    let tensor_layout = match TensorStorageBufferLayout::from_wire(shape, &dtype) {
        Ok(tensor_layout) => tensor_layout,
        Err(refusal) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("acquire_storage_buffer refused: {refusal}"),
            });
        }
    };
    let acquired = match node_output_pool {
        None => registry
            .acquire_a_one_off_for_the_helper_counted_under_its_shape(
                sandbox,
                OneOffAcquisitionShape::StorageBuffer {
                    tensor_layout: tensor_layout.clone(),
                },
                |full| allocate_registered_storage_buffer_for_helper(full, &tensor_layout),
            )
            .map(NodeOutputFramePublished::of_a_one_off),
        Some(node_output_pool) => hand_off_node_output_frame(
            sandbox,
            registry,
            node_output_pool,
            &NodeOutputSlotDescriptor::StorageBuffer(tensor_layout.clone()),
        ),
    };
    match acquired {
        Ok(NodeOutputFramePublished {
            published_frame_id: handle_id,
            gpu_pool_slot_frame,
        }) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id,
            gpu_pool_slot_frame: gpu_pool_slot_frame
                .map(EscalateResponseGpuPoolSlotFrame::of_the_body),
            shape: Some(tensor_layout.shape().to_vec()),
            dtype: Some(tensor_layout.element_type().wire_name().to_string()),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("acquire_storage_buffer failed: {e}"),
        }),
    }
}

/// Allocate one tensor storage buffer that crosses to a helper and register it
/// — with the surface-share service as a `storage_buffer` surface and in the
/// parent-wide buffer map with its tensor layout — answering the id it is
/// registered under and what holds it alive. On Linux it carries a completion
/// timeline where the device exports one, which crosses with it.
fn allocate_registered_storage_buffer_for_helper(
    full: &crate::core::context::GpuContextFullAccess,
    tensor_layout: &TensorStorageBufferLayout,
) -> crate::core::error::Result<(String, RegisteredHandle)> {
    use crate::host_rhi::HostSurfaceStoreExt as _;

    let host = full.host_inner();
    let buffer = host.acquire_storage_buffer_of_flavor(
        tensor_layout,
        crate::core::context::StorageBufferAllocationFlavor::CrossesToAHelperProcess,
    )?;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    linux_and_windows::give_a_tensor_its_completion_timeline_where_the_device_exports_one(
        full, &buffer,
    )?;
    let handle_id = uuid::Uuid::new_v4().to_string();
    if let Some(store) = full.surface_store() {
        store.register_storage_buffer(&handle_id, &buffer, tensor_layout)?;
    }
    host.register_tensor_buffer_in_the_parent_wide_map(
        &handle_id,
        buffer.clone(),
        tensor_layout.clone(),
    );
    Ok((handle_id, RegisteredHandle::Buffer { buffer }))
}

/// Allocate and register one fresh slot of the kind `descriptor` names. It
/// submits no GPU work: a slot starts in no layout, for its first writer.
fn allocate_registered_node_output_slot(
    full: &crate::core::context::GpuContextFullAccess,
    descriptor: &NodeOutputSlotDescriptor,
) -> crate::core::error::Result<(String, RegisteredHandle)> {
    match descriptor {
        NodeOutputSlotDescriptor::Texture(texture_descriptor) => {
            allocate_registered_texture_for_helper(
                full,
                texture_descriptor.width,
                texture_descriptor.height,
                texture_descriptor.format,
                texture_descriptor.usage,
                // A node output pool refuses a chain and a cube, so its slots
                // are flat images of one level.
                1,
                TextureShape::Flat,
            )
        }
        NodeOutputSlotDescriptor::StorageBuffer(tensor_layout) => {
            allocate_registered_storage_buffer_for_helper(full, tensor_layout)
        }
    }
}

/// Allocate one flat texture of one level for a helper that no other process
/// imports, as one only its pass lists name or one its node never publishes:
/// device-local memory with no export, whatever the device
/// exports, no timeline pair and no surface-share entry. Registered in the
/// parent's texture cache, which resolves the lists' passes, under the id it
/// answers, as a texture no other process imports, so a list writing it is
/// answered at its submit as far as this texture goes.
pub(super) fn allocate_a_flat_texture_no_other_process_imports(
    full: &crate::core::context::GpuContextFullAccess,
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> crate::core::error::Result<(String, RegisteredHandle)> {
    let (handle_id, texture) =
        register_a_flat_texture_no_other_process_imports(full, width, height, format, usage)?;
    Ok((
        handle_id,
        RegisteredHandle::texture_no_other_process_reads(texture),
    ))
}

/// Hold a transient's texture for one more transient of a node already
/// holding those under `held_by_the_node`: one another node of the project
/// holds, or one allocated as
/// [`allocate_a_flat_texture_no_other_process_imports`] allocates it.
pub(super) fn hold_a_transient_texture_of_the_project(
    full: &crate::core::context::GpuContextFullAccess,
    held_by_the_node: &[String],
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> crate::core::error::Result<(String, RegisteredHandle)> {
    let shape = crate::core::context::OneOffAcquisitionShape::Texture {
        width,
        height,
        format,
        usage,
    };
    let handle_id = full.host_inner().transient_textures().hold_one_for_a_node(
        &shape,
        held_by_the_node,
        || register_a_flat_texture_no_other_process_imports(full, width, height, format, usage),
    )?;
    let held = RegisteredHandle::TransientOfTheProject {
        handle_id: handle_id.clone(),
    };
    Ok((handle_id, held))
}

/// Acquire a flat texture of one level no other process imports and register
/// it in the parent's texture cache, answering the id it is registered under.
fn register_a_flat_texture_no_other_process_imports(
    full: &crate::core::context::GpuContextFullAccess,
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> crate::core::error::Result<(String, crate::core::context::PooledTextureHandle)> {
    let texture = full.host_inner().acquire_texture(
        &TexturePoolDescriptor::new(width, height, format)
            .with_usage(usage)
            .with_cross_process_importability(
                TextureCrossProcessImportability::StaysInTheAllocatingProcess,
            ),
    )?;
    let handle_id = uuid::Uuid::new_v4().to_string();
    full.host_inner()
        .register_texture_staying_in_the_allocating_process(&handle_id, texture.texture_clone());
    Ok((handle_id, texture))
}

/// Free the slots a node output pool's descriptor change retired now: the
/// shared pools free an unheld entry only on a later acquire or release,
/// which a pool reusing its own slots never makes.
fn free_the_slots_a_descriptor_change_retired(
    sandbox: &GpuContextLimitedAccess,
    retired_slots: Vec<ReleasedNodeOutputPoolSlot>,
) {
    let mut a_shared_pool_entry_was_retired = false;
    for retired_slot in retired_slots {
        a_shared_pool_entry_was_retired |=
            retired_slot.registered_handle.is_drawn_from_a_shared_pool();
        release_node_output_pool_slot_freed_as_soon_as_unheld(sandbox, retired_slot);
    }
    if a_shared_pool_entry_was_retired {
        let destroyed = sandbox
            .host_inner()
            .free_every_unheld_shared_pool_entry_due_to_be_freed_waiting_for_its_gpu_work();
        tracing::debug!(
            destroyed_texture_pool_slot_count = destroyed.texture_pool_slots,
            destroyed_pixel_buffer_pool_slot_count = destroyed.pixel_buffer_pool_slots,
            "freed the slots a node output pool's descriptor change retired"
        );
    }
}

/// The next frame of the node output pool `pool_key` names, for a slot of
/// `descriptor`: one a consumer still holds is never rehanded, a descriptor
/// change replaces the pool's slots, and a fresh slot is allocated, inside the
/// escalate, only when no slot is free to reuse. A slot only a batch answered
/// at its submit held, whose submission has completed, is free. Refused with
/// [`crate::core::Error::EverySlotInTheNodeOutputPoolIsInUse`] when every slot
/// the pool may grow to is held.
pub(super) fn hand_off_node_output_frame(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    EscalateRequestNodeOutputPool {
        pool_key,
        rotation_depth,
    }: EscalateRequestNodeOutputPool,
    descriptor: &NodeOutputSlotDescriptor,
) -> crate::core::error::Result<NodeOutputFramePublished> {
    let host = sandbox.host_inner();
    host.let_go_of_pass_list_holds_whose_submission_completed();
    host.slots_outliving_their_producers()
        .release_each_slot_nobody_holds(sandbox);
    let (handed_off, slots_a_descriptor_change_released) = registry
        .node_output_pools()
        .hand_off_a_reusable_frame(host, &pool_key, rotation_depth as usize, descriptor);
    free_the_slots_a_descriptor_change_retired(sandbox, slots_a_descriptor_change_released);
    if let NodeOutputFrameHandOff::Published(published) = handed_off? {
        return Ok(published);
    }
    let (pool_slot_key, registered_handle) =
        sandbox.escalate_to_allocate_with_no_gpu_work(|full| {
            allocate_registered_node_output_slot(full, descriptor)
        })?;
    let fresh_slot_handed_off = registry.node_output_pools().hand_off_a_fresh_slot(
        host,
        &pool_key,
        descriptor,
        pool_slot_key,
        registered_handle,
    );
    match fresh_slot_handed_off {
        NodeOutputFreshSlotHandOff::Published(published) => Ok(published),
        NodeOutputFreshSlotHandOff::Refused {
            refusal,
            slot_owed_its_release,
        } => {
            release_node_output_pool_slot(sandbox, slot_owed_its_release);
            Err(refusal)
        }
    }
}

/// Resolve the `handle_id` returned to the subprocess for a pixel buffer.
///
/// On Linux, the buffer is checked in with the surface-share service so the polyglot
/// subprocess shim can later `check_out` the DMA-BUF FD; the surface-share service-assigned
/// `surface_id` becomes the handle_id. On other platforms the published frame
/// id stays as-is: a macOS pool slot is already registered with the
/// surface-share service under its slot key, so the frame id resolves there.
#[allow(
    unused_variables,
    reason = "only the Linux build reads the context and the buffer"
)]
pub(super) fn assign_buffer_handle_id(
    full: &crate::core::context::GpuContextFullAccess,
    published_frame_id: &crate::core::rhi::PublishedPixelBufferFrameId,
    buffer: &PixelBuffer,
) -> crate::core::error::Result<String> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        if let Some(store) = full.surface_store() {
            return store.check_in(buffer);
        }
    }
    Ok(published_frame_id.to_string())
}

/// A fresh exportable timeline for one edge of a cross-process pair, on the
/// host device; `caller` and `edge` name it in a refusal.
pub(super) fn new_exportable_timeline_edge(
    host_device: &crate::vulkan::rhi::HostVulkanDevice,
    caller: &str,
    edge: &str,
) -> crate::core::error::Result<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>> {
    crate::vulkan::rhi::HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .map(Arc::new)
        .map_err(|e| {
            crate::core::error::Error::GpuError(format!("{caller}: new_exportable ({edge}): {e}"))
        })
}

/// Parse a wire-format texture format string into a [`TextureFormat`].
///
/// Lowercase snake-case matches the variant name. A separate vocabulary
/// from [`PixelFormat::parse_wire_name`] — pixel formats include
/// video-specific YUV variants that textures don't expose, and texture
/// formats include float variants that pixel buffers don't.
pub(super) fn parse_texture_format(s: &str) -> std::result::Result<TextureFormat, String> {
    let normalized = s.trim().to_ascii_lowercase();
    TextureFormat::from_wire_name(&normalized)
        .ok_or_else(|| format!("unknown texture format '{normalized}'"))
}

/// Whether a texture is published downstream through a node output pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PublishedThroughAPool {
    /// A frame of a node output pool, published downstream.
    Published,
    /// Held by the node, or by the engine for its pass lists, and never
    /// published.
    NeverPublished,
}

/// The format and usage the wire names a texture by, parsed, refused as
/// [`parse_texture_format`], [`parse_texture_usages`] and
/// [`refuse_a_depth_mismatch`] refuse them.
pub(super) fn texture_format_and_usage_of_the_wire(
    format: &str,
    usage: &[String],
    published: PublishedThroughAPool,
) -> std::result::Result<(TextureFormat, TextureUsages), String> {
    let format = parse_texture_format(format)?;
    let usage = parse_texture_usages(usage)?;
    refuse_a_depth_mismatch(format, usage, published)?;
    if format.is_block_compressed() && published == PublishedThroughAPool::Published {
        return Err(format!(
            "a {} texture is block-compressed: it stays in the parent, where kernels sample it, \
             and is never published, so it comes from acquire_texture, not a node output pool",
            format.wire_name()
        ));
    }
    if usage.contains(TextureUsages::SHADING_RATE)
        && (format != TextureFormat::R8Unorm || published == PublishedThroughAPool::Published)
    {
        return Err(format!(
            "a texture of shading rates is {} and never published, and a {} texture was asked for; \
             acquire it from acquire_texture, or as a pass list's transient",
            TextureFormat::R8Unorm.wire_name(),
            format.wire_name()
        ));
    }
    Ok((format, usage))
}

/// Refuses a texture whose format and usage disagree about depth, or a depth
/// texture asked of a node output pool.
///
/// A depth texture is one pass's own attachment: it is drawn into, never
/// sampled, written as a storage image or used as a color target, and never
/// published downstream. A color format cannot be a depth attachment.
pub(super) fn refuse_a_depth_mismatch(
    format: TextureFormat,
    usage: TextureUsages,
    published: PublishedThroughAPool,
) -> std::result::Result<(), String> {
    if !format.is_depth() {
        if usage.contains(TextureUsages::DEPTH_ATTACHMENT) {
            return Err(format!(
                "a {} texture cannot be a depth attachment; acquire a {} texture for the \
                 pass's depth",
                format.wire_name(),
                TextureFormat::Depth32Float.wire_name()
            ));
        }
        return Ok(());
    }
    if published == PublishedThroughAPool::Published {
        return Err(format!(
            "a {} texture is one pass's own depth attachment and is never published, so it \
             comes from acquire_texture, not a node output pool",
            format.wire_name()
        ));
    }
    if !usage.contains(TextureUsages::DEPTH_ATTACHMENT)
        || !TextureUsages::EVERY_USAGE_A_DEPTH_TEXTURE_MAY_CARRY.contains(usage)
    {
        return Err(format!(
            "a {} texture takes depth_attachment and nothing else; usage {} asks for \
             something a depth texture cannot be",
            format.wire_name(),
            texture_usages_to_wire(usage).join(" | ")
        ));
    }
    Ok(())
}

/// The mip level count an `acquire_texture` asks for, 1 when it names none;
/// refuses none at all, and a chain or a cube asked of a node output pool.
///
/// A chain or a cube is sampled and filled only by the parent's kernels, so
/// it is never published downstream and comes from `acquire_texture` alone.
/// Whether the extent and format can carry the count and shape is the
/// texture's own refusal, raised where it is created.
/// The shape an acquire's `texture_shape` and `depth` name: flat when it names
/// neither, refused when a volume names no depth or another shape names one.
pub(super) fn texture_shape_named_by(
    texture_shape: Option<EscalateRequestAcquireTextureShape>,
    depth: Option<u32>,
) -> std::result::Result<TextureShape, String> {
    match (texture_shape, depth) {
        (None | Some(EscalateRequestAcquireTextureShape::Flat), None) => Ok(TextureShape::Flat),
        (Some(EscalateRequestAcquireTextureShape::Cube), None) => Ok(TextureShape::Cube),
        (Some(EscalateRequestAcquireTextureShape::Volume), Some(depth)) => {
            Ok(TextureShape::Volume { depth })
        }
        (Some(EscalateRequestAcquireTextureShape::Volume), None) => {
            Err("a volume texture names its depth, how many slices it has".to_string())
        }
        (_, Some(depth)) => Err(format!(
            "depth {depth} names a volume's slices, and this texture is no volume; ask for \
             texture_shape volume"
        )),
    }
}

pub(super) fn refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
    mip_level_count: Option<u32>,
    shape: TextureShape,
    from_a_node_output_pool: bool,
) -> std::result::Result<u32, String> {
    let mip_level_count = mip_level_count.unwrap_or(1);
    if mip_level_count == 0 {
        return Err(
            "mip_level_count is 0; a texture has at least one level, its full-size image"
                .to_string(),
        );
    }
    if mip_level_count > 1 && from_a_node_output_pool {
        return Err(format!(
            "a texture with {mip_level_count} mip levels stays in the parent, where kernels \
             sample it, and is never published, so it comes from acquire_texture, not a node \
             output pool"
        ));
    }
    if !shape.is_flat() && from_a_node_output_pool {
        return Err(
            "a cube or volume texture stays in the parent, where kernels render into its faces \
             or slices and sample it, and is never published, so it comes from acquire_texture, \
             not a node output pool"
                .to_string(),
        );
    }
    Ok(mip_level_count)
}

/// Parse an array of usage tokens into a combined [`TextureUsages`] bitmask,
/// with both copy bits implied.
///
/// An empty list is rejected — a texture must have at least one usage or the
/// RHI can't create it. Unknown tokens surface as an error so typos fail
/// loudly on the wire rather than silently dropping flags.
///
/// `COPY_SRC | COPY_DST` ride every request because the CPU doors copy both
/// ways over a texture's export staging, so an author who acquired a texture
/// to fill it would otherwise be refused about a transfer flag rather than a
/// real constraint.
pub(super) fn parse_texture_usages(
    tokens: &[String],
) -> std::result::Result<TextureUsages, String> {
    if tokens.is_empty() {
        return Err("texture usage list must not be empty".to_string());
    }
    let mut out = TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
    for token in tokens {
        let normalized = token.trim().to_ascii_lowercase();
        let flag = match normalized.as_str() {
            "copy_src" => TextureUsages::COPY_SRC,
            "copy_dst" => TextureUsages::COPY_DST,
            "texture_binding" => TextureUsages::TEXTURE_BINDING,
            "storage_binding" => TextureUsages::STORAGE_BINDING,
            "render_attachment" => TextureUsages::RENDER_ATTACHMENT,
            "depth_attachment" => TextureUsages::DEPTH_ATTACHMENT,
            "shading_rate" => TextureUsages::SHADING_RATE,
            other => return Err(format!("unknown texture usage '{other}'")),
        };
        out |= flag;
    }
    Ok(out)
}
