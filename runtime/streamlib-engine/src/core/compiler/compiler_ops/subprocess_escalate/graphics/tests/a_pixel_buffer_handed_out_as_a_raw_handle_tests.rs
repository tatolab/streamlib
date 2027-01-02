// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pixel buffer whose memory a helper hands out as a raw handle, which
//! native code writes with no wait on the GPU: the export is answered only
//! once the helper's lists copying out of it have completed, and every later
//! list of the helper copying out of it is answered only once its copy has.
//! The record of such pixel buffers holds each once, and only while the
//! helper holds it.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::{HELD_BACK_FOR, picture_whose_writes_signal};
use super::a_pixel_buffer_written_once_the_gpu_read_it_tests::{
    APictureFilledFromAPixelBuffer, a_list_copying_out_of, answered_while_held_back_or_once_let_go,
};
use super::batches_held_back_under_test::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, assert_the_batch_waited_on_the_gpu_while_held_back,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestOrderARawHandleExport, EscalateRequestReleaseHandle,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// The helper's ask that the engine order a raw-handle export of the pixel
/// buffer `surface_id` names.
fn ordering_the_raw_handle_export_of(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: &str,
    surface_id: &str,
) -> EscalateResponse {
    answered(
        sandbox,
        registry,
        EscalateRequest::OrderARawHandleExport(EscalateRequestOrderARawHandleExport {
            request_id: request_id.to_string(),
            surface_id: surface_id.to_string(),
            of_a_pixel_buffer: true,
        }),
    )
}

/// A list copying out of a pixel buffer, held back on the GPU and answered at
/// its submit: the pixel buffer's raw-handle export is not answered while the
/// GPU is held back from that copy, and is answered once it is let go. Once
/// exported, the next list copying out of it, held back too, waits on the GPU
/// before its reply rather than returning at its submit.
///
/// Mental-revert: hand a pixel buffer's raw handle out at once, as for a
/// surface with no writes to order, and the export is answered while the copy
/// out of it is held back; leave a list copying out of a pixel buffer handed
/// out as a raw handle answered at its submit, and the next list returns while
/// the GPU is held back.
#[test]
fn a_raw_handle_export_of_a_pixel_buffer_waits_for_the_copies_out_of_it_and_every_later_copy_waits()
{
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let filled =
        APictureFilledFromAPixelBuffer::registered(&sandbox, "picture-filled-before-an-export");
    let hold_the_next_list = || {
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
        gate
    };

    let gate = hold_the_next_list();
    let (exported_while_held_back, exported_once_let_go) = answered_while_held_back_or_once_let_go(
        &host_device,
        &gate,
        HELD_BACK_FOR,
        || {
            let filling = answered(
                &sandbox,
                &filled.registry,
                filled.filling(
                    "filled-before-the-export",
                    "picture-filled-before-an-export",
                ),
            );
            assert!(
                matches!(filling, EscalateResponse::Ok(_)),
                "the copy out of the pixel buffer: {filling:?}"
            );
        },
        || {
            ordering_the_raw_handle_export_of(
                &sandbox,
                &filled.registry,
                "exported-while-a-copy-reads",
                &filled.pixel_buffer_surface_id,
            )
        },
    );
    assert!(
        exported_while_held_back.is_none(),
        "the pixel buffer's raw handle was handed out while the GPU was held back from copying \
         out of it: a write through it would land before the copy read it: \
         {exported_while_held_back:?}"
    );
    assert!(
        matches!(exported_once_let_go, Some(EscalateResponse::Ok(_))),
        "{exported_once_let_go:?}"
    );

    let gate = hold_the_next_list();
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let filled_after_the_export = answered(
        &sandbox,
        &filled.registry,
        filled.filling("filled-after-the-export", "picture-filled-before-an-export"),
    );
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    assert_the_batch_waited_on_the_gpu_while_held_back(
        filled_after_the_export,
        "the list copying out of a pixel buffer handed out as a raw handle returned before the \
         GPU copied out of it",
    );
}

