// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface-share verbs' platform-neutral half, shared by the Unix-socket
//! arm and the raw-Mach arm: what a request names, the checkout lease a claim
//! takes, and what a closed connection gives back. Only how a surface's
//! handle crosses differs between the two.

use std::sync::Arc;

use serde_json::Value;
use streamlib_surface_client::{
    SURFACE_SHARE_GPU_POOL_FIELD, gpu_pool_uuid_of_its_wire_name,
    split_pool_slot_and_frame_generation,
};

use crate::core::context::{
    GpuPoolClaimTable, GpuPoolClaimTables, SurfaceCheckOutLeaseHolderId,
    SurfaceCheckOutLeaseRegistry,
};
use crate::core::rhi::{PixelFormat, PixelPlanesWithinOneAllocation, TensorStorageBufferLayout};

/// The `runtime_id` a request that names none is charged to. Never a real
/// runtime, so a connection that only ever sends it latches none.
pub(crate) const SURFACE_SHARE_UNNAMED_RUNTIME_ID: &str = "unknown";

/// Wire value of `resource_type` for a texture registration — the only
/// kind a texture lookup imports.
pub(crate) const SURFACE_RESOURCE_TYPE_TEXTURE: &str = "texture";

/// Wire value of `resource_type` for a pixel-buffer registration.
pub(crate) const SURFACE_RESOURCE_TYPE_PIXEL_BUFFER: &str = "pixel_buffer";

/// Wire value of `resource_type` for a tensor storage buffer registration,
/// which carries `shape` and `dtype` beside its memory handle.
pub(crate) const SURFACE_RESOURCE_TYPE_STORAGE_BUFFER: &str = "storage_buffer";

/// Wire key under which an OPAQUE_FD registration, and the checkout that
/// echoes it, states the exporter's Vulkan memory type index.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) const SURFACE_WIRE_FIELD_VK_MEMORY_TYPE_INDEX: &str = "vk_memory_type_index";

/// Wire key under which an OPAQUE_FD registration, and the checkout that
/// echoes it, states the exporting device's UUID in lowercase hex.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) const SURFACE_WIRE_FIELD_EXPORTING_DEVICE_UUID: &str = "exporting_device_uuid";

/// The exporter's Vulkan memory type index `wire_fields` states, if any —
/// never defaulted, because `0` is a real index.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn stated_vk_memory_type_index(wire_fields: &Value) -> Option<u32> {
    wire_fields
        .get(SURFACE_WIRE_FIELD_VK_MEMORY_TYPE_INDEX)
        .and_then(Value::as_u64)
        .and_then(|vk_memory_type_index| u32::try_from(vk_memory_type_index).ok())
}

/// A surface-share table's registrations, by the runtime that made them.
pub(crate) trait SurfaceShareRegistrationsByRuntime {
    /// Surface ids `runtime_id` registered.
    fn surface_ids_by_runtime(&self, runtime_id: &str) -> Vec<String>;
    /// Drop `surface_id`'s registration when `runtime_id` made it.
    fn release_surface(&self, surface_id: &str, runtime_id: &str) -> bool;
}

/// Why a checkout that waited for its surface's writes hands nothing out.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RefusalOfACheckOutThatWaitedForItsWrites {
    /// The writes did not complete.
    #[error("surface {surface_id:?} is not handed out before its writes complete: {unwritten}")]
    Unwritten {
        surface_id: String,
        unwritten: crate::core::Error,
    },
    /// The registration the checkout began on was released before it was
    /// handed out.
    #[error(
        "surface {surface_id:?} was released while its checkout waited for its writes, so \
         nothing is handed out"
    )]
    Released { surface_id: String },
    /// The registration the checkout began on was released, and another made
    /// under the same id, before it was handed out.
    #[error(
        "surface {surface_id:?} was registered anew while its checkout waited for the writes \
         of the registration before; check the new registration out"
    )]
    RegisteredAnew { surface_id: String },
}

/// The surface a request names, or `None` when it names none.
pub(crate) fn requested_surface_id(request: &Value) -> Option<&str> {
    request.get("surface_id").and_then(Value::as_str)
}

