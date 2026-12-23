// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The node output pool's slots: a helper's texture crossing on an IOSurface
//! and held until teardown, never rewritten while a consumer holds a frame,
//! reused without the escalate gate, freed once a size change retires them,
//! and handed back across a teardown.

use super::*;

/// On macOS an escalate `acquire_texture` allocates over an IOSurface and
/// registers the texture whole with the surface-share service. While the
/// helper holds it the pool hands the slot to no one else; the teardown a
/// killed helper's bridge runs frees the slot and the registration both.
#[cfg(target_os = "macos")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_helpers_texture_crosses_on_an_iosurface_and_its_slot_is_held_until_teardown() {
    use std::sync::Arc;

    use uuid::Uuid;

    use super::super::super::acquisition::parse_texture_usages;
    use super::super::super::handle_escalate_op;
    use super::super::{RegisteredHandle, release_surface_share_and_parent_caches_for_handle};
    use crate::apple::surface_share::{IOSurfaceShareState, MachSurfaceShareService};
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
        EscalateRequest, EscalateResponse,
    };
    use crate::core::context::{
        GpuContext, GpuContextLimitedAccess, SurfaceStore, TextureCrossProcessImportability,
        TexturePoolDescriptor,
    };
    use crate::core::rhi::TextureFormat;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let state = IOSurfaceShareState::new().expect("the share state's watch starts");
    let mut service = MachSurfaceShareService::new(
        state.clone(),
        format!(
            "com.tatolab.streamlib.escalate-texture-test.{}.{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ),
    );
    service
        .start()
        .expect("the Mach surface-share service starts");
    let store = SurfaceStore::new_sharing_the_mach_services_tables(
        service.service_name().to_string(),
        "R-escalate-texture".to_string(),
        Arc::clone(state.check_out_leases()),
        Arc::clone(state.cross_process_timeline_pairs()),
    );
    store.connect().expect("the store connects");
    gpu.install_the_engines_surface_store(store)
        .expect("the engine's surface store installs once");
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let (width, height, format) = (64, 32, TextureFormat::Rgba8Unorm);
    let usage = vec!["texture_binding".to_string(), "storage_binding".to_string()];

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            request_id: "req-iosurface".to_string(),
            width,
            height,
            format: format.wire_name().to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            texture_shape: None,
            usage: usage.clone(),
        }),
    );
    let handle_id = match response {
        Some(EscalateResponse::Ok(ok)) => ok.handle_id,
        other => panic!("acquire_texture failed: {other:?}"),
    };
    let registration = state
        .registration_of(&handle_id)
        .expect("the texture is registered with the surface-share service");
    assert_eq!(registration.resource_type, "texture");
    assert!(registration.timeline_send_rights.is_some());
    let texture_image = registration
        .texture_image
        .expect("a texture registration carries its image");
    assert_eq!(texture_image.recipe.vk_image_tiling, 0, "OPTIMAL");
    assert!(
        state
            .cross_process_timeline_pairs()
            .pair_of(&handle_id)
            .is_some()
    );

    let held_slot_id = registry.read_the_one_off_held_under(&handle_id, |held| match held {
        Some(RegisteredHandle::Texture {
            texture,
            timeline_pair,
            ..
        }) => {
            assert!(timeline_pair.is_some());
            texture.slot_id()
        }
        _ => panic!("the registry holds the texture"),
    });
    let same_bucket = TexturePoolDescriptor::new(width, height, format)
        .with_usage(parse_texture_usages(&usage).expect("usage"))
        .with_cross_process_importability(TextureCrossProcessImportability::IOSurface);
    let while_held = sandbox
        .acquire_texture(&same_bucket)
        .expect("a second slot");
    assert_ne!(
        while_held.slot_id(),
        held_slot_id,
        "the pool rehanded a slot a helper still holds"
    );
    drop(while_held);

    for (drained_handle_id, removed_handle) in registry.drain_handles() {
        release_surface_share_and_parent_caches_for_handle(
            &sandbox,
            &drained_handle_id,
            &removed_handle,
        );
    }
    assert!(state.registration_of(&handle_id).is_none());
    assert!(
        state
            .cross_process_timeline_pairs()
            .pair_of(&handle_id)
            .is_none()
    );
    let mut reacquired_slot_ids = Vec::new();
    let mut reacquired = Vec::new();
    for _ in 0..2 {
        let texture = sandbox.acquire_texture(&same_bucket).expect("a slot");
        reacquired_slot_ids.push(texture.slot_id());
        reacquired.push(texture);
    }
    assert!(
        reacquired_slot_ids.contains(&held_slot_id),
        "the teardown did not return the helper's slot to the pool"
    );
}

