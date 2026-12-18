// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list copying out of a pixel buffer, held back on the GPU: it is answered
//! at its submit, naming the pixel buffer the GPU reads after its reply, and
//! the helper's wait for those reads, which its write of the pixel buffer
//! sends first, is answered only once the GPU has copied.

use std::sync::Arc;
use std::time::Duration;

use super::a_picture_handed_off_at_its_submit_tests::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, HELD_BACK_FOR, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestWaitForTheGpuReadsOfAPixelBuffer;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// A pixel buffer and a picture with a completion timeline it fills, and a
/// helper's request copying the one into the other.
struct APictureFilledFromAPixelBuffer {
    _picture: crate::core::context::PooledTextureHandle,
    pixel_buffer_surface_id: String,
    _pixel_buffer: crate::core::rhi::PixelBuffer,
    registry: Arc<EscalateHandleRegistry>,
}

impl APictureFilledFromAPixelBuffer {
    fn registered(sandbox: &GpuContextLimitedAccess, picture_surface_id: &str) -> Self {
        let (picture, _) = picture_whose_writes_signal(sandbox, picture_surface_id);
        let (pixel_buffer_frame_id, pixel_buffer) = sandbox
            .host_inner()
            .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
            .expect("a pixel buffer the picture is filled from");
        Self {
            _picture: picture,
            pixel_buffer_surface_id: pixel_buffer_frame_id.to_string(),
            _pixel_buffer: pixel_buffer,
            registry: EscalateHandleRegistry::new(),
        }
    }

    /// The list of a copy alone out of the pixel buffer into the picture.
    fn filling(&self, request_id: &str, picture_surface_id: &str) -> EscalateRequest {
        let mut batch = batch_under_test_of(request_id, Vec::new());
        batch.copies_after_the_draws.push(CopyUnderTest {
            source_surface_id: self.pixel_buffer_surface_id.clone(),
            destination_surface_id: picture_surface_id.to_string(),
        });
        frame_program_of(batch)
    }

    /// The wait for the GPU's reads of the pixel buffer a write of it sends.
    fn waiting_for_the_reads(&self, request_id: &str) -> EscalateRequest {
        EscalateRequest::WaitForTheGpuReadsOfAPixelBuffer(
            EscalateRequestWaitForTheGpuReadsOfAPixelBuffer {
                request_id: request_id.to_string(),
                surface_id: self.pixel_buffer_surface_id.clone(),
            },
        )
    }
}

/// A list of a copy alone out of a pixel buffer into a picture with a
/// completion timeline is answered at its submit while the GPU is held back,
/// waiting on the GPU for nothing, and its reply names the pixel buffer the
/// GPU reads after it: the helper's write of the pixel buffer waits for that
/// read instead.
///
/// Mental-revert: wait on a list copying out of a pixel buffer before its
/// reply, and the copy held back is refused once its wait runs out.
#[test]
fn a_list_of_a_copy_alone_out_of_a_pixel_buffer_is_answered_at_its_submit() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let filled =
        APictureFilledFromAPixelBuffer::registered(&sandbox, "picture-filled-at-its-submit");

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let while_held_back = answered(
        &sandbox,
        &filled.registry,
        filled.filling("filled-at-its-submit", "picture-filled-at-its-submit"),
    );
    let waited_while_held_back =
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    let EscalateResponse::Ok(reply) = while_held_back else {
        panic!(
            "the copy out of a pixel buffer was not answered at its submit: {while_held_back:?}"
        );
    };
    assert_eq!(
        waited_while_held_back, 0,
        "the copy out of a pixel buffer waited on the GPU"
    );
    assert_eq!(
        reply.pixel_buffers_read_after_the_reply,
        Some(vec![filled.pixel_buffer_surface_id.clone()]),
        "the reply does not name the pixel buffer the GPU reads after it"
    );
}

/// How long a wait for a pixel buffer's reads is given to answer once the GPU
/// is let go.
const A_WAIT_FOR_THE_READS_ANSWERS_ONCE_LET_GO_WITHIN: Duration = Duration::from_secs(10);

/// The helper's wait for the GPU's reads of a pixel buffer, sent once a list
/// copying out of it was answered at its submit, is not answered while the GPU
/// is held back from that copy, and is answered once it is let go; a second
/// wait, the reads seen complete, is answered at once.
///
/// Mental-revert: answer the wait without noting the list's read of the pixel
/// buffer, or without waiting on it, and the wait is answered while the copy
/// is held back.
#[test]
fn a_wait_for_the_reads_of_a_pixel_buffer_is_answered_once_the_gpu_has_copied_out_of_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let filled =
        APictureFilledFromAPixelBuffer::registered(&sandbox, "picture-filled-then-written");

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let (answered_while_held_back, once_let_go) = std::thread::scope(|scope| {
        // Dropped before the scope joins the wait's thread, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let filling = answered(
            &sandbox,
            &filled.registry,
            filled.filling("filled-then-written", "picture-filled-then-written"),
        );
        assert!(
            matches!(filling, EscalateResponse::Ok(_)),
            "the copy out of the pixel buffer: {filling:?}"
        );
        let (answer_sent, answer) = std::sync::mpsc::channel();
        let (sandbox, filled) = (&sandbox, &filled);
        scope.spawn(move || {
            let _ = answer_sent.send(answered(
                sandbox,
                &filled.registry,
                filled.waiting_for_the_reads("written-while-held-back"),
            ));
        });
        let answered_while_held_back = answer.recv_timeout(HELD_BACK_FOR).ok();
        gpu.let_go();
        let once_let_go = answered_while_held_back.is_none().then(|| {
            answer
                .recv_timeout(A_WAIT_FOR_THE_READS_ANSWERS_ONCE_LET_GO_WITHIN)
                .expect("the wait is answered once the GPU is let go")
        });
        gpu.drain();
        (answered_while_held_back, once_let_go)
    });

    assert!(
        answered_while_held_back.is_none(),
        "the wait for the pixel buffer's reads was answered while the GPU was held back from          copying out of it: {answered_while_held_back:?}"
    );
    assert!(
        matches!(once_let_go, Some(EscalateResponse::Ok(_))),
        "{once_let_go:?}"
    );
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let seen_complete = answered(
        &sandbox,
        &filled.registry,
        filled.waiting_for_the_reads("written-again"),
    );
    assert!(
        matches!(seen_complete, EscalateResponse::Ok(_)),
        "{seen_complete:?}"
    );
    assert_eq!(
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before,
        0,
        "a wait for reads already seen complete waited on the GPU"
    );
}