/// The claim table a `claim_table_of_gpu_pool` request asks for: the one its
/// `pool` names, or, by `surface_id`, the one covering a published frame.
pub(crate) fn the_gpu_pool_claim_table_a_request_names(
    gpu_pool_claim_tables: &GpuPoolClaimTables,
    request: &Value,
) -> std::result::Result<Arc<GpuPoolClaimTable>, &'static str> {
    if let Some((pool_slot_key, _)) =
        requested_surface_id(request).and_then(split_pool_slot_and_frame_generation)
    {
        return gpu_pool_claim_tables
            .table_and_row_index_of_the_slot(pool_slot_key)
            .map(|(table, _)| table)
            .ok_or("no GPU pool's claim table covers that frame");
    }
    let pool_uuid = request
        .get(SURFACE_SHARE_GPU_POOL_FIELD)
        .and_then(Value::as_str)
        .and_then(gpu_pool_uuid_of_its_wire_name)
        .ok_or("missing or malformed pool")?;
    gpu_pool_claim_tables
        .table_named(&pool_uuid)
        .ok_or("no GPU pool holds that claim table")
}

/// The `VkImageLayout` a request or an answer names under
/// `current_image_layout`, or `None` when it names none that fits.
#[cfg_attr(
    target_os = "linux",
    expect(
        dead_code,
        reason = "the Unix-socket arm parses the layout in its own handlers"
    )
)]
pub(crate) fn stated_current_image_layout(wire_fields: &Value) -> Option<i32> {
    wire_fields
        .get("current_image_layout")
        .and_then(Value::as_i64)
        .and_then(|layout| i32::try_from(layout).ok())
}

/// The runtime a request charges its registration to.
pub(crate) fn requested_runtime_id(request: &Value) -> &str {
    request
        .get("runtime_id")
        .and_then(Value::as_str)
        .unwrap_or(SURFACE_SHARE_UNNAMED_RUNTIME_ID)
}

/// Latch the first real `runtime_id` a connection names — whose
/// registrations go when an out-of-process client's connection closes.
///
/// One runtime per connection for the connection's life: a helper inherits
/// its runtime id once at spawn and never multiplexes sibling runtimes over
/// one connection.
pub(crate) fn latch_the_first_named_runtime_id(
    observed_runtime_id: &mut Option<String>,
    request: &Value,
) {
    if observed_runtime_id.is_none() {
        *observed_runtime_id = request
            .get("runtime_id")
            .and_then(Value::as_str)
            .filter(|runtime_id| {
                !runtime_id.is_empty() && *runtime_id != SURFACE_SHARE_UNNAMED_RUNTIME_ID
            })
            .map(str::to_string);
    }
}

/// The answer a lookup of a retired published frame id gets, before any
/// handle crosses: the slot's registration still exists, the frame it named
/// does not.
pub(crate) fn refusal_of_a_retired_frame_id(
    leases: &SurfaceCheckOutLeaseRegistry,
    surface_id: &str,
) -> Option<Value> {
    let retired = leases.refuse_a_retired_frame_id(surface_id).err()?;
    tracing::warn!(
        "[Surface share] refusing lookup of '{}': {}",
        surface_id,
        retired
    );
    Some(serde_json::json!({"error": retired.to_string()}))
}

/// Record `holder`'s claim on `surface_id`, or the answer that refuses the
/// checkout.
///
/// Handing out a handle the pool believes is free is exactly the silent
/// wrongness the lease exists to remove, so a lease that cannot be recorded
/// refuses the checkout outright.
pub(crate) fn record_check_out_lease_or_refusal(
    leases: &SurfaceCheckOutLeaseRegistry,
    surface_id: &str,
    holder: SurfaceCheckOutLeaseHolderId,
) -> Result<(), Value> {
    let Err(unrecordable) = leases.record_check_out_lease(surface_id, holder) else {
        return Ok(());
    };
    tracing::error!(
        "[Surface share] refusing check_out of '{}' for {}: {}",
        surface_id,
        holder,
        unrecordable
    );
    // The recycled-frame refusal is its own story and travels verbatim;
    // wrapping fits only the lease-bookkeeping failures.
    let error = match &unrecordable {
        crate::core::Error::SurfaceFrameRecycled { .. } => unrecordable.to_string(),
        _ => format!(
            "no checkout lease could be recorded for surface '{surface_id}', so its \
             producer could recycle the slot while you read it: {unrecordable}"
        ),
    };
    Err(serde_json::json!({ "error": error }))
}

/// Answer `release_check_out`: drop one of `holder`'s claims.
///
/// `released: false` means this connection held no lease on that id —
/// reported rather than raised, because the caller is usually a `Drop` with
/// nowhere to raise to, and one connection must never be able to unpin
/// another's frame.
pub(crate) fn answer_release_check_out(
    leases: &SurfaceCheckOutLeaseRegistry,
    request: &Value,
    holder: SurfaceCheckOutLeaseHolderId,
) -> Value {
    let Some(surface_id) = requested_surface_id(request) else {
        return serde_json::json!({"error": "missing surface_id"});
    };
    match leases.release_one_check_out_lease(surface_id, holder) {
        Ok(released) => serde_json::json!({"success": true, "released": released}),
        Err(unreadable) => serde_json::json!({"error": unreadable.to_string()}),
    }
}

