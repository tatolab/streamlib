// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list copying out of a pixel buffer, held back on the GPU: it is answered
//! at its submit, naming the pixel buffer the GPU reads after its reply, and
//! the helper's wait for those reads, which its write of the pixel buffer
//! sends first, is answered only once the GPU has copied; an engine
//! write-back into the pixel buffer lands only after the copy too. A tick of
//! a retained program copying out of one is answered at its submit as well,
//! unless it reads more pixel buffers than its answer names.

use std::sync::Arc;
use std::time::Duration;

use super::a_picture_handed_off_at_its_submit_tests::{HELD_BACK_FOR, picture_whose_writes_signal};
use super::batches_held_back_under_test::A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER;
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, a_copy, a_delta_of, a_program, a_surface,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestWaitForTheGpuReadsOfAPixelBuffer;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::SurfaceExportStagingResidency;
use crate::iceoryx2::{
    FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ, FrameProgramTickAnswered, FrameProgramTickOutcome,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

pub(super) const SIDE: u32 = 64;

/// A pixel buffer and a picture with a completion timeline it fills, and a
/// helper's request copying the one into the other.
pub(super) struct APictureFilledFromAPixelBuffer {
    pub(super) picture: crate::core::context::PooledTextureHandle,
    pub(super) pixel_buffer_surface_id: String,
    pub(super) pixel_buffer: crate::core::rhi::PixelBuffer,
    pub(super) registry: Arc<EscalateHandleRegistry>,
}

impl APictureFilledFromAPixelBuffer {
    pub(super) fn registered(sandbox: &GpuContextLimitedAccess, picture_surface_id: &str) -> Self {
        let (picture, _) = picture_whose_writes_signal(sandbox, picture_surface_id);
        let (pixel_buffer_frame_id, pixel_buffer) = sandbox
            .host_inner()
            .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
            .expect("a pixel buffer the picture is filled from");
        Self {
            picture,
            pixel_buffer_surface_id: pixel_buffer_frame_id.to_string(),
            pixel_buffer,
            registry: EscalateHandleRegistry::new(),
        }
    }

    /// The list of a copy alone out of the pixel buffer into the picture.
    pub(super) fn filling(&self, request_id: &str, picture_surface_id: &str) -> EscalateRequest {
        a_list_copying_out_of(
            request_id,
            &self.pixel_buffer_surface_id,
            picture_surface_id,
        )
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

    /// Every byte of the pixel buffer set to `stamp` through its own mapping.
    fn stamp_every_byte_of_the_pixel_buffer(&self, stamp: u8) {
        self.pixel_buffer
            .write_this_plane_from(0, &vec![stamp; (SIDE * SIDE * 4) as usize])
            .expect("the pixel buffer is written through its mapping");
    }
}

/// The list of a copy alone out of the pixel buffer `pixel_buffer_surface_id`
/// names into the picture `picture_surface_id` names.
pub(super) fn a_list_copying_out_of(
    request_id: &str,
    pixel_buffer_surface_id: &str,
    picture_surface_id: &str,
) -> EscalateRequest {
    let mut batch = batch_under_test_of(request_id, Vec::new());
    batch.copies_after_the_draws.push(CopyUnderTest {
        source_surface_id: pixel_buffer_surface_id.to_string(),
        destination_surface_id: picture_surface_id.to_string(),
    });
    frame_program_of(batch)
}

/// How long the GPU is held back for an answer that is to come meanwhile: it lets go as the
/// answer comes, so a machine busy with other tests gets the time it needs.
const HELD_BACK_UNTIL_ANSWERED_OR_FOR: Duration = Duration::from_secs(10);

/// How long an answer is given to arrive once the GPU is let go.
const ANSWERED_ONCE_LET_GO_WITHIN: Duration = Duration::from_secs(10);

/// What `run` answers on a thread of its own, started once the GPU is held
/// back behind `gate` and `before_it` has run: the answer that arrived while
/// the GPU was held back, for at most `held_back_for`, or else the one that arrived
/// once it was let go.
pub(super) fn answered_while_held_back_or_once_let_go<Answer: Send>(
    host_device: &crate::vulkan::rhi::HostVulkanDevice,
    gate: &HostVulkanTimelineSemaphore,
    held_back_for: Duration,
    before_it: impl FnOnce(),
    run: impl FnOnce() -> Answer + Send,
) -> (Option<Answer>, Option<Answer>) {
    std::thread::scope(|scope| {
        // Dropped before the scope joins the run's thread, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(host_device, gate);
        before_it();
        let (answer_sent, answer) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let _ = answer_sent.send(run());
        });
        let answered_while_held_back = answer.recv_timeout(held_back_for).ok();
        gpu.let_go();
        let once_let_go = answered_while_held_back.is_none().then(|| {
            answer
                .recv_timeout(ANSWERED_ONCE_LET_GO_WITHIN)
                .expect("the run is answered once the GPU is let go")
        });
        gpu.drain();
        (answered_while_held_back, once_let_go)
    })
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
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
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
    let (answered_while_held_back, once_let_go) = answered_while_held_back_or_once_let_go(
        &host_device,
        &gate,
        HELD_BACK_FOR,
        || {
            let filling = answered(
                &sandbox,
                &filled.registry,
                filled.filling("filled-then-written", "picture-filled-then-written"),
            );
            assert!(
                matches!(filling, EscalateResponse::Ok(_)),
                "the copy out of the pixel buffer: {filling:?}"
            );
        },
        || {
            answered(
                &sandbox,
                &filled.registry,
                filled.waiting_for_the_reads("written-while-held-back"),
            )
        },
    );

    assert!(
        answered_while_held_back.is_none(),
        "the wait for the pixel buffer's reads was answered while the GPU was held back from \
         copying out of it: {answered_while_held_back:?}"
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

/// The byte a pixel buffer holds as a list copies out of it.
const COPIED_OUT: u8 = 0x11;
/// The byte an engine write-back puts in the pixel buffer after that list.
const WRITTEN_BACK: u8 = 0x77;

/// An engine write-back into a pixel buffer, as a helper's device-tensor scope
/// publishes its edit, submitted while a list copying out of the pixel buffer
/// is held back on the GPU, lands only after that copy: it is not answered
/// while the GPU is held back, and the picture the list fills holds what the
/// pixel buffer held before the write-back.
///
/// A driver that starts no later submission on a queue while an earlier one
/// waits on a semaphore keeps this order with no barrier before the
/// write-back's copy, as this machine's GPU may; the barrier on every
/// earlier command keeps it on every driver. Synchronization validation,
/// whose errors the test also counts, reports no hazard here without the
/// barrier either.
#[test]
fn a_write_back_into_a_pixel_buffer_lands_only_after_a_copy_out_of_it_held_back_on_the_gpu() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let validation_counts_before = host_device.validation_layer_message_counts();
    let filled =
        APictureFilledFromAPixelBuffer::registered(&sandbox, "picture-filled-before-a-write-back");
    let surface_id = filled.pixel_buffer_surface_id.clone();
    // The staging reads in the frame it writes back, so it holds this frame.
    filled.stamp_every_byte_of_the_pixel_buffer(WRITTEN_BACK);
    let staging = sandbox
        .surface_export_staging(&surface_id, SurfaceExportStagingResidency::DeviceLocal)
        .expect("a device export of the pixel buffer");
    sandbox
        .refill_surface_export_staging(&staging, &surface_id)
        .expect("the staging reads the pixel buffer in");
    filled.stamp_every_byte_of_the_pixel_buffer(COPIED_OUT);

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let (written_back_while_held_back, written_back_once_let_go) =
        answered_while_held_back_or_once_let_go(
            &host_device,
            &gate,
            HELD_BACK_FOR,
            || {
                let filling = answered(
                    &sandbox,
                    &filled.registry,
                    filled.filling(
                        "filled-before-a-write-back",
                        "picture-filled-before-a-write-back",
                    ),
                );
                assert!(
                    matches!(filling, EscalateResponse::Ok(_)),
                    "the copy out of the pixel buffer: {filling:?}"
                );
            },
            || {
                sandbox
                    .copy_surface_export_staging_back_to_surface(&staging, &surface_id)
                    .map_err(|refusal| refusal.to_string())
            },
        );

    assert!(
        written_back_while_held_back.is_none(),
        "the write-back into the pixel buffer landed while the GPU was held back from copying \
         out of it: {written_back_while_held_back:?}"
    );
    assert!(
        matches!(written_back_once_let_go, Some(Ok(_))),
        "{written_back_once_let_go:?}"
    );
    // The copy into the picture leaves it in the general layout, where its
    // readback reads it from.
    let pixels_not_copied_out = every_pixel_of_a_texture_in(
        &sandbox,
        filled.picture.texture(),
        SIDE,
        crate::core::rhi::TextureSourceLayout::General,
    )
    .as_chunks::<4>()
    .0
    .iter()
    .filter(|pixel| pixel[0] != COPIED_OUT)
    .count();
    assert_eq!(
        pixels_not_copied_out, 0,
        "the copy held back read the bytes written back after it"
    );
    if let Some(validation_counts_before) = validation_counts_before {
        let validation_counts_after = host_device
            .validation_layer_message_counts()
            .expect("the messenger stays installed for the whole test");
        assert_eq!(
            validation_counts_after.error_count, validation_counts_before.error_count,
            "the write-back raised a validation error — under synchronization validation, its \
             copy into the pixel buffer with no barrier after the copy out of it"
        );
    }
}

/// A retained program copying each of `COPIES` pixel buffers into a picture of
/// its own, whose writes signal.
struct AProgramCopyingOutOfPixelBuffers<const COPIES: usize> {
    helper: HelperDeclaringPrograms,
    filled: [APictureFilledFromAPixelBuffer; COPIES],
    kept: EscalateResponseFrameProgramRetained,
    host_device: Arc<crate::vulkan::rhi::HostVulkanDevice>,
    gate: Arc<HostVulkanTimelineSemaphore>,
}

impl<const COPIES: usize> AProgramCopyingOutOfPixelBuffers<COPIES> {
    /// The program of the node `node`, whose resources are each pixel buffer
    /// in turn and then each picture, declared and never run.
    fn declared(node: &str) -> Self {
        let helper = HelperDeclaringPrograms::of_the_node(node);
        let picture_surface_id = |copy: usize| format!("{node}-picture-{copy}");
        let filled = std::array::from_fn(|copy| {
            APictureFilledFromAPixelBuffer::registered(&helper.sandbox, &picture_surface_id(copy))
        });
        let copies = u32::try_from(COPIES).expect("a few copies");
        let kept = helper.declare_ok(a_program(
            node,
            filled
                .iter()
                .map(|filled| a_surface(&filled.pixel_buffer_surface_id))
                .chain((0..COPIES).map(|copy| a_surface(&picture_surface_id(copy))))
                .collect(),
            (0..copies)
                .map(|copy| a_copy(copy, copies + copy, None))
                .collect(),
            Vec::new(),
        ));
        let host_device = Arc::clone(&helper.sandbox.host_inner().device().inner);
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        helper
            .sandbox
            .host_inner()
            .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
        Self {
            helper,
            filled,
            kept,
            host_device,
            gate,
        }
    }

    /// Run the program's first tick, the first pass list of the GPU, which is
    /// held back.
    fn tick(&self) -> FrameProgramTickAnswered {
        self.helper.tick(&a_delta_of(&self.kept, 1))
    }
}

/// A tick of a retained program copying out of a pixel buffer is answered at
/// its submit while the GPU is held back, waiting on the GPU for nothing, and
/// its answer names the pixel buffer by its place in the program's resources.
///
/// Red with a tick copying out of any pixel buffer waited on before its
/// answer: nothing is answered while the GPU is held back. Red with the
/// places left out of the answer: it names none.
#[test]
fn a_retained_programs_tick_copying_out_of_a_pixel_buffer_is_answered_at_its_submit() {
    let program = AProgramCopyingOutOfPixelBuffers::<1>::declared("pixel_buffer_copier");
    let host_gpu_context = program.helper.sandbox.host_inner();
    let waits_before = host_gpu_context.counted_host_waits_on_gpu_work_count();
    let (answered_while_held_back, _) = answered_while_held_back_or_once_let_go(
        &program.host_device,
        &program.gate,
        HELD_BACK_UNTIL_ANSWERED_OR_FOR,
        || {},
        || {
            let answered = program.tick();
            (
                answered,
                host_gpu_context.counted_host_waits_on_gpu_work_count() - waits_before,
            )
        },
    );

    let (answered, waited) =
        answered_while_held_back.expect("the tick is answered while the GPU is held back");
    assert_eq!(answered.outcome(), Some(FrameProgramTickOutcome::Submitted));
    assert_eq!(waited, 0, "the tick waited on the GPU");
    assert_eq!(
        answered
            .resources_of_the_pixel_buffers_read_after_the_answer()
            .collect::<Vec<_>>(),
        vec![0],
        "the pixel buffer the GPU reads after the answer"
    );
}

/// The helper's wait for the GPU's reads of a pixel buffer, sent once a tick
/// copying out of it was answered at its submit, is answered only once the GPU
/// has copied; a write after it lands behind the copy, whose picture holds what
/// the pixel buffer held before.
///
/// Red with the tick's read of the pixel buffer left unnoted: the wait is
/// answered while the copy is held back, and the write lands ahead of it.
#[test]
fn a_write_of_a_pixel_buffer_a_tick_still_reads_waits_for_its_copy() {
    let program = AProgramCopyingOutOfPixelBuffers::<1>::declared("pixel_buffer_rewriter");
    let [filled] = &program.filled;
    filled.stamp_every_byte_of_the_pixel_buffer(COPIED_OUT);
    let (waited_while_held_back, once_let_go) = answered_while_held_back_or_once_let_go(
        &program.host_device,
        &program.gate,
        HELD_BACK_FOR,
        || {
            assert_eq!(
                program.tick().outcome(),
                Some(FrameProgramTickOutcome::Submitted)
            );
        },
        || {
            let waited = answered(
                &program.helper.sandbox,
                &program.helper.registry,
                filled.waiting_for_the_reads("rewritten-behind-a-tick"),
            );
            filled.stamp_every_byte_of_the_pixel_buffer(WRITTEN_BACK);
            waited
        },
    );

    assert!(
        waited_while_held_back.is_none(),
        "the wait was answered while the tick's copy was held back: {waited_while_held_back:?}"
    );
    assert!(
        matches!(once_let_go, Some(EscalateResponse::Ok(_))),
        "{once_let_go:?}"
    );
    let pixels_not_copied_out = every_pixel_of_a_texture_in(
        &program.helper.sandbox,
        filled.picture.texture(),
        SIDE,
        crate::core::rhi::TextureSourceLayout::General,
    )
    .as_chunks::<4>()
    .0
    .iter()
    .filter(|pixel| pixel[0] != COPIED_OUT)
    .count();
    assert_eq!(
        pixels_not_copied_out, 0,
        "the tick's copy read bytes written after the wait"
    );
}

/// A tick copying out of more pixel buffers than its answer names is answered
/// once it is done, naming none.
///
/// Red with the count unchecked: the tick is answered at its submit, and the
/// last pixel buffer's reader is never named.
#[test]
fn a_tick_copying_out_of_more_pixel_buffers_than_an_answer_names_is_answered_once_copied() {
    let program =
        AProgramCopyingOutOfPixelBuffers::<{ FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ + 1 }>::declared(
            "many_pixel_buffers_copier",
        );
    let (answered_while_held_back, once_let_go) = answered_while_held_back_or_once_let_go(
        &program.host_device,
        &program.gate,
        HELD_BACK_FOR,
        || {},
        || program.tick(),
    );

    assert!(
        answered_while_held_back.is_none(),
        "the tick was answered while the GPU was held back: {answered_while_held_back:?}"
    );
    let answered = once_let_go.expect("the tick is answered once the GPU is let go");
    assert_eq!(answered.outcome(), Some(FrameProgramTickOutcome::Completed));
    assert_eq!(
        answered
            .resources_of_the_pixel_buffers_read_after_the_answer()
            .count(),
        0
    );
}
