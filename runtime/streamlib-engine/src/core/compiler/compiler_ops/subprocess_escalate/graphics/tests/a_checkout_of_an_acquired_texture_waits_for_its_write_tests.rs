// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A checkout of a texture a helper acquired is held by the Mach surface-share
//! service until the helper's batch writing it, submitted before the checkout,
//! has completed.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use streamlib_surface_client::SurfaceShareMachServiceConnection;

use super::batches_held_back_under_test::{SIDE, drawing_into, kernels_drawing_frames};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop;

/// How long the checkout is watched to stay unanswered while the GPU is held
/// back.
const WATCHED_FOR: Duration = Duration::from_millis(100);
const ANSWERED_WITHIN: Duration = Duration::from_secs(10);

fn a_texture_acquired(
    sandbox: &GpuContextLimitedAccess,
    registry: &Arc<EscalateHandleRegistry>,
) -> String {
    let acquired = answered(
        sandbox,
        registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "acquired-texture".to_string(),
            width: SIDE,
            height: SIDE,
            format: TextureFormat::Rgba8Unorm.wire_name().to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec!["render_attachment".to_string(), "copy_src".to_string()],
        }),
    );
    match acquired {
        EscalateResponse::Ok(acquired) => acquired.handle_id,
        refused => panic!("acquire_texture was refused: {refused:?}"),
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_checkout_of_an_acquired_texture_is_held_until_the_batch_writing_it_completes() {
    let sandbox = a_gpu_sandbox();
    let service = LiveSurfaceShareServiceForATest::wired_into(sandbox.host_inner());
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let texture_surface_id = a_texture_acquired(&sandbox, &registry);
    let frame_kernel_ids = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let service_name = service
        .address_a_consumer_process_connects_to()
        .to_string_lossy()
        .into_owned();
    let reader = SurfaceShareMachServiceConnection::connect(&service_name, ANSWERED_WITHIN)
        .expect("this process connects to its own service");

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    let a_write_was_submitted = || {
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&texture_surface_id)
            .expect("the acquired texture is registered")
            .completion_timeline()
            .expect("an acquired texture carries a completion timeline")
            .latest_submitted_write()
            .is_some()
    };
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let (while_held_back, once_let_go, drawn) = std::thread::scope(|scope| {
        let drawing = scope.spawn(|| {
            draw(
                &sandbox,
                &registry,
                drawing_into("frame-1", &frame_kernel_ids[0], &texture_surface_id),
            )
        });
        let gave_up_at = Instant::now() + ANSWERED_WITHIN;
        while !a_write_was_submitted() {
            assert!(
                Instant::now() < gave_up_at,
                "the batch writing the texture never reached the queue"
            );
            std::thread::yield_now();
        }
        let (answers, answer) = mpsc::channel();
        let check_out = serde_json::json!({"op": "check_out", "surface_id": texture_surface_id});
        scope.spawn(move || {
            let answered = reader
                .send_request_with_ports(&check_out, Vec::new())
                .map(|(answer, ports)| (answer, ports.len()));
            let _ = answers.send(answered);
        });
        let while_held_back = answer.recv_timeout(WATCHED_FOR);
        gpu.let_go();
        let once_let_go = answer.recv_timeout(ANSWERED_WITHIN);
        let drawn = drawing.join().expect("the drawing thread returns");
        (while_held_back, once_let_go, drawn)
    });
    gpu.drain();
    service.stop();

    assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");
    assert!(
        while_held_back.is_err(),
        "the texture was handed out while the GPU was held back from drawing it: \
         {while_held_back:?}"
    );
    let (checked_out, ports) = once_let_go
        .expect("the checkout is answered once the batch completes")
        .expect("the checkout's round trip");
    assert!(checked_out.get("error").is_none(), "{checked_out}");
    assert_eq!(
        checked_out[streamlib_surface_client::SURFACE_SHARE_A_HELPER_ACQUIRED_IT_TO_WRITE_FIELD],
        true,
        "a renderer of the helper that acquired the texture may draw into it: {checked_out}"
    );
    assert!(
        ports >= 1,
        "the checkout carried no IOSurface: {checked_out}"
    );
}