/// Answer `unregister` / `release`: drop the registration the requesting
/// runtime made.
pub(crate) fn answer_unregister(
    registrations: &dyn SurfaceShareRegistrationsByRuntime,
    request: &Value,
) -> Value {
    let Some(surface_id) = requested_surface_id(request) else {
        return serde_json::json!({"error": "missing surface_id"});
    };
    serde_json::json!({
        "success": registrations.release_surface(surface_id, requested_runtime_id(request))
    })
}

/// Release every surface `runtime_id` registered. Idempotent: a surface
/// already released is simply absent.
pub(crate) fn release_every_surface_registered_by(
    registrations: &dyn SurfaceShareRegistrationsByRuntime,
    runtime_id: &str,
) {
    let surface_ids = registrations.surface_ids_by_runtime(runtime_id);
    if surface_ids.is_empty() {
        return;
    }
    tracing::info!(
        "[Surface share] releasing {} surface(s) registered by '{}'",
        surface_ids.len(),
        runtime_id,
    );
    for surface_id in surface_ids {
        let _ = registrations.release_surface(&surface_id, runtime_id);
    }
}

/// What a closed connection gives back: every checkout lease it held, and —
/// when `registrations_of_its_runtime` names the table and the runtime of a
/// client in another process — every surface that runtime registered.
///
/// A lease may never outlive the reader holding it, so leases go for every
/// connection. A registration from this process outlives its connection by
/// design, so only another process's go.
pub(crate) fn release_what_a_closed_connection_held(
    leases: &SurfaceCheckOutLeaseRegistry,
    holder: SurfaceCheckOutLeaseHolderId,
    closed_connection: &dyn std::fmt::Display,
    registrations_of_its_runtime: Option<(&dyn SurfaceShareRegistrationsByRuntime, &str)>,
) {
    match leases.release_every_check_out_lease_held_by(holder) {
        Ok(0) => {}
        Ok(freed) => tracing::debug!(
            "[Surface share] {} closed, freeing {} slot(s) for their producers",
            closed_connection,
            freed
        ),
        Err(unreadable) => tracing::error!(
            "[Surface share] could not reclaim {}'s checkout leases: {}. Their pool slots stay \
             pinned until the runtime stops.",
            closed_connection,
            unreadable
        ),
    }
    if let Some((registrations, runtime_id)) = registrations_of_its_runtime {
        release_every_surface_registered_by(registrations, runtime_id);
    }
}

/// Defaults for the `vk_image_*` fields a registration omits — the shape
/// `HostVulkanTexture::new_exported_as_an_opaque_handle` allocates and the consumer's
/// `from_opaque_handle` rebuilds.
pub(crate) const VK_IMAGE_TYPE_DEFAULT: i32 = 1; // VK_IMAGE_TYPE_2D
pub(crate) const VK_IMAGE_MIP_LEVELS_DEFAULT: u32 = 1;
pub(crate) const VK_IMAGE_ARRAY_LAYERS_DEFAULT: u32 = 1;
pub(crate) const VK_IMAGE_SAMPLES_DEFAULT: i32 = 1; // VK_SAMPLE_COUNT_1_BIT
pub(crate) const VK_IMAGE_TILING_DEFAULT: i32 = 0; // VK_IMAGE_TILING_OPTIMAL
/// `TRANSFER_SRC (0x01) | TRANSFER_DST (0x02) | SAMPLED (0x04) | STORAGE (0x08)`.
pub(crate) const VK_IMAGE_USAGE_DEFAULT: u32 = 0x0F;
pub(crate) const VK_IMAGE_ALLOCATION_SIZE_DEFAULT: u64 = 0;

/// The seven `vk_image_*` fields a cross-process `VkImage`'s registration
/// carries so a consumer can rebuild a matching `VkImageCreateInfo`; a field
/// the registration omits takes its `VK_IMAGE_*_DEFAULT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VkImageCreateInfoFields {
    pub(crate) vk_image_type: i32,
    pub(crate) vk_image_mip_levels: u32,
    pub(crate) vk_image_array_layers: u32,
    pub(crate) vk_image_samples: i32,
    pub(crate) vk_image_tiling: i32,
    pub(crate) vk_image_usage: u32,
    pub(crate) vk_image_allocation_size: u64,
}

