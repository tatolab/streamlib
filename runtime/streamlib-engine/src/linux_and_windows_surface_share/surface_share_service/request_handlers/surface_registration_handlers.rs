// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Registering, checking in, updating the layout of, and unregistering a surface.

use super::*;
#[cfg(target_os = "windows")]
use crate::linux_and_windows_surface_share::surface_share_service::a_produce_done_handle_that_only_waits::a_produce_done_handle_that_only_waits;

pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_register(
    state: &SurfaceShareState,
    request: &serde_json::Value,
    mut received_handles: Vec<OwnedSurfaceShareHandle>,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    let surface_id = match request.get("surface_id").and_then(|v| v.as_str()) {
        Some(id) => id,
        None => {
            return (
                serde_json::json!({"error": "missing surface_id"}),
                Vec::new(),
            );
        }
    };

    // Registrations are per-slot; the `#<generation>` suffix belongs to the
    // published frame ids minted *over* a slot. Accepting one here would
    // fork the table's key grammar and let a registration collide with a
    // frame id's slot key.
    if crate::core::rhi::PublishedPixelBufferFrameId::parse(surface_id).is_some() {
        return (
            serde_json::json!({"error": format!(
                "surface id '{surface_id}' ends in the reserved #<generation> suffix; \
                 register the pool slot and let acquisition publish the frame ids"
            )}),
            Vec::new(),
        );
    }

    let runtime_id = requested_runtime_id(request);

    // The timelines trail the planes, `produce_done` before `consume_done`, each stated by a flag.
    // An edge's one writer is the process that signals it.
    let states = |edge: &str| request.get(edge).and_then(|v| v.as_bool()).unwrap_or(false);
    let has_produce_done = states("has_produce_done_fd");
    let has_consume_done = states("has_consume_done_fd");
    let consume_done_handle = has_consume_done.then(|| received_handles.pop()).flatten();
    let produce_done_handle = has_produce_done.then(|| received_handles.pop()).flatten();
    #[cfg(target_os = "windows")]
    let produce_done_handle = match produce_done_handle
        .as_ref()
        .map(a_produce_done_handle_that_only_waits)
        .transpose()
    {
        Ok(it_only_waits) => it_only_waits,
        Err(refusal) => {
            return (
                serde_json::json!({"error": format!(
                    "the produce_done handle of surface {surface_id:?} cannot be opened for the \
                     surface's readers: {refusal}"
                )}),
                Vec::new(),
            );
        }
    };
    let plane_handles = received_handles;
    if let Some(refusal) = refusal_of_a_count_of_planes(plane_handles.len()) {
        return (refusal, Vec::new());
    }

    let (plane_sizes, plane_offsets, plane_strides) =
        match parse_plane_arrays(request, plane_handles.len()) {
            Some(arrays) => arrays,
            None => {
                return (
                    serde_json::json!({
                        "error": "plane_sizes/plane_offsets/plane_strides length mismatch"
                    }),
                    Vec::new(),
                );
            }
        };
    let drm_format_modifier = request
        .get("drm_format_modifier")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let width = request.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = request.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let format = request
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let resource_type = request
        .get("resource_type")
        .and_then(|v| v.as_str())
        .unwrap_or("pixel_buffer");
    let handle_type = request
        .get("handle_type")
        .and_then(|v| v.as_str())
        .unwrap_or("dma_buf");
    // Producer's declared layout (i32 per `VkImageLayout`). Absent or
    // unparseable defaults to `VK_IMAGE_LAYOUT_UNDEFINED` (0) — the
    // back-compat behavior for clients that haven't been updated to
    // publish layout state through the surface-share wire format.
    let current_image_layout = request
        .get("current_image_layout")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32)
        .unwrap_or(0);
    // OPAQUE_FD VkImage carries the full VkImageCreateInfo shape so a
    // CUDA-importable consumer can rebuild a matching VkImage; every
    // field absent-defaults to the OPAQUE_FD constructor's hardcoded
    // shape so legacy callers see no behavior change.
    let vk_image = parse_vk_image_create_info_fields(request);
    let RawHandleExportContractFields {
        vk_memory_type_index,
        exporting_device_uuid,
    } = parse_raw_handle_export_contract_fields(request);
    let tensor_layout = match tensor_layout_of_a_storage_buffer_registration(request) {
        Ok(tensor_layout) => tensor_layout,
        Err(refusal) => return (serde_json::json!({"error": refusal}), Vec::new()),
    };
    let pixel_planes_within_one_allocation =
        match pixel_planes_of_a_pixel_buffer_registration(request, &plane_sizes) {
            Ok(pixel_planes_within_one_allocation) => pixel_planes_within_one_allocation,
            Err(refusal) => return (serde_json::json!({"error": refusal}), Vec::new()),
        };

    let plane_count = plane_handles.len();
    match state.register_surface(SurfaceRegistration {
        surface_id,
        runtime_id,
        plane_handles,
        plane_sizes,
        plane_offsets,
        plane_strides,
        width,
        height,
        format,
        resource_type,
        handle_type,
        drm_format_modifier,
        produce_done_handle,
        consume_done_handle,
        current_image_layout,
        vk_image_type: vk_image.vk_image_type,
        vk_image_mip_levels: vk_image.vk_image_mip_levels,
        vk_image_array_layers: vk_image.vk_image_array_layers,
        vk_image_samples: vk_image.vk_image_samples,
        vk_image_tiling: vk_image.vk_image_tiling,
        vk_image_usage: vk_image.vk_image_usage,
        vk_image_allocation_size: vk_image.vk_image_allocation_size,
        vk_memory_type_index,
        exporting_device_uuid,
        tensor_layout,
        pixel_planes_within_one_allocation,
    }) {
        Ok(()) => {
            tracing::debug!(
                "[Surface share] register: surface '{}' for runtime '{}' ({} plane(s), \
                 produce_done={}, consume_done={})",
                surface_id,
                runtime_id,
                plane_count,
                has_produce_done,
                has_consume_done,
            );
            (serde_json::json!({"success": true}), Vec::new())
        }
        Err(already_registered) => {
            tracing::warn!("[Surface share] register: {already_registered}");
            (serde_json::json!({"success": false}), Vec::new())
        }
    }
}

