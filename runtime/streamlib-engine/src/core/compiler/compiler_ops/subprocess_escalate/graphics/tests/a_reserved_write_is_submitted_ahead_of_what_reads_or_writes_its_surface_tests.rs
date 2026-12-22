// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A surface a write is reserved on, read or written by something outside that
//! write's submission: the write is asked to be submitted at once and waited
//! for, or what reads or writes the surface is refused by name.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::Mutex;

use super::a_batch_writing_a_shared_storage_buffer_tests::{
    AHelperDrawingAndFillingATensor, the_completion_timeline_of_the_tensor,
};
use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_picture_handed_off_while_other_writers_use_it_tests::picture_whose_writes_signal_taking_copies;
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::a_rewrite_ordered;
use super::batches_held_back_under_test::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, drawing_into, kernels_drawing_frames,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::surface_bound_kernel_binding::{
    ResolvedSurfaceBoundKernelBinding, transition_bound_kernel_inputs_into_descriptor_layouts,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateStorageBufferRewrite;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionReserved, SurfaceCompletionTimeline, hold_readers_back_while_submitting,
};
use crate::core::context::{
    GpuContext, GpuContextLimitedAccess, PooledTextureHandle, SurfaceBoundKernelBindingResource,
};
use crate::core::rhi::PixelFormat;
use crate::vulkan::rhi::VulkanStage;

const SURFACE_ID: &str = "a-surface-a-write-is-reserved-on";

/// What becomes of a reserved write asked to be submitted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnceAsked {
    ItIsSubmitted,
    ItIsLeft,
}

/// A value reserved on a surface's completion timeline for a write submitted
/// from another thread, under the lock every batch submits under, as a
/// collection of programs submits its own.
struct WriteReserved {
    completion: Arc<SurfaceCompletionTimeline>,
    value: u64,
    times_asked: Arc<AtomicUsize>,
    not_submitted: Arc<Mutex<Option<SurfaceCompletionReserved>>>,
}

impl WriteReserved {
    fn on(gpu: &GpuContext, completion: &Arc<SurfaceCompletionTimeline>, once: OnceAsked) -> Self {
        let times_asked = Arc::new(AtomicUsize::new(0));
        let not_submitted: Arc<Mutex<Option<SurfaceCompletionReserved>>> = Arc::default();
        let have_it_submitted_now = {
            let (gpu, times_asked) = (gpu.clone(), Arc::clone(&times_asked));
            let not_submitted = Arc::clone(&not_submitted);
            move || {
                times_asked.fetch_add(1, Ordering::SeqCst);
                if once == OnceAsked::ItIsLeft {
                    return;
                }
                if let Some(reserved) = not_submitted.lock().take() {
                    let gpu = gpu.clone();
                    std::thread::spawn(move || submit_the_reserved_write(&gpu, &reserved));
                }
            }
        };
        let reserved = completion
            .reserve_the_value_of_a_later_write(
                &gpu.device().inner,
                Arc::new(have_it_submitted_now),
            )
            .expect("a value is reserved");
        let value = reserved.signaled().value;
        *not_submitted.lock() = Some(reserved);
        Self {
            completion: Arc::clone(completion),
            value,
            times_asked,
            not_submitted,
        }
    }

    fn was_asked_for(&self) -> bool {
        self.times_asked.load(Ordering::SeqCst) > 0
    }

    fn give_up(&self) {
        let reserved = self.not_submitted.lock().take();
        drop(reserved);
    }

    /// Assert the write was asked for and submitted, and that a later write
    /// signals past it.
    fn assert_a_later_write_followed_it(&self) {
        assert!(self.was_asked_for(), "the write was not asked for");
        assert!(
            self.completion.latest_submitted_write() > Some(self.value),
            "no write was submitted past the one reserved"
        );
    }
}

fn submit_the_reserved_write(gpu: &GpuContext, reserved: &SurfaceCompletionReserved) {
    let _every_batch_submits_under = gpu.hold_the_lock_every_pass_list_submits_under();
    let signaled = reserved.signaled();
    let before_it = signaled.completion_timeline.latest_submitted_write();
    let being_submitted = hold_readers_back_while_submitting(std::slice::from_ref(signaled))
        .expect("no value is reserved before it");
    gpu.device()
        .inner
        .submit_a_timeline_signal_with_no_work(
            signaled.completion_timeline.timeline(),
            signaled.value,
            before_it,
        )
        .expect("the reserved write is submitted");
    being_submitted.note_they_were_submitted_once(|| ());
}

/// The picture registered under [`SURFACE_ID`], which a copy may land in, with
/// the completion timeline its writes signal.
fn a_picture_taking_copies(
    sandbox: &GpuContextLimitedAccess,
) -> (PooledTextureHandle, Arc<SurfaceCompletionTimeline>) {
    let picture = picture_whose_writes_signal_taking_copies(sandbox, SURFACE_ID, 1);
    let completion = completion_timeline_of_the_picture(sandbox);
    (picture, completion)
}

fn completion_timeline_of_the_picture(
    sandbox: &GpuContextLimitedAccess,
) -> Arc<SurfaceCompletionTimeline> {
    Arc::clone(
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(SURFACE_ID)
            .expect("the picture is registered")
            .completion_timeline()
            .expect("the picture carries a completion timeline"),
    )
}

