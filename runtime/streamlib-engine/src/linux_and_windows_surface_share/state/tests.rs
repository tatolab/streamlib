// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface table's registration, lookup, layout and release.

use super::*;
use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::{
    VK_IMAGE_ALLOCATION_SIZE_DEFAULT, VK_IMAGE_ARRAY_LAYERS_DEFAULT, VK_IMAGE_MIP_LEVELS_DEFAULT,
    VK_IMAGE_SAMPLES_DEFAULT, VK_IMAGE_TILING_DEFAULT, VK_IMAGE_TYPE_DEFAULT,
    VK_IMAGE_USAGE_DEFAULT,
};

fn a_handle_of_no_interest() -> OwnedSurfaceShareHandle {
    let (_reader, writer) = std::io::pipe().expect("a pipe");
    writer.into()
}

fn reg<'a>(
    surface_id: &'a str,
    runtime_id: &'a str,
    resource_type: &'a str,
) -> SurfaceRegistration<'a> {
    SurfaceRegistration {
        surface_id,
        runtime_id,
        plane_handles: vec![a_handle_of_no_interest()],
        plane_sizes: vec![0],
        plane_offsets: vec![0],
        plane_strides: vec![0],
        width: 1920,
        height: 1080,
        format: "rgba8_unorm",
        resource_type,
        handle_type: "dma_buf",
        drm_format_modifier: 0,
        produce_done_handles: None,
        consume_done_handle: None,
        current_image_layout: 0,
        vk_image_type: VK_IMAGE_TYPE_DEFAULT,
        vk_image_mip_levels: VK_IMAGE_MIP_LEVELS_DEFAULT,
        vk_image_array_layers: VK_IMAGE_ARRAY_LAYERS_DEFAULT,
        vk_image_samples: VK_IMAGE_SAMPLES_DEFAULT,
        vk_image_tiling: VK_IMAGE_TILING_DEFAULT,
        vk_image_usage: VK_IMAGE_USAGE_DEFAULT,
        vk_image_allocation_size: VK_IMAGE_ALLOCATION_SIZE_DEFAULT,
        vk_memory_type_index: None,
        exporting_device_uuid: None,
        tensor_layout: None,
        pixel_planes_within_one_allocation: None,
    }
}

#[test]
fn register_surface_with_resource_type() {
    let state = SurfaceShareState::new();
    assert!(
        state
            .register_surface(reg("buf-001", "runtime-1", "pixel_buffer"))
            .is_ok()
    );
    assert!(
        state
            .register_surface(reg("tex-001", "runtime-1", "texture"))
            .is_ok()
    );

    let surfaces = state.get_surfaces();
    assert_eq!(surfaces.len(), 2);
    let buf = surfaces.iter().find(|s| s.surface_id == "buf-001").unwrap();
    assert_eq!(buf.resource_type, "pixel_buffer");
    let tex = surfaces.iter().find(|s| s.surface_id == "tex-001").unwrap();
    assert_eq!(tex.resource_type, "texture");
}

#[test]
fn duplicate_surface_id_rejected() {
    let state = SurfaceShareState::new();
    assert!(state.register_surface(reg("dup", "rt", "texture")).is_ok());

    let refusal = state
        .register_surface(reg("dup", "rt", "texture"))
        .expect_err("duplicate must be rejected");

    assert_eq!(
        refusal.to_string(),
        "surface id 'dup' is already registered"
    );
}

/// The watchdog uses `surface_ids_by_runtime` to discover what to
/// release when a subprocess connection drops. The query must group by
/// `runtime_id` precisely — surfaces from sibling runtimes must not
/// appear in the result, or one crash would clean up another runtime's
/// state.
#[test]
fn surface_ids_by_runtime_groups_by_owner() {
    let state = SurfaceShareState::new();
    state
        .register_surface(reg("a-1", "runtime-A", "pixel_buffer"))
        .expect("a-1");
    state
        .register_surface(reg("a-2", "runtime-A", "pixel_buffer"))
        .expect("a-2");
    state
        .register_surface(reg("b-1", "runtime-B", "pixel_buffer"))
        .expect("b-1");

    let mut for_a = state.surface_ids_by_runtime("runtime-A");
    for_a.sort();
    assert_eq!(for_a, vec!["a-1".to_string(), "a-2".to_string()]);

    let for_b = state.surface_ids_by_runtime("runtime-B");
    assert_eq!(for_b, vec!["b-1".to_string()]);

    assert!(state.surface_ids_by_runtime("runtime-C").is_empty());

    // After release, the owner's set shrinks and others are unaffected.
    assert!(state.release_surface("a-1", "runtime-A"));
    let mut for_a_after = state.surface_ids_by_runtime("runtime-A");
    for_a_after.sort();
    assert_eq!(for_a_after, vec!["a-2".to_string()]);
    assert_eq!(
        state.surface_ids_by_runtime("runtime-B"),
        vec!["b-1".to_string()]
    );
}