/// Publish the layout a peer left a texture in. A peer that holds the slot
/// checked out has released it to the external queue family in that layout,
/// and that release is recorded for the slot's owner to acquire.
pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_update_layout(
    state: &SurfaceShareState,
    request: &serde_json::Value,
    lease_holder: SurfaceCheckOutLeaseHolderId,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    let surface_id = match request.get("surface_id").and_then(|v| v.as_str()) {
        Some(id) => id,
        None => {
            return (
                serde_json::json!({"error": "missing surface_id"}),
                Vec::new(),
            );
        }
    };

    let layout = match request.get("current_image_layout").and_then(|v| v.as_i64()) {
        Some(v) => v as i32,
        None => {
            return (
                serde_json::json!({"error": "missing current_image_layout"}),
                Vec::new(),
            );
        }
    };

    let updated = state.update_image_layout(surface_id, layout);
    if updated
        && let Err(unrecorded_release) = state
            .check_out_leases()
            .record_image_layout_a_check_out_holder_released_in(surface_id, lease_holder, layout)
    {
        return (
            serde_json::json!({"error": unrecorded_release.to_string()}),
            Vec::new(),
        );
    }
    (serde_json::json!({"success": updated}), Vec::new())
}

pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_unregister(
    state: &SurfaceShareState,
    request: &serde_json::Value,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    (answer_unregister(state, request), Vec::new())
}

pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_check_in(
    state: &SurfaceShareState,
    request: &serde_json::Value,
    plane_handles: Vec<OwnedSurfaceShareHandle>,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    let runtime_id = requested_runtime_id(request);

    if let Some(refusal) = refusal_of_a_count_of_planes(plane_handles.len()) {
        return (refusal, Vec::new());
    }

    let (plane_sizes, plane_offsets, plane_strides) =
        match parse_plane_arrays(request, plane_handles.len()) {
            Some(arrays) => arrays,
            None => {
                return (
                    serde_json::json!({
                        "error": "plane_sizes/plane_offsets/plane_strides length mismatch"
                    }),
                    Vec::new(),
                );
            }
        };
    let drm_format_modifier = request
        .get("drm_format_modifier")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let width = request.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = request.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let format = request
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let resource_type = request
        .get("resource_type")
        .and_then(|v| v.as_str())
        .unwrap_or("pixel_buffer");
    let handle_type = request
        .get("handle_type")
        .and_then(|v| v.as_str())
        .unwrap_or("dma_buf");
    // Parse the optional VkImageCreateInfo block. `check_in` is the
    // subprocess-registers-pixel-buffer path that legacy DMA-BUF /
    // OPAQUE_FD buffer consumers ride; every field absent-defaults to
    // the OPAQUE_FD constructor's hardcoded shape so legacy callers
    // see no behavior change.
    let vk_image = parse_vk_image_create_info_fields(request);
    let RawHandleExportContractFields {
        vk_memory_type_index,
        exporting_device_uuid,
    } = parse_raw_handle_export_contract_fields(request);
    let pixel_planes_within_one_allocation =
        match pixel_planes_of_a_pixel_buffer_registration(request, &plane_sizes) {
            Ok(pixel_planes_within_one_allocation) => pixel_planes_within_one_allocation,
            Err(refusal) => return (serde_json::json!({"error": refusal}), Vec::new()),
        };

    let surface_id = uuid::Uuid::new_v4().to_string();

    match state.register_surface(SurfaceRegistration {
        surface_id: &surface_id,
        runtime_id,
        plane_handles,
        plane_sizes,
        plane_offsets,
        plane_strides,
        width,
        height,
        format,
        resource_type,
        handle_type,
        drm_format_modifier,
        // check_in is the subprocess-registers-pixel-buffer path used by
        // CPU-readback / legacy DMA-BUF consumers. None of those carry
        // their own timelines through this op — host-registered
        // render-target paths (`handle_register`) provide the
        // single-writer-per-edge `produce_done` / `consume_done` timelines.
        produce_done_handle: None,
        consume_done_handle: None,
        // check_in surfaces are pixel buffers — `VkBuffer`s have no
        // image layout. Seed UNDEFINED; the field is unused for buffer
        // surfaces but must be populated for the wire format.
        current_image_layout: 0,
        vk_image_type: vk_image.vk_image_type,
        vk_image_mip_levels: vk_image.vk_image_mip_levels,
        vk_image_array_layers: vk_image.vk_image_array_layers,
        vk_image_samples: vk_image.vk_image_samples,
        vk_image_tiling: vk_image.vk_image_tiling,
        vk_image_usage: vk_image.vk_image_usage,
        vk_image_allocation_size: vk_image.vk_image_allocation_size,
        vk_memory_type_index,
        exporting_device_uuid,
        tensor_layout: None,
        pixel_planes_within_one_allocation,
    }) {
        Ok(()) => (serde_json::json!({"surface_id": surface_id}), Vec::new()),
        Err(already_registered) => (
            serde_json::json!({"error": already_registered.to_string()}),
            Vec::new(),
        ),
    }
}

/// The refusal of a registration carrying no memory, or more planes than a surface has.
fn refusal_of_a_count_of_planes(plane_count: usize) -> Option<serde_json::Value> {
    match plane_count {
        0 => Some(serde_json::json!({"error": "missing memory handle(s)"})),
        1..=MAX_DMA_BUF_PLANES => None,
        too_many => Some(serde_json::json!({
            "error": format!(
                "too many memory planes: {too_many} > MAX_DMA_BUF_PLANES ({MAX_DMA_BUF_PLANES})"
            )
        })),
    }
}
