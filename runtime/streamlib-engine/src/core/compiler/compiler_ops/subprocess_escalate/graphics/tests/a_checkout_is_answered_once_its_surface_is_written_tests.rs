// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reader that checks a surface out, with no frame descriptor naming the
//! value its write signals, is answered by the surface-share service only once
//! every write of the surface submitted before the checkout has completed.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::note_each_frame_names_its_completion_value;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::context::SurfaceStore;
use crate::core::rhi::TextureDescriptor;
use crate::host_rhi::HostSurfaceStoreExt as _;
use crate::linux::surface_share::{SurfaceShareState, UnixSocketSurfaceService};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
/// How long the test watches the checkout while the GPU stays held back.
const HELD_BACK_FOR: Duration = Duration::from_millis(100);
const SURFACE_ID: &str = "checked-out-picture";

/// A picture registered with a completion timeline and with the surface-share
/// service answering from this engine's GPU context; a batch drawing frame 2
/// over frame 1 is held back on the GPU and hands it off at its submit. A
/// reader checking the picture out over the socket, as a helper whose claim
/// table read failed does, is still waiting while the GPU is held, and is
/// answered once it is let go, with frame 2 drawn.
#[test]
fn a_checkout_of_a_picture_whose_write_is_held_back_is_answered_once_it_is_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let picture = sandbox
        .host_inner()
        .device()
        .create_texture_opaque_fd_export(&descriptor)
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
            )?;
            note_each_frame_names_its_completion_value(full.host_inner(), SURFACE_ID);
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
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (answered_while_held_back, answered) = std::thread::scope(|scope| {
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let frame_2_drawn = drawing("frame-2", &frame_2);
        assert!(
            matches!(frame_2_drawn, EscalateResponse::Ok(_)),
            "{frame_2_drawn:?}"
        );
        let checkout = scope.spawn(|| {
            streamlib_surface_client::check_out_surface_on_surface_share(&reader, SURFACE_ID)
                .map(|_| ())
        });
        let held_since = Instant::now();
        while !checkout.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let answered_while_held_back = checkout.is_finished();
        gpu.let_go();
        let answered = checkout.join().expect("the checkout's thread");
        gpu.drain();
        (answered_while_held_back, answered)
    });

    answered.expect("the checkout is answered");
    assert!(
        !answered_while_held_back,
        "the checkout was answered while the GPU was held back from drawing the picture: its \
         reader would read the frame before"
    );
    let pixels_not_frame_2 = every_pixel_of(&sandbox, &picture, SIDE)
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] != 2)
        .count();
    assert_eq!(pixels_not_frame_2, 0, "the picture does not hold frame 2");
}
