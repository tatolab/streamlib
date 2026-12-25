// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Textures no other process imports: the ones the engine holds for a node's
//! lists, and the ones a helper acquires for its node alone, whose pixels the
//! helper's CPU still writes and reads.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::acquisition::allocate_a_flat_texture_no_other_process_imports;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquireTexture, EscalateRequestNodeOutputPool,
    EscalateRequestOpenCpuReadbackStaging, EscalateRequestRunCpuReadbackCopy,
    EscalateRequestRunCpuReadbackCopyDirection,
};
#[cfg(target_os = "linux")]
use crate::core::context::SurfaceExportStagingResidency;
#[cfg(target_os = "linux")]
use crate::core::test_support::LiveSurfaceShareServiceForATest;

const SIDE: u32 = 16;

fn a_texture_that_stays_in_the_node(
    usage: &[&str],
    node_output_pool: Option<EscalateRequestNodeOutputPool>,
) -> EscalateRequest {
    EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
        depth: None,
        mip_level_count: None,
        texture_shape: None,
        request_id: "stays-in-the-node".to_string(),
        width: SIDE,
        height: SIDE,
        format: "rgba8_unorm".to_string(),
        node_output_pool,
        copied_into_by_a_frame_program: false,
        stays_in_the_node: true,
        usage: usage.iter().map(ToString::to_string).collect(),
    })
}

/// A texture that stays in the node takes no exportable memory and no
/// timeline pair, and no other process finds it, whatever its usage; what the
/// helper's CPU writes into it, the helper's CPU reads back.
///
/// Mental-revert: allocated as any texture a helper acquires, it is checked in
/// with the surface-share service and takes a flavor another process imports.
#[cfg(target_os = "linux")]
#[test]
fn a_texture_that_stays_in_the_node_is_not_shared_and_its_cpu_still_reaches_its_pixels() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_that_stays_in_the_node_is_not_shared: no GPU — skipping");
        return;
    };
    let live_service = LiveSurfaceShareServiceForATest::wired_into(sandbox.host_inner());
    let registry = EscalateHandleRegistry::new();
    for usage in [
        ["texture_binding"].as_slice(),
        ["render_attachment", "texture_binding"].as_slice(),
    ] {
        let acquired = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
            a_texture_that_stays_in_the_node(usage, None),
        );
        let Some(EscalateResponse::Ok(acquired)) = acquired else {
            panic!("a texture that stays in the node is acquired: {acquired:?}");
        };
        let surface_id = acquired.handle_id;
        assert!(
            live_service.state.get_surface_planes(&surface_id).is_none(),
            "{usage:?}: no other process finds it"
        );

        let opened = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            EscalateRequest::OpenCpuReadbackStaging(EscalateRequestOpenCpuReadbackStaging {
                request_id: "open".to_string(),
                surface_id: surface_id.clone(),
            }),
        );
        assert!(
            matches!(opened, Some(EscalateResponse::Ok(_))),
            "{usage:?}: the helper opens the staging its CPU reaches the pixels through:              {opened:?}"
        );
        let staging = sandbox
            .host_inner()
            .surface_export_staging(&surface_id, SurfaceExportStagingResidency::HostVisible)
            .expect("the staging the op opened");
        let mapped = staging
            .staging_buffer()
            .expect("a buffer staging")
            .mapped_ptr();
        let byte_size = staging.staging_byte_size() as usize;
        let copy = |direction| {
            let copied = handle_escalate_op(
                &sandbox,
                &registry,
                &WhatAHelperPlacedNodeReaches::default(),
                EscalateRequest::RunCpuReadbackCopy(EscalateRequestRunCpuReadbackCopy {
                    request_id: "pixels".to_string(),
                    surface_id: surface_id.clone(),
                    direction,
                }),
            );
            assert!(
                matches!(copied, Some(EscalateResponse::Ok(_))),
                "{usage:?}: {copied:?}"
            );
            sandbox
                .host_inner()
                .device()
                .inner
                .wait_idle()
                .expect("the copy completes");
        };
        // SAFETY: the staging is mapped for its whole size, and each copy that
        // reads or writes it completed before the mapping is touched again.
        unsafe { std::ptr::write_bytes(mapped, 0x5a, byte_size) };
        copy(EscalateRequestRunCpuReadbackCopyDirection::WholeBufferToImage);
        unsafe { std::ptr::write_bytes(mapped, 0, byte_size) };
        copy(EscalateRequestRunCpuReadbackCopyDirection::ImageToBuffer);
        let read_back = unsafe { std::slice::from_raw_parts(mapped, byte_size) };
        assert!(
            read_back.iter().all(|byte| *byte == 0x5a),
            "{usage:?}: the helper reads what it wrote"
        );

        let held = registry
            .remove_handle(&surface_id)
            .expect("the registry holds it");
        assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(&held);
        assert!(
            !held.owes_a_surface_share_release(),
            "{usage:?}: it was never checked in"
        );
    }
    live_service.stop();
}