/// Copy a pixel buffer into the picture, a write outside a pass list.
fn upload_into(gpu: &GpuContext, picture: &PooledTextureHandle) -> crate::core::Result<()> {
    let texture = picture.texture();
    let (width, height) = (texture.width(), texture.height());
    let (_pool_id, copied_from) = gpu.acquire_pixel_buffer(width, height, PixelFormat::Rgba32)?;
    gpu.copy_pixel_buffer_to_texture(&copied_from, texture, SURFACE_ID, width, height)
}

/// Fail-without-fix: submit the list without looking for a write reserved on
/// what it writes, and it is refused for passing that write over.
#[test]
fn a_list_drawing_into_a_surface_goes_after_the_write_reserved_on_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let completion = completion_timeline_of_the_picture(&sandbox);
    let reserved = WriteReserved::on(sandbox.host_inner(), &completion, OnceAsked::ItIsSubmitted);
    let drawn = draw(
        &sandbox,
        &registry,
        drawing_into("drawn", &frames[0], SURFACE_ID),
    );
    assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");
    reserved.assert_a_later_write_followed_it();
}

/// Fail-without-fix: take the lock every batch submits under with no look at
/// what is reserved, and the upload is refused for passing the write over.
#[test]
fn an_upload_into_a_surface_goes_after_the_write_reserved_on_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (picture, completion) = a_picture_taking_copies(&sandbox);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsSubmitted);
    upload_into(gpu, &picture).expect("the pixel buffer is copied");
    reserved.assert_a_later_write_followed_it();
}

/// Fail-without-fix: name only what the submission writes, and a trace samples
/// the picture before the write reserved on it.
#[test]
fn the_barrier_ahead_of_a_run_sampling_a_surface_goes_after_the_write_reserved_on_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (picture, completion) = a_picture_taking_copies(&sandbox);
    upload_into(gpu, &picture).expect("the pixel buffer is copied");
    let sampled = gpu
        .producer_registered_texture_for_surface_id(SURFACE_ID)
        .expect("the picture is registered");
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsSubmitted);
    transition_bound_kernel_inputs_into_descriptor_layouts(
        gpu,
        &mut None,
        "a_reserved_write_test",
        VulkanStage::ALL_COMMANDS,
        &[ResolvedSurfaceBoundKernelBinding {
            binding_slot: 0,
            element: 0,
            name: "sampled",
            target_id: SURFACE_ID,
            surface_bound_resource: SurfaceBoundKernelBindingResource::SampledTexture(sampled),
        }],
    )
    .expect("the picture is made ready to sample");
    assert!(reserved.was_asked_for(), "the write was not asked for");
    assert_eq!(completion.latest_submitted_write(), Some(reserved.value));
}

/// Fail-without-fix: wait for the writes submitted so far only, and a checkout
/// hands the surface out before the write reserved on it.
#[test]
fn a_reader_of_every_write_waits_for_the_one_reserved() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (_picture, completion) = a_picture_taking_copies(&sandbox);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsSubmitted);
    gpu.wait_for_every_write_submitted_to_the_surface(SURFACE_ID)
        .expect("the reserved write is waited for");
    assert!(
        completion
            .has_reached(reserved.value)
            .expect("the timeline reads"),
        "the reader was answered before the reserved write"
    );
}

/// The order to rewrite a tensor names the value reserved, which the helper
/// waits for itself, and has its write submitted.
///
/// Fail-without-fix: name the latest value submitted, and the helper rewrites
/// the tensor under the reserved batch.
#[test]
fn a_rewrite_of_a_tensor_waits_for_the_batch_reserved_on_it() {
    let sandbox = a_gpu_sandbox();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let helper = AHelperDrawingAndFillingATensor::acquiring(&sandbox, SURFACE_ID, true);
    let completion = the_completion_timeline_of_the_tensor(&sandbox, &helper.tensor_surface_id);
    let reserved = WriteReserved::on(sandbox.host_inner(), &completion, OnceAsked::ItIsSubmitted);
    let ordered = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let EscalateResponse::Ok(ordered) = ordered else {
        panic!("the rewrite was refused: {ordered:?}");
    };
    assert_eq!(ordered.timeline_value, Some(reserved.value.to_string()));
    assert!(reserved.was_asked_for(), "the write was not asked for");
    sandbox
        .host_inner()
        .wait_for_every_write_submitted_to_the_surface(&helper.tensor_surface_id)
        .expect("the reserved batch completes");
}

/// Fail-without-fix: wait with no bound, and a write never submitted hangs
/// whatever reads or writes its surface; or go on past it.
#[test]
fn what_uses_a_surface_whose_reserved_write_never_comes_is_refused_by_name() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (picture, completion) = a_picture_taking_copies(&sandbox);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsLeft);
    gpu.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let uploaded = upload_into(gpu, &picture);
    let read = gpu.wait_for_every_write_submitted_to_the_surface(SURFACE_ID);
    let drawn = draw(
        &sandbox,
        &registry,
        drawing_into("drawn", &frames[0], SURFACE_ID),
    );
    gpu.wait_on_a_batchs_submission_at_most(None);
    let EscalateResponse::Err(drawn) = drawn else {
        panic!("the draw passed the reserved write over: {drawn:?}");
    };
    for refusal in [
        uploaded.expect_err("the upload waits").to_string(),
        read.expect_err("the reader waits").to_string(),
        drawn.message,
    ] {
        assert!(
            refusal.contains("reserved and not submitted"),
            "refused for another reason: {refusal}"
        );
    }
    assert!(reserved.was_asked_for(), "the write was not asked for");
    reserved.give_up();
    upload_into(gpu, &picture).expect("nothing is reserved any more");
}
