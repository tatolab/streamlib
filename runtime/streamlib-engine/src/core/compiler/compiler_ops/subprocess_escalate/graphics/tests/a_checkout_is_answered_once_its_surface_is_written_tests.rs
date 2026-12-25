// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reader that checks a surface out, with no frame descriptor naming the
//! value its write signals, is answered by the surface-share service only once
//! every write of the surface submitted before the checkout has completed.

use std::sync::Arc;
use std::time::Duration;

use super::textures_acquired_under_test::{
    ANOTHER_HELPERS_PROCESS_ID, a_texture_acquired_by_the_helper,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::context::SurfaceStore;
use crate::core::rhi::TextureDescriptor;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::host_rhi::HostSurfaceStoreExt as _;
use crate::linux::surface_share::{SurfaceShareState, UnixSocketSurfaceService};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
/// The bound on the engine's wait for the picture's writes while the GPU is
/// held back from drawing it, so the checkout is seen refused before the test
/// lets the GPU go.
const A_CHECKOUT_WAITS_AT_MOST_WHILE_HELD_BACK: Duration = Duration::from_millis(200);
const SURFACE_ID: &str = "checked-out-picture";

/// A picture registered with a completion timeline and with the surface-share
/// service answering from this engine's GPU context; a batch drawing frame 2
/// over frame 1 is held back on the GPU and hands it off at its submit. A
/// reader checking the picture out over the socket, as a helper whose claim
/// table read failed does, is refused once the engine's wait for frame 2 runs
/// out while the GPU is held, and is answered once it is let go, with frame 2
/// drawn and the layout frame 2 left the picture in.
#[test]
fn a_checkout_of_a_picture_whose_write_is_held_back_is_answered_once_it_is_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let picture = sandbox
        .host_inner()
        .device()
        .create_texture_exported_as_an_opaque_handle(&descriptor)
        .expect("an OPAQUE_FD render target");
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a completion timeline"),
    );
    sandbox
        .escalate(|full| {
            full.register_texture_with_completion_timeline(
                SURFACE_ID,
                picture.clone(),
                Some(Arc::clone(&completion_timeline)),
            );
            Ok(())
        })
        .expect("the picture registers");

    let socket_directory = crate::core::test_support::a_temporary_directory_at_owner_only_mode()
        .expect("a directory for the test socket");
    let socket_path = socket_directory.path().join("surface-share.sock");
    let state = SurfaceShareState::new();
    state.reach_the_engine_gpu(Arc::new(sandbox.host_inner().clone()));
    let mut service = UnixSocketSurfaceService::new(state, socket_path.clone());
    service.start().expect("the surface-share service starts");
    let engine_surface_store = SurfaceStore::new(
        socket_path.to_string_lossy().into_owned(),
        "engine:checked-out-picture".to_string(),
    );
    engine_surface_store
        .connect()
        .expect("the engine's store connects");
    engine_surface_store
        .register_texture(
            SURFACE_ID,
            &picture,
            None,
            None,
            streamlib_consumer_rhi::VulkanLayout::UNDEFINED,
        )
        .expect("the picture registers with the service");
    let reader = streamlib_surface_client::connect_to_surface_share_socket(&socket_path)
        .expect("the reader connects");

    let registry = EscalateHandleRegistry::new();
    let kernel_drawing = |frame_number: u8| {
        register_graphics_kernel_or_panic(
            &sandbox,
            &registry,
            register_from_slang(
                &format!("checked-out-frame-{frame_number}"),
                &frame_number_fragment_slang(frame_number),
            ),
        )
        .handle_id
    };
    let (frame_1, frame_2) = (kernel_drawing(1), kernel_drawing(2));
    let drawing = |request_id: &str, kernel_id: &str| {
        let mut run = make_run_req(request_id, kernel_id, SURFACE_ID);
        run.wire_draw.extent_width = SIDE;
        run.wire_draw.extent_height = SIDE;
        draw(&sandbox, &registry, run)
    };
    assert!(matches!(
        drawing("frame-1", &frame_1),
        EscalateResponse::Ok(_)
    ));

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let frame_2_drawn = drawing("frame-2", &frame_2);
    assert!(
        matches!(frame_2_drawn, EscalateResponse::Ok(_)),
        "{frame_2_drawn:?}"
    );
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_CHECKOUT_WAITS_AT_MOST_WHILE_HELD_BACK));
    let checked_out_while_held_back =
        streamlib_surface_client::check_out_surface_on_surface_share(&reader, SURFACE_ID)
            .map(|_| ());
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let (answer, answered_fds) = streamlib_surface_client::send_request_with_fds(
        &reader,
        &serde_json::json!({"op": "check_out", "surface_id": SURFACE_ID}),
        &[],
        streamlib_surface_client::MAX_SCM_RIGHTS_FDS,
    )
    .expect("the checkout's round trip");
    for fd in answered_fds {
        unsafe { libc::close(fd) };
    }
    gpu.drain();

    let refusal = checked_out_while_held_back
        .expect_err("the checkout was answered while the GPU was held back from drawing the picture: its reader would read the frame before");
    assert!(
        refusal.contains("is not handed out before its writes complete"),
        "the checkout held back was refused for another reason: {refusal}"
    );
    assert!(answer.get("error").is_none(), "{answer:?}");
    let layout_frame_2_left = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(SURFACE_ID)
        .expect("the picture is registered")
        .current_layout();
    assert_ne!(
        layout_frame_2_left,
        streamlib_consumer_rhi::VulkanLayout::UNDEFINED
    );
    assert_eq!(
        answer
            .get("current_image_layout")
            .and_then(|layout| layout.as_i64()),
        Some(i64::from(layout_frame_2_left.0)),
        "the checkout answered a layout other than the one frame 2, the write it waited for, \
         left the picture in: {answer:?}"
    );
    let pixels_not_frame_2 = every_pixel_of(&sandbox, &picture, SIDE)
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] != 2)
        .count();
    assert_eq!(pixels_not_frame_2, 0, "the picture does not hold frame 2");

    let checked_out =
        streamlib_surface_client::check_out_texture_on_surface_share(&reader, SURFACE_ID)
            .expect("the picture is checked out");
    assert_eq!(
        checked_out.the_process_asking_acquired_it_to_write,
        Some(false),
        "a reader that only checks the picture out is told it may not draw into it"
    );
}