impl VkImageCreateInfoFields {
    /// The fields under their wire keys, into a registration request or a
    /// lookup's reply.
    #[cfg_attr(
        target_os = "linux",
        expect(
            dead_code,
            reason = "the Unix-socket arm writes these from its own table"
        )
    )]
    pub(crate) fn insert_into_wire_fields(&self, reply: &mut serde_json::Map<String, Value>) {
        reply.insert("vk_image_type".into(), self.vk_image_type.into());
        reply.insert(
            "vk_image_mip_levels".into(),
            self.vk_image_mip_levels.into(),
        );
        reply.insert(
            "vk_image_array_layers".into(),
            self.vk_image_array_layers.into(),
        );
        reply.insert("vk_image_samples".into(), self.vk_image_samples.into());
        reply.insert("vk_image_tiling".into(), self.vk_image_tiling.into());
        reply.insert("vk_image_usage".into(), self.vk_image_usage.into());
        reply.insert(
            "vk_image_allocation_size".into(),
            self.vk_image_allocation_size.into(),
        );
    }
}

/// The `vk_image_*` fields a registration request carries.
pub(crate) fn parse_vk_image_create_info_fields(request: &Value) -> VkImageCreateInfoFields {
    let as_i32 = |key: &str, default: i32| -> i32 {
        request
            .get(key)
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .unwrap_or(default)
    };
    let as_u32 = |key: &str, default: u32| -> u32 {
        request
            .get(key)
            .and_then(|v| v.as_u64())
            .map(|v| v as u32)
            .unwrap_or(default)
    };
    let as_u64 = |key: &str, default: u64| -> u64 {
        request.get(key).and_then(|v| v.as_u64()).unwrap_or(default)
    };
    VkImageCreateInfoFields {
        vk_image_type: as_i32("vk_image_type", VK_IMAGE_TYPE_DEFAULT),
        vk_image_mip_levels: as_u32("vk_image_mip_levels", VK_IMAGE_MIP_LEVELS_DEFAULT),
        vk_image_array_layers: as_u32("vk_image_array_layers", VK_IMAGE_ARRAY_LAYERS_DEFAULT),
        vk_image_samples: as_i32("vk_image_samples", VK_IMAGE_SAMPLES_DEFAULT),
        vk_image_tiling: as_i32("vk_image_tiling", VK_IMAGE_TILING_DEFAULT),
        vk_image_usage: as_u32("vk_image_usage", VK_IMAGE_USAGE_DEFAULT),
        vk_image_allocation_size: as_u64(
            "vk_image_allocation_size",
            VK_IMAGE_ALLOCATION_SIZE_DEFAULT,
        ),
    }
}

/// The declared tensor layout a `storage_buffer` registration carries, `None`
/// for any other resource type, or the refusal naming what is missing.
pub(crate) fn tensor_layout_of_a_storage_buffer_registration(
    request: &Value,
) -> Result<Option<TensorStorageBufferLayout>, String> {
    let resource_type = request.get("resource_type").and_then(Value::as_str);
    if resource_type != Some(SURFACE_RESOURCE_TYPE_STORAGE_BUFFER) {
        return Ok(None);
    }
    TensorStorageBufferLayout::from_surface_share_fields(request)
        .map(Some)
        .map_err(|refusal| refusal.to_string())
}

/// Echo a tensor surface's `shape` and `dtype` onto its lookup reply; a reply
/// for any other surface carries neither.
pub(crate) fn echo_the_tensor_layout_onto_a_lookup_reply(
    reply: &mut Value,
    tensor_layout: Option<&TensorStorageBufferLayout>,
) {
    if let Some(tensor_layout) = tensor_layout {
        tensor_layout.write_surface_share_fields(reply);
    }
}