/// `current_image_layout` round-trips through register → lookup, and
/// `update_image_layout` updates the value visible to subsequent
/// lookups: producers seed the layout at registration and re-publish it
/// after their QFOT release barrier records, so cross-process
/// consumers can `oldLayout=current_image_layout` instead of
/// barriering defensively from `UNDEFINED`.
#[test]
fn current_image_layout_round_trip_and_update() {
    let state = SurfaceShareState::new();
    let mut initial = reg("layout-test", "rt", "texture");
    // VK_IMAGE_LAYOUT_GENERAL = 1
    initial.current_image_layout = 1;
    state
        .register_surface(initial)
        .expect("register seeded with GENERAL");

    let checkout = state
        .get_surface_planes("layout-test")
        .expect("lookup after register");
    assert_eq!(
        checkout.current_image_layout, 1,
        "lookup must echo the producer-declared layout"
    );

    // VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL = 5
    assert!(state.update_image_layout("layout-test", 5));
    let checkout = state
        .get_surface_planes("layout-test")
        .expect("lookup after update");
    assert_eq!(
        checkout.current_image_layout, 5,
        "subsequent lookup sees the post-update layout"
    );

    // Updating a missing surface_id returns false rather than panicking
    // — producer-side races with release_every_surface_registered_by shouldn't
    // bring the daemon down.
    assert!(!state.update_image_layout("missing", 0));
}

/// The seven `vk_image_*` fields round-trip through register → lookup:
/// the producer's declared `VkImageCreateInfo` shape must
/// survive verbatim so an OPAQUE_FD `VkImage` consumer can rebuild a
/// matching `VkImage` whose `cudaExternalMemoryMipmappedArrayDesc`
/// equals the host's byte-for-byte. Mentally revert the
/// `register_surface` body (drop the seven assignments) and this test
/// fails on the first field — locking the contract end-to-end through
/// the typed `SurfaceShareState` API.
#[test]
fn vk_image_create_info_fields_round_trip_through_register_lookup() {
    let state = SurfaceShareState::new();
    // Pick a deliberately non-default value for every field — so a
    // regression that silently zeroes one is visible against the
    // assert. Values are spec-realistic (mipmapped 3D image with
    // multisample + multi-layer + custom usage).
    state
        .register_surface(SurfaceRegistration {
            surface_id: "vk-image-rt",
            runtime_id: "rt",
            plane_handles: vec![a_handle_of_no_interest()],
            plane_sizes: vec![0],
            plane_offsets: vec![0],
            plane_strides: vec![0],
            width: 256,
            height: 256,
            format: "rgba16_float",
            resource_type: "texture",
            handle_type: "opaque_fd",
            drm_format_modifier: 0,
            produce_done_handles: None,
            consume_done_handle: None,
            current_image_layout: 0,
            vk_image_type: 2,       // VK_IMAGE_TYPE_3D
            vk_image_mip_levels: 9, // 256 = 2^8, plus base = 9 levels
            vk_image_array_layers: 6,
            vk_image_samples: 4,         // _4
            vk_image_tiling: 1000158000, // DRM_FORMAT_MODIFIER_EXT
            vk_image_usage: 0x4F,        // 0x0F | TRANSIENT_ATTACHMENT (1 << 6)
            vk_image_allocation_size: 16_777_216,
            vk_memory_type_index: Some(7),
            exporting_device_uuid: Some("00112233445566778899aabbccddeeff".to_string()),
            tensor_layout: None,
            pixel_planes_within_one_allocation: None,
        })
        .expect("register vk-image-rt");

    let checkout = state
        .get_surface_planes("vk-image-rt")
        .expect("lookup after register");
    assert_eq!(checkout.vk_image_type, 2);
    assert_eq!(checkout.vk_image_mip_levels, 9);
    assert_eq!(checkout.vk_image_array_layers, 6);
    assert_eq!(checkout.vk_image_samples, 4);
    assert_eq!(checkout.vk_image_tiling, 1000158000);
    assert_eq!(checkout.vk_image_usage, 0x4F);
    assert_eq!(checkout.vk_image_allocation_size, 16_777_216);
    assert_eq!(checkout.vk_memory_type_index, Some(7));
    assert_eq!(
        checkout.exporting_device_uuid.as_deref(),
        Some("00112233445566778899aabbccddeeff")
    );
}

/// A registration that never states the raw-handle export fields —
/// every DMA-BUF producer, every pre-contract producer — checks out
/// with them absent, never defaulted: `0` is a valid memory type
/// index, so absence has to stay representable end-to-end.
#[test]
fn raw_handle_export_fields_stay_absent_when_never_registered() {
    let state = SurfaceShareState::new();
    state
        .register_surface(reg("no-export-fields", "rt", "texture"))
        .expect("register without export fields");
    let checkout = state
        .get_surface_planes("no-export-fields")
        .expect("lookup after register");
    assert_eq!(checkout.vk_memory_type_index, None);
    assert_eq!(checkout.exporting_device_uuid, None);
}

/// A pipe's reader finds its end only once every handle to its writer is closed.
#[test]
fn release_surface_closes_every_plane_handle() {
    let state = SurfaceShareState::new();
    let (readers, writers): (Vec<_>, Vec<_>) = (0..3)
        .map(|_| std::io::pipe().expect("a pipe"))
        .map(|(reader, writer)| (reader, OwnedSurfaceShareHandle::from(writer)))
        .unzip();
    state
        .register_surface(SurfaceRegistration {
            plane_handles: writers,
            plane_sizes: vec![8192, 2048, 2048],
            plane_offsets: vec![0, 0, 0],
            plane_strides: vec![64, 32, 32],
            ..reg("multi", "rt", "pixel_buffer")
        })
        .expect("register multi-plane");

    assert!(state.release_surface("multi", "rt"));

    for mut reader in readers {
        let mut left_to_read = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut left_to_read).expect("the pipe is read");
        assert!(left_to_read.is_empty());
    }
}