/// A texture acquired by the helper this process stands for, and one acquired
/// by another helper, each checked out from this process.
///
/// Fail-without-fix: state whether any helper acquired the surface, and this
/// process is told it may draw into the other helper's.
#[test]
fn only_the_helper_that_acquired_a_texture_is_told_it_may_draw_into_it() {
    let sandbox = a_gpu_sandbox();
    let gpu = sandbox.host_inner();
    // An acquired texture carries a completion timeline only where one exports.
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.device().inner.supports_semaphore_export(),
    ) {
        return;
    }
    let service = LiveSurfaceShareServiceForATest::wired_into(gpu);
    service.state.reach_the_engine_gpu(Arc::new(gpu.clone()));
    let registry = EscalateHandleRegistry::new();
    let reader = streamlib_surface_client::connect_to_surface_share_socket(std::path::Path::new(
        service.address_a_consumer_process_connects_to(),
    ))
    .expect("this process connects to the service");
    let this_process_may_draw_into_one_acquired_by = |helper_process_id: u32| {
        let surface_id = a_texture_acquired_by_the_helper(&sandbox, &registry, helper_process_id);
        streamlib_surface_client::check_out_texture_on_surface_share(&reader, &surface_id)
            .expect("the texture is checked out")
            .the_process_asking_acquired_it_to_write
    };

    assert_eq!(
        this_process_may_draw_into_one_acquired_by(std::process::id()),
        Some(true)
    );
    assert_eq!(
        this_process_may_draw_into_one_acquired_by(ANOTHER_HELPERS_PROCESS_ID),
        Some(false),
        "a helper is told it may draw into the texture another one acquired"
    );
    drop(reader);
    service.stop();
}