/// Over a long run of frames, each checked out, handed out as a raw handle
/// twice, copied out of by a list and let go of, the helper's record holds
/// each frame once and only while it is checked out: it does not grow with
/// the run, and the list copying out of the frame still checked out, which
/// prunes the record against the live check-outs, keeps its wait.
///
/// Mental-revert: note a pixel buffer again at each export, or keep a frame
/// the helper let go of, and the record grows with the run; prune the frame
/// still checked out, and the list is answered at its submit, naming the
/// frame the GPU reads after its reply.
#[test]
fn the_record_of_pixel_buffers_handed_out_as_raw_handles_holds_only_those_still_held() {
    const FRAMES_IN_THE_RUN: usize = 32;
    const PICTURE: &str = "picture-copied-into-from-each-frame";
    let gpu = a_gpu();
    let live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, PICTURE);
    let registry = EscalateHandleRegistry::new();
    let check_out_leases = live_service.check_out_leases();
    let holder = check_out_leases.mint_holder_id();
    let mut largest_record = 0;
    for frame in 0..FRAMES_IN_THE_RUN {
        let (frame_id, _pixel_buffer) = sandbox
            .host_inner()
            .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
            .expect("a pixel buffer frame");
        let surface_id = frame_id.to_string();
        check_out_leases
            .record_check_out_lease(&surface_id, holder)
            .expect("the frame checks out");
        for export in 0..2 {
            let exported = ordering_the_raw_handle_export_of(
                &sandbox,
                &registry,
                &format!("export-{frame}-{export}"),
                &surface_id,
            );
            assert!(matches!(exported, EscalateResponse::Ok(_)), "{exported:?}");
        }
        let copied = answered(
            &sandbox,
            &registry,
            a_list_copying_out_of(&format!("copy-{frame}"), &surface_id, PICTURE),
        );
        let EscalateResponse::Ok(copied) = copied else {
            panic!("the list copying out of the frame failed: {copied:?}");
        };
        assert!(
            copied
                .pixel_buffers_read_after_the_reply
                .as_ref()
                .is_none_or(|read_after| read_after.is_empty()),
            "the list copying out of a frame still checked out and handed out as a raw handle \
             was answered at its submit: {:?}",
            copied.pixel_buffers_read_after_the_reply
        );
        let held = registry.hold_the_helper_buffers();
        assert!(
            held.is_a_pixel_buffer_handed_out_as_a_raw_handle(&surface_id),
            "the frame handed out as a raw handle is not noted"
        );
        largest_record = largest_record.max(held.count_of_buffers_written_outside_the_engine());
        drop(held);
        check_out_leases
            .release_one_check_out_lease(&surface_id, holder)
            .expect("the check-out is let go");
    }
    assert_eq!(
        largest_record, 1,
        "the record held more than the one frame the helper held as it was handed out"
    );
}

/// A one-off pixel buffer the helper acquired and handed out as a raw handle
/// is forgotten by the record once the helper releases it.
///
/// Mental-revert: leave a released one-off in the record, and it is still
/// noted once the helper lets go of it.
#[test]
fn a_released_one_off_pixel_buffer_is_forgotten_by_the_record_of_raw_handle_exports() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let acquired = answered(
        &sandbox,
        &registry,
        EscalateRequest::AcquirePixelBuffer(EscalateRequestAcquirePixelBuffer {
            request_id: "acquire-the-one-off".to_string(),
            format: "rgba32".to_string(),
            width: SIDE,
            height: SIDE,
        }),
    );
    let EscalateResponse::Ok(acquired) = acquired else {
        panic!("acquiring the one-off pixel buffer failed: {acquired:?}");
    };
    let surface_id = acquired.handle_id;
    let exported =
        ordering_the_raw_handle_export_of(&sandbox, &registry, "export-the-one-off", &surface_id);
    let noted_once_exported = registry
        .hold_the_helper_buffers()
        .is_a_pixel_buffer_handed_out_as_a_raw_handle(&surface_id);

    let released = answered(
        &sandbox,
        &registry,
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "release-the-one-off".to_string(),
            handle_id: surface_id.clone(),
        }),
    );
    let held = registry.hold_the_helper_buffers();

    assert!(matches!(exported, EscalateResponse::Ok(_)), "{exported:?}");
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(noted_once_exported, "the exported one-off is not noted");
    assert!(
        !held.is_a_pixel_buffer_handed_out_as_a_raw_handle(&surface_id),
        "the released one-off is still noted handed out as a raw handle"
    );
    assert_eq!(held.count_of_buffers_written_outside_the_engine(), 0);
}