#[cfg(target_os = "macos")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_node_output_pool_never_rewrites_a_frame_a_consumer_holds() {
    use std::sync::Arc;

    use uuid::Uuid;

    use super::super::super::handle_escalate_op;
    use super::super::release_node_output_pool_slot;
    use crate::apple::surface_share::{IOSurfaceShareState, MachSurfaceShareService};
    use crate::core::Error;
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
        EscalateRequestAcquireTexture, EscalateRequestNodeOutputPool,
    };
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
        EscalateRequest, EscalateResponse,
    };
    use crate::core::context::{GpuContext, GpuContextLimitedAccess, SurfaceStore};
    use crate::core::rhi::{TextureFormat, pool_slot_key_of_surface_id};

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let state = IOSurfaceShareState::new().expect("the share state's watch starts");
    let mut service = MachSurfaceShareService::new(
        state.clone(),
        format!(
            "com.tatolab.streamlib.node-output-pool-test.{}.{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ),
    );
    service
        .start()
        .expect("the Mach surface-share service starts");
    let store = SurfaceStore::new_sharing_the_mach_services_tables(
        service.service_name().to_string(),
        "R-node-output-pool".to_string(),
        Arc::clone(state.check_out_leases()),
        Arc::clone(state.cross_process_timeline_pairs()),
    );
    store.connect().expect("the store connects");
    gpu.install_the_engines_surface_store(store)
        .expect("the engine's surface store installs once");
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let (width, height, format) = (64, 32, TextureFormat::Rgba8Unorm);
    let pool_key = format!("node-output-pool-test-{}", Uuid::new_v4().simple());
    let next_frame_of_extent = |width: u32, height: u32| -> String {
        let response = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
            EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
                depth: None,
                mip_level_count: None,
                request_id: "req-pooled".to_string(),
                width,
                height,
                format: format.wire_name().to_string(),
                node_output_pool: Some(EscalateRequestNodeOutputPool {
                    pool_key: pool_key.clone(),
                    rotation_depth: 2,
                }),
                copied_into_by_a_frame_program: false,
                stays_in_the_node: false,
                texture_shape: None,
                usage: vec!["texture_binding".to_string()],
            }),
        );
        match response {
            Some(EscalateResponse::Ok(ok)) => ok.handle_id,
            other => panic!("the pooled acquire_texture failed: {other:?}"),
        }
    };
    let next_frame = || next_frame_of_extent(width, height);

    let unheld: Vec<String> = (0..4).map(|_| next_frame()).collect();
    let unheld_slots: std::collections::HashSet<_> = unheld
        .iter()
        .map(|frame| pool_slot_key_of_surface_id(frame).to_string())
        .collect();
    assert_eq!(
        unheld_slots.len(),
        2,
        "with nobody holding a frame the pool rotates through exactly its depth: {unheld:?}"
    );
    assert_ne!(unheld[0], unheld[2], "a republished slot names a new frame");
    assert!(
        state
            .registration_of(pool_slot_key_of_surface_id(&unheld[0]))
            .is_some(),
        "each slot is registered with the surface-share service under its slot key"
    );

    let held_frame = next_frame();
    let consumer = state.check_out_leases().mint_holder_id();
    state
        .check_out_leases()
        .record_check_out_lease(&held_frame, consumer)
        .expect("the current frame checks out");
    let while_held: Vec<String> = (0..4).map(|_| next_frame()).collect();
    assert!(
        while_held
            .iter()
            .all(|frame| pool_slot_key_of_surface_id(frame)
                != pool_slot_key_of_surface_id(&held_frame)),
        "the pool rehanded the slot of a frame a consumer holds: {held_frame} then {while_held:?}"
    );
    sandbox
        .resolve_texture_registration_by_surface_id(&held_frame, None, width, height)
        .expect("the held frame still resolves");

    let recycled_frame = while_held
        .iter()
        .find(|frame| {
            while_held.iter().any(|later| {
                pool_slot_key_of_surface_id(later) == pool_slot_key_of_surface_id(frame)
                    && later != *frame
            })
        })
        .expect("an unheld slot republished while the other was held");
    let Err(refusal) =
        sandbox.resolve_texture_registration_by_surface_id(recycled_frame, None, width, height)
    else {
        panic!("a recycled frame's id {recycled_frame} still resolves");
    };
    assert!(
        matches!(refusal, Error::SurfaceFrameRecycled { .. }),
        "got: {refusal}"
    );

    state
        .check_out_leases()
        .release_one_check_out_lease(&held_frame, consumer)
        .unwrap();

    // An extent change replaces the pool, but a slot a consumer still holds
    // stays registered — and out of the texture pool — until it is released.
    let held_across_the_extent_change = next_frame();
    state
        .check_out_leases()
        .record_check_out_lease(&held_across_the_extent_change, consumer)
        .expect("the current frame checks out");
    let held_slot = pool_slot_key_of_surface_id(&held_across_the_extent_change).to_string();
    next_frame_of_extent(width * 2, height * 2);
    assert!(
        state.registration_of(&held_slot).is_some(),
        "an extent change released a slot a consumer still holds"
    );
    state
        .check_out_leases()
        .release_one_check_out_lease(&held_across_the_extent_change, consumer)
        .unwrap();
    next_frame_of_extent(width * 2, height * 2);
    assert!(
        state.registration_of(&held_slot).is_none(),
        "the retired slot was not released once nothing held it"
    );
    assert!(
        state
            .check_out_leases()
            .record_check_out_lease(&held_across_the_extent_change, consumer)
            .is_err(),
        "a released slot's last frame id still checks out"
    );
    let slot_keys: Vec<String> = registry
        .node_output_pools()
        .drain_at_the_helpers_teardown_with_nothing_held(sandbox.host_inner())
        .into_iter()
        .map(|released_slot| {
            let pool_slot_key = released_slot.pool_slot_key.clone();
            release_node_output_pool_slot(&sandbox, released_slot);
            pool_slot_key
        })
        .collect();
    assert!(!slot_keys.is_empty());
    for pool_slot_key in &slot_keys {
        assert!(
            state.registration_of(pool_slot_key).is_none(),
            "teardown left slot {pool_slot_key} registered"
        );
    }
}