/// A node output pool's textures are published, so one that stays in the node
/// is refused there by name.
#[test]
fn a_texture_that_stays_in_the_node_is_refused_from_a_node_output_pool() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_that_stays_in_the_node_is_refused: no GPU — skipping");
        return;
    };
    let refused = handle_escalate_op(
        &sandbox,
        &EscalateHandleRegistry::new(),
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        a_texture_that_stays_in_the_node(
            &["texture_binding"],
            Some(EscalateRequestNodeOutputPool {
                pool_key: "out".to_string(),
                rotation_depth: 2,
            }),
        ),
    );
    match refused {
        Some(EscalateResponse::Err(refusal)) => assert!(
            refusal.message.contains("stays in the node"),
            "{}",
            refusal.message
        ),
        other => panic!("a pool's texture that stays in the node is refused: {other:?}"),
    }
}

/// A texture the engine holds for a node's lists never leaves the parent: it
/// takes no cross-process flavor and no timeline pair, the parent's texture
/// cache resolves it by its id as a texture no other process imports, and
/// letting go of it sends the surface-share service no release, while a
/// texture a helper acquired is registered as one another process may import
/// and letting go of it sends a release.
///
/// Mental-revert: allocating it as a texture a helper receives takes an
/// exportable flavor and a timeline pair where the device has them, and
/// refuses it outright where the device exports no DMA-BUF and the format
/// cannot cross as OPAQUE_FD; holding it as a texture a helper acquired sends
/// the surface-share service a release of an id it never checked in;
/// registering it as any flat color texture is registered has a list writing
/// it wait for the GPU as for a texture another process reads.
#[cfg(unix)]
#[test]
fn a_texture_the_engine_holds_for_a_list_takes_no_export() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_the_engine_holds_for_a_list_takes_no_export: no GPU — skipping");
        return;
    };
    let (handle_id, held) = sandbox
        .escalate(|full| {
            allocate_a_flat_texture_no_other_process_imports(
                full,
                64,
                64,
                TextureFormat::Rgba8Unorm,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            )
        })
        .expect("a texture the engine holds allocates");
    assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(&held);
    let registered = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(&handle_id)
        .expect("the parent's texture cache resolves it by its id");
    assert!(
        !registered.may_cross_a_process(),
        "a texture no other process reads is registered as one no other process imports"
    );
    assert!(
        !held.owes_a_surface_share_release(),
        "a texture no other process reads was never checked in with the surface-share service"
    );

    let registry = EscalateHandleRegistry::new();
    let acquired_by_a_helper = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "acquired-by-a-helper".to_string(),
            width: 64,
            height: 64,
            format: "rgba8_unorm".to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        }),
    );
    let acquired_handle_id = match acquired_by_a_helper {
        Some(EscalateResponse::Ok(acquired)) => acquired.handle_id,
        other => panic!("a helper acquires a texture: {other:?}"),
    };
    assert!(
        registry.read_the_one_off_held_under(&acquired_handle_id, |acquired| {
            acquired.is_some_and(RegisteredHandle::owes_a_surface_share_release)
        }),
        "a texture a helper acquired owes the surface-share service its release"
    );
    assert!(
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&acquired_handle_id)
            .expect("the parent's texture cache resolves a texture a helper acquired")
            .may_cross_a_process(),
        "a texture a helper acquired is registered as one another process may import"
    );
}

/// `held` is a pooled texture with no timeline pair, in memory exported
/// neither as OPAQUE_FD nor as a DMA-BUF render target.
#[cfg(target_os = "linux")]
fn assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(held: &RegisteredHandle) {
    let RegisteredHandle::Texture {
        texture,
        produce_done,
        consume_done,
        ..
    } = held
    else {
        panic!("a texture the engine holds is held as a pooled texture");
    };
    assert!(
        produce_done.is_none() && consume_done.is_none(),
        "a texture no other process reads has no timeline pair"
    );
    let vulkan_texture = crate::host_rhi::HostTextureExt::vulkan_inner(texture.texture());
    assert!(
        !vulkan_texture.is_exported_as_an_opaque_handle(),
        "a texture no other process reads is no OPAQUE_FD export"
    );
    assert!(
        !vulkan_texture.is_a_dma_buf_image_with_a_tiled_drm_format_modifier(),
        "a texture no other process reads is no DMA-BUF render target"
    );
}

/// `held` is a pooled texture with no timeline pair, over no IOSurface.
#[cfg(target_os = "macos")]
fn assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(held: &RegisteredHandle) {
    let RegisteredHandle::Texture {
        texture,
        timeline_pair,
        ..
    } = held
    else {
        panic!("a texture the engine holds is held as a pooled texture");
    };
    assert!(
        timeline_pair.is_none(),
        "a texture no other process reads has no timeline pair"
    );
    assert!(
        crate::host_rhi::HostTextureExt::vulkan_inner(texture.texture())
            .backing_iosurface()
            .is_none(),
        "a texture no other process reads is over no IOSurface"
    );
}
