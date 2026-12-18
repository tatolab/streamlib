// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture whose memory a helper hands out as a raw handle, whose reader
//! waits on nothing the engine signals: the export is answered only once the
//! texture's submitted writes completed, and every later batch writing it is
//! answered only once its write has.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, assert_the_batch_waited_on_the_gpu_while_held_back,
    drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestOrderARawHandleExport;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SURFACE_ID: &str = "exported-as-a-raw-handle";

/// The helper's ask that the engine order a raw-handle export of the texture.
fn ordering_its_raw_handle_export(sandbox: &GpuContextLimitedAccess) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        &EscalateHandleRegistry::new(),
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::OrderARawHandleExport(EscalateRequestOrderARawHandleExport {
            request_id: "export".to_string(),
            surface_id: SURFACE_ID.to_string(),
            of_a_pixel_buffer: false,
        }),
    )
    .expect("must produce a response")
}

/// A texture drawn by a batch held back on the GPU and handed off at its
/// submit: its raw-handle export is refused while the GPU is held, once the
/// engine's wait for its writes runs out, and answered once let go. Once
/// exported, the next batch drawing it, held back too, waits on the GPU
/// before its reply rather than returning at its submit.
#[test]
fn a_raw_handle_export_waits_for_the_textures_writes_and_every_later_batch_writing_it_waits() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);

    let hold_the_next_batch = || {
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
        gate
    };
    let gate = hold_the_next_batch();
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    let before_the_export = draw(
        &sandbox,
        &registry,
        drawing_into("frame-1", &frames[0], SURFACE_ID),
    );
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let exported_while_held_back = ordering_its_raw_handle_export(&sandbox);
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let exported_once_let_go = ordering_its_raw_handle_export(&sandbox);

    assert!(
        matches!(before_the_export, EscalateResponse::Ok(_)),
        "{before_the_export:?}"
    );
    assert!(
        matches!(exported_while_held_back, EscalateResponse::Err(_)),
        "the raw handle was handed out while the GPU was held back from drawing the texture: \
         its reader would read it before it is drawn"
    );
    assert!(
        matches!(exported_once_let_go, EscalateResponse::Ok(_)),
        "{exported_once_let_go:?}"
    );

    let gate = hold_the_next_batch();
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let after_the_export = draw(
        &sandbox,
        &registry,
        drawing_into("frame-2", &frames[1], SURFACE_ID),
    );
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    assert_the_batch_waited_on_the_gpu_while_held_back(
        after_the_export,
        "the batch drawing a texture handed out as a raw handle returned before the GPU drew it",
    );
}

/// A texture handed out as a raw handle while a batch drawing it is being
/// submitted, after the batch gathered what it writes and before it recorded
/// its completion value: the batch still waits on the GPU before its reply, so
/// either the export waits for the batch's value or the batch for its own
/// write.
#[test]
fn a_raw_handle_export_landing_as_a_batch_drawing_the_texture_submits_has_the_batch_wait() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let completion_timeline = Arc::clone(
        host.producer_registered_texture_for_surface_id(SURFACE_ID)
            .expect("the texture is registered")
            .completion_timeline()
            .expect("the texture is registered with a completion timeline"),
    );
    host.run_once_the_next_pass_list_is_submitted(move || {
        completion_timeline.note_it_was_exported_as_a_raw_handle();
    });

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let drawn_as_it_was_exported = draw(
        &sandbox,
        &registry,
        drawing_into("frame-1", &frames[0], SURFACE_ID),
    );
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    assert_the_batch_waited_on_the_gpu_while_held_back(
        drawn_as_it_was_exported,
        "the batch drawing a texture exported as a raw handle while it was submitted returned \
         before the GPU drew it",
    );
}