/// A reused slot is handed off with an escalate scope held open on the same
/// thread — a hand-off that entered the gate would panic on the re-entry — while
/// growing the pool still enters it, and the pool is usable once the scope
/// closes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_reused_node_output_slot_skips_the_escalate_gate_and_growth_enters_it() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::rhi::pool_slot_key_of_surface_id;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!("gateless-reuse-test-{}", Uuid::new_v4().simple());
    let next_frame = |rotation_depth: u32| {
        next_node_output_frame_over_the_escalate_op(&sandbox, &registry, &pool_key, rotation_depth)
    };

    let first_frame = next_frame(1).expect("the first frame allocates its slot");
    let escalate_gate = sandbox.host_inner().escalate_gate();
    escalate_gate.enter();
    let reused_frame = next_frame(1);
    let growth_under_the_held_gate = catch_unwind(AssertUnwindSafe(|| next_frame(2)));
    escalate_gate.exit();

    let reused_frame = reused_frame.expect("a reuse hand-off completes while the gate is held");
    assert_eq!(
        pool_slot_key_of_surface_id(&reused_frame),
        pool_slot_key_of_surface_id(&first_frame),
        "with nothing held a depth-1 pool republishes its one slot"
    );
    assert_ne!(
        reused_frame, first_frame,
        "a republished slot names a new frame"
    );
    let Err(growth_panic) = growth_under_the_held_gate else {
        panic!("growing the pool must allocate inside the escalate scope");
    };
    let growth_panic_message = growth_panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| growth_panic.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(
        growth_panic_message.contains("EscalateGate::enter() called twice"),
        "growth panicked for a reason other than re-entering the gate: {growth_panic_message}"
    );

    let grown_frame = next_frame(2).expect("the pool grows once the scope closes");
    assert_ne!(
        pool_slot_key_of_surface_id(&grown_frame),
        pool_slot_key_of_surface_id(&first_frame)
    );

    release_everything_a_torn_down_helper_held(&sandbox, &registry);
    let refusal = next_frame(2).expect_err("a hand-off after teardown is refused");
    assert!(refusal.contains("torn down"), "got: {refusal}");
}