/// The plane layout a pixel-buffer registration states, validated against
/// its format, extent and one memory plane; `None` when it states none.
#[cfg_attr(
    target_os = "macos",
    expect(
        dead_code,
        reason = "only the Linux and Windows service adopts a foreign allocation with a plane layout"
    )
)]
pub(crate) fn pixel_planes_of_a_pixel_buffer_registration(
    request: &Value,
    plane_sizes: &[u64],
) -> Result<Option<PixelPlanesWithinOneAllocation>, String> {
    let Some(stated) = PixelPlanesWithinOneAllocation::from_surface_share_fields(request)
        .map_err(|refusal| refusal.to_string())?
    else {
        return Ok(None);
    };
    let resource_type = request
        .get("resource_type")
        .and_then(Value::as_str)
        .unwrap_or(SURFACE_RESOURCE_TYPE_PIXEL_BUFFER);
    if resource_type != SURFACE_RESOURCE_TYPE_PIXEL_BUFFER {
        return Err(format!(
            "a pixel plane layout describes a pixel buffer, and this registration is a \
             {resource_type}"
        ));
    }
    let [allocation_byte_size] = plane_sizes else {
        return Err(format!(
            "a pixel plane layout places every plane inside one allocation, and this \
             registration carries {} memory planes",
            plane_sizes.len()
        ));
    };
    let stated_u32 = |key: &str| {
        request
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0)
    };
    let pixel_format = PixelFormat::parse_wire_name(
        request
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
    )?;
    PixelPlanesWithinOneAllocation::new(
        pixel_format,
        stated_u32("width"),
        stated_u32("height"),
        *allocation_byte_size,
        stated.plane_offsets_bytes().to_vec(),
        stated.plane_strides_bytes().to_vec(),
        stated.written_by_a_foreign_device(),
    )
    .map(Some)
    .map_err(|refusal| refusal.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storage_buffer_registration_carries_its_tensor_layout_to_the_lookup_reply() {
        let registration = serde_json::json!({
            "resource_type": SURFACE_RESOURCE_TYPE_STORAGE_BUFFER,
            "shape": [1, 3, 640, 640],
            "dtype": "float32",
        });
        let tensor_layout = tensor_layout_of_a_storage_buffer_registration(&registration)
            .expect("a well-formed tensor registration parses")
            .expect("a storage_buffer registration carries a layout");
        let mut reply = serde_json::json!({"surface_id": "tensor-a"});
        echo_the_tensor_layout_onto_a_lookup_reply(&mut reply, Some(&tensor_layout));
        assert_eq!(reply["shape"], serde_json::json!([1, 3, 640, 640]));
        assert_eq!(reply["dtype"], "float32");
    }

    #[test]
    fn a_pixel_surface_registration_carries_no_tensor_layout() {
        let registration = serde_json::json!({
            "resource_type": SURFACE_RESOURCE_TYPE_PIXEL_BUFFER,
            "shape": [4],
            "dtype": "uint8",
        });
        assert_eq!(
            tensor_layout_of_a_storage_buffer_registration(&registration),
            Ok(None)
        );
        let mut reply = serde_json::json!({"surface_id": "pixels-a"});
        echo_the_tensor_layout_onto_a_lookup_reply(&mut reply, None);
        assert!(reply.get("shape").is_none() && reply.get("dtype").is_none());
    }

    #[test]
    fn a_storage_buffer_registration_without_its_layout_is_refused_by_name() {
        let without_shape = serde_json::json!({
            "resource_type": SURFACE_RESOURCE_TYPE_STORAGE_BUFFER,
            "dtype": "float32",
        });
        assert!(
            tensor_layout_of_a_storage_buffer_registration(&without_shape)
                .expect_err("a tensor with no shape is refused")
                .contains("no shape")
        );
        let unknown_dtype = serde_json::json!({
            "resource_type": SURFACE_RESOURCE_TYPE_STORAGE_BUFFER,
            "shape": [2, 2],
            "dtype": "complex64",
        });
        assert!(
            tensor_layout_of_a_storage_buffer_registration(&unknown_dtype)
                .expect_err("an unknown dtype is refused")
                .contains("complex64")
        );
    }

    #[test]
    fn a_connection_latches_the_first_runtime_it_names_and_skips_the_unnamed_defaults() {
        let mut observed = None;
        latch_the_first_named_runtime_id(&mut observed, &serde_json::json!({"op": "check_out"}));
        latch_the_first_named_runtime_id(&mut observed, &serde_json::json!({"runtime_id": ""}));
        latch_the_first_named_runtime_id(
            &mut observed,
            &serde_json::json!({"runtime_id": SURFACE_SHARE_UNNAMED_RUNTIME_ID}),
        );
        assert_eq!(observed, None);
        latch_the_first_named_runtime_id(&mut observed, &serde_json::json!({"runtime_id": "R-a"}));
        latch_the_first_named_runtime_id(&mut observed, &serde_json::json!({"runtime_id": "R-b"}));
        assert_eq!(observed.as_deref(), Some("R-a"));
    }

    #[test]
    fn a_request_naming_no_runtime_is_charged_to_the_unnamed_runtime() {
        assert_eq!(
            requested_runtime_id(&serde_json::json!({"op": "release"})),
            SURFACE_SHARE_UNNAMED_RUNTIME_ID
        );
        assert_eq!(
            requested_runtime_id(&serde_json::json!({"runtime_id": "R-a"})),
            "R-a"
        );
    }
}