/// A producer's first frame, and the frame its pool grows for, are handed off
/// while the GPU is held back from running unrelated work: allocating a slot
/// submits nothing and waits for nothing on the device.
///
/// Red with the allocation behind an escalate that drains the device: the
/// hand-off waits until the held-back work is let go.
#[cfg(target_os = "linux")]
#[test]
fn growing_a_node_output_pool_waits_for_no_unrelated_gpu_work() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::rhi::pool_slot_key_of_surface_id;
    use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

    const FAR_PAST_TWO_SLOT_ALLOCATIONS: Duration = Duration::from_secs(5);

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let host_device = Arc::clone(&gpu.device().inner);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!("growth-beside-gpu-work-test-{}", Uuid::new_v4().simple());
    let gate = HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline");
    let mut unrelated_work =
        RhiCommandRecorder::new(&host_device, "work unrelated to the pool").expect("a recorder");

    let handed_off_while_held_back = std::thread::scope(|scope| {
        // Let go however this ends, before the scope joins the hand-offs.
        let gpu_held_back = GpuLetGoOnDrop::holding_back(&host_device, &gate);
        unrelated_work.begin().expect("begin");
        unrelated_work
            .host_inner_mut()
            .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
            .expect("the unrelated work is held back");
        let (handed_off, hand_offs) = mpsc::channel();
        scope.spawn(|| {
            let handed_off = handed_off;
            let frames = [1, 2].map(|rotation_depth| {
                next_node_output_frame_over_the_escalate_op(
                    &sandbox,
                    &registry,
                    &pool_key,
                    rotation_depth,
                )
            });
            let _ = handed_off.send(frames);
        });
        let while_held_back = hand_offs.recv_timeout(FAR_PAST_TWO_SLOT_ALLOCATIONS);
        gpu_held_back.let_go();
        while_held_back
    });
    unrelated_work
        .wait_for_completion()
        .expect("the unrelated work completes once let go");
    release_everything_a_torn_down_helper_held(&sandbox, &registry);

    let [first_frame, grown_frame] = handed_off_while_held_back
        .expect("the pool grows while unrelated GPU work is held back")
        .map(|frame| frame.expect("a frame is handed off"));
    assert_ne!(
        pool_slot_key_of_surface_id(&grown_frame),
        pool_slot_key_of_surface_id(&first_frame),
        "the second hand-off grew the pool"
    );
}

/// A node output pool whose frame size changes frees the old size's slots in
/// the shared texture pool once nothing holds them, rather than leaving them
/// allocated beside the new size's until the project stops.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_size_change_frees_the_old_sizes_slots_once_nothing_holds_them() {
    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};

    // Deeper than one release's scan of the shared pool observes, so the
    // flag alone frees only some of them and the sweep has to free the rest.
    const ROTATION_DEPTH: u32 = 16;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!("size-change-test-{}", Uuid::new_v4().simple());
    let next_frame_of_width = |width: u32| {
        next_node_output_frame_of_width_over_the_escalate_op(
            &sandbox,
            &registry,
            &pool_key,
            ROTATION_DEPTH,
            width,
        )
    };
    let allocated_texture_pool_slots =
        || sandbox.host_inner().texture_pool().stats().total_textures;

    for _ in 0..ROTATION_DEPTH {
        next_frame_of_width(64).expect("a frame of the old size");
    }
    assert_eq!(allocated_texture_pool_slots(), ROTATION_DEPTH as usize);

    next_frame_of_width(128).expect("the first frame of the new size");
    assert_eq!(
        allocated_texture_pool_slots(),
        1,
        "the old size's slots stayed allocated beside the new size's first"
    );
    #[cfg(target_os = "linux")]
    assert_eq!(
        sandbox
            .host_inner()
            .texture_pool()
            .slot_count_awaiting_destruction(),
        0,
        "the old size's slots were taken out of the pool and never destroyed"
    );

    release_everything_a_torn_down_helper_held(&sandbox, &registry);
}

/// A consumer in the parent holding a frame's resolved texture registration —
/// what an encoder or a kernel binding resolves — holds its slot: the producer
/// is handed another slot while it is held and the frame's id stays live.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_resolved_texture_registration_holds_its_node_output_slot_until_dropped() {
    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::rhi::pool_slot_key_of_surface_id;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!(
        "resolved-registration-hold-test-{}",
        Uuid::new_v4().simple()
    );
    let next_frame = || {
        next_node_output_frame_over_the_escalate_op(&sandbox, &registry, &pool_key, 1)
            .expect("the pool hands out a frame")
    };

    let held_frame = next_frame();
    let held_registration = sandbox
        .resolve_texture_registration_by_surface_id(&held_frame, None, 64, 32)
        .expect("the published frame resolves");

    let published_while_held = next_frame();
    assert_ne!(
        pool_slot_key_of_surface_id(&published_while_held),
        pool_slot_key_of_surface_id(&held_frame),
        "the slot of a frame whose registration is held was rehanded"
    );
    sandbox
        .host_inner()
        .refuse_a_retired_frame_id(&held_frame)
        .expect("a held frame's id stays live");

    drop(held_registration);
    let published_once_released = [next_frame(), next_frame()];
    assert!(
        published_once_released.iter().any(|published| {
            pool_slot_key_of_surface_id(published) == pool_slot_key_of_surface_id(&held_frame)
        }),
        "a released slot returns to the rotation: {published_once_released:?}"
    );

    release_everything_a_torn_down_helper_held(&sandbox, &registry);
}

/// A frame a reader still holds as its producer's helper is torn down — the
/// last frame a node downstream binds into each draw until the rebuilt
/// producer sends another — stays registered, so it still resolves; the first
/// hand-off in the project after the reader lets go releases it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_frame_held_across_its_producers_teardown_resolves_until_its_reader_lets_go() {
    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let torn_down_helper = EscalateHandleRegistry::new();
    let rebuilt_helper = EscalateHandleRegistry::new();
    let pool_key = format!("held-across-teardown-test-{}", Uuid::new_v4().simple());
    let resolve = |frame: &str| {
        sandbox
            .resolve_texture_registration_by_surface_id(frame, None, 64, 32)
            .map(drop)
    };
    let producers_awaiting_their_readers = || {
        sandbox
            .host_inner()
            .slots_outliving_their_producers()
            .producers_awaiting_their_readers()
    };

    let held_frame =
        next_node_output_frame_over_the_escalate_op(&sandbox, &torn_down_helper, &pool_key, 1)
            .expect("the pool hands out a frame");
    let held_registration = sandbox
        .resolve_texture_registration_by_surface_id(&held_frame, None, 64, 32)
        .expect("the published frame resolves");

    release_everything_a_torn_down_helper_held(&sandbox, &torn_down_helper);
    resolve(&held_frame).expect("a held frame resolves after its producer's teardown");
    assert_eq!(producers_awaiting_their_readers(), 1);

    next_node_output_frame_over_the_escalate_op(&sandbox, &rebuilt_helper, &pool_key, 1)
        .expect("the rebuilt helper's pool hands out a frame");
    assert_eq!(producers_awaiting_their_readers(), 1);
    resolve(&held_frame).expect("a frame still held stays registered across a hand-off");

    drop(held_registration);
    next_node_output_frame_over_the_escalate_op(&sandbox, &rebuilt_helper, &pool_key, 1)
        .expect("the rebuilt helper's pool hands out a frame");
    assert_eq!(producers_awaiting_their_readers(), 0);
    assert!(
        resolve(&held_frame).is_err(),
        "a frame nothing holds stayed registered after its producer's teardown"
    );

    release_everything_a_torn_down_helper_held(&sandbox, &rebuilt_helper);
}

/// A frame still held as its project stops is released with the stream, held
/// or not: every reader is gone with its node.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_frame_held_across_its_producers_teardown_is_released_as_its_project_stops() {
    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!("held-across-stop-test-{}", Uuid::new_v4().simple());
    let held_frame = next_node_output_frame_over_the_escalate_op(&sandbox, &registry, &pool_key, 1)
        .expect("the pool hands out a frame");
    let held_claim = sandbox
        .claim_surface_against_producer_reuse(&held_frame)
        .expect("a current frame is claimable");

    release_everything_a_torn_down_helper_held(&sandbox, &registry);
    let host = sandbox.host_inner();
    assert_eq!(
        host.slots_outliving_their_producers()
            .producers_awaiting_their_readers(),
        1
    );

    host.release_every_slot_outliving_its_producer();
    assert_eq!(
        host.slots_outliving_their_producers()
            .producers_awaiting_their_readers(),
        0
    );
    assert!(
        sandbox
            .resolve_texture_registration_by_surface_id(&held_frame, None, 64, 32)
            .is_err(),
        "a stopped project's frame stayed registered"
    );
    drop(held_claim);
}

/// A native consumer's claim on a node output frame holds its slot until the
/// claim drops, and a claim on a frame its pool already retired is refused as
/// recycled.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_claim_holds_its_node_output_frame_until_dropped_and_a_retired_frame_is_refused() {
    use uuid::Uuid;

    use super::super::release_everything_a_torn_down_helper_held;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::rhi::pool_slot_key_of_surface_id;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let pool_key = format!("native-claim-test-{}", Uuid::new_v4().simple());
    let next_frame = || {
        next_node_output_frame_over_the_escalate_op(&sandbox, &registry, &pool_key, 1)
            .expect("the pool hands out a frame")
    };

    let claimed_frame = next_frame();
    let claim = sandbox
        .claim_surface_against_producer_reuse(&claimed_frame)
        .expect("a current frame is claimable");
    let published_while_claimed = next_frame();
    assert_ne!(
        pool_slot_key_of_surface_id(&published_while_claimed),
        pool_slot_key_of_surface_id(&claimed_frame),
        "the slot of a claimed frame was rehanded"
    );
    sandbox
        .host_inner()
        .refuse_a_retired_frame_id(&claimed_frame)
        .expect("a claimed frame's id stays live");
    drop(claim);

    let unclaimed_frame = published_while_claimed;
    let _ = [next_frame(), next_frame()];
    let refusal = sandbox
        .claim_surface_against_producer_reuse(&unclaimed_frame)
        .err()
        .expect("a frame its pool retired is not claimable");
    assert!(
        matches!(refusal, crate::core::Error::SurfaceFrameRecycled { .. }),
        "got: {refusal}"
    );

    release_everything_a_torn_down_helper_held(&sandbox, &registry);
}

/// A slot allocated while the helper's teardown drained its pools is handed
/// back for release rather than added to a pool nothing drains again.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_slot_allocated_across_the_helpers_teardown_is_handed_back_for_release() {
    use super::super::super::acquisition::parse_texture_usages;
    use super::super::super::handle_escalate_op;
    use super::super::{
        NodeOutputFreshSlotHandOff, NodeOutputSlotDescriptor, NodeOutputTextureDescriptor,
        release_node_output_pool_slot,
    };
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
        EscalateRequest, EscalateResponse,
    };
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::rhi::TextureFormat;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let usage = vec!["texture_binding".to_string()];
    let descriptor = NodeOutputTextureDescriptor {
        width: 64,
        height: 32,
        format: TextureFormat::Rgba8Unorm,
        usage: parse_texture_usages(&usage).unwrap(),
    };
    let Some(EscalateResponse::Ok(allocated)) = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "req-fresh-slot".to_string(),
            width: descriptor.width,
            height: descriptor.height,
            format: descriptor.format.wire_name().to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage,
        }),
    ) else {
        panic!("the texture a fresh slot stands for was not allocated");
    };
    let registered_texture = registry
        .remove_handle(&allocated.handle_id)
        .expect("the allocation is registered");

    let mut pools = registry.node_output_pools();
    assert!(
        pools
            .drain_at_the_helpers_teardown_with_nothing_held(sandbox.host_inner())
            .is_empty()
    );
    let handed_off = pools.hand_off_a_fresh_slot(
        sandbox.host_inner(),
        "pool-torn-down-mid-allocation",
        &NodeOutputSlotDescriptor::Texture(descriptor),
        allocated.handle_id.clone(),
        registered_texture,
    );
    drop(pools);
    let NodeOutputFreshSlotHandOff::Refused {
        refusal,
        slot_owed_its_release: released_slot,
    } = handed_off
    else {
        panic!("a slot handed in after teardown was added to a pool");
    };
    assert!(refusal.to_string().contains("torn down"), "got: {refusal}");
    assert_eq!(released_slot.pool_slot_key, allocated.handle_id);
    release_node_output_pool_slot(&sandbox, released_slot);
}
