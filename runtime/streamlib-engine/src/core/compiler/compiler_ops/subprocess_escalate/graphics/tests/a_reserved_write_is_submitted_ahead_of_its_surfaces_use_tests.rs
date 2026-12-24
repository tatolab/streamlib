// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A surface a write is reserved on, read or written by something outside that
//! write's submission: the write is asked to be submitted at once and waited
//! for, or what reads or writes the surface is refused by name.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;

use super::a_batch_writing_a_shared_storage_buffer_tests::{
    AHelperDrawingAndFillingATensor, the_completion_timeline_of_the_tensor,
};
use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_picture_handed_off_while_other_writers_use_it_tests::picture_whose_writes_signal_taking_copies;
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::a_rewrite_ordered;
use super::a_tick_answered_before_its_submission_tests::completion_timeline_of;
use super::batches_held_back_under_test::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, drawing_into, kernels_drawing_frames,
};
use super::retained_frame_program_under_test::{GREEN, GREEN_RGBA, RED};
use super::textures_acquired_under_test::{
    ANOTHER_HELPERS_PROCESS_ID, a_texture_acquired_by_the_helper,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::surface_bound_kernel_binding::{
    ResolvedSurfaceBoundKernelBinding, transition_bound_kernel_inputs_into_descriptor_layouts,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateStorageBufferRewrite;
use crate::core::context::gpu_context::PassListPrepared;
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    HasAReservedWriteSubmitted, SurfaceCompletionReserved, SurfaceCompletionTimeline,
    hold_readers_back_while_submitting,
};
use crate::core::context::{
    GpuContext, GpuContextLimitedAccess, PooledTextureHandle, SurfaceBoundKernelBindingResource,
};
use crate::core::rhi::PixelFormat;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::vulkan::rhi::VulkanStage;

const SURFACE_ID: &str = "a-surface-a-write-is-reserved-on";

const ANOTHER_SURFACE_ID: &str = "a-surface-no-write-is-reserved-on";

const THE_QUEUE_IS_DONE_WITH_THE_RESERVED_WRITE_WITHIN: Duration = Duration::from_secs(10);

/// What becomes of a reserved write asked to be submitted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnceAsked {
    ItIsSubmitted,
    ItIsLeft,
}

/// Submits a reserved write from another thread, under the lock every batch
/// submits under, as a collection of programs submits its own.
struct SubmitsTheReservedWrite {
    gpu: GpuContext,
    once: OnceAsked,
    times_asked: AtomicUsize,
    not_submitted: Mutex<Option<SurfaceCompletionReserved>>,
    /// The thread submitting it, once asked.
    submitting: Mutex<Option<JoinHandle<()>>>,
}

impl HasAReservedWriteSubmitted for SubmitsTheReservedWrite {
    fn have_the_reserved_write_submitted_now(&self) {
        self.times_asked.fetch_add(1, Ordering::SeqCst);
        if self.once == OnceAsked::ItIsLeft {
            return;
        }
        if let Some(reserved) = self.not_submitted.lock().take() {
            let gpu = self.gpu.clone();
            *self.submitting.lock() = Some(std::thread::spawn(move || {
                submit_the_reserved_write(&gpu, &reserved);
            }));
        }
    }
}

/// A value reserved on a surface's completion timeline.
struct WriteReserved {
    completion: Arc<SurfaceCompletionTimeline>,
    value: u64,
    submits_it: Arc<SubmitsTheReservedWrite>,
}

impl WriteReserved {
    fn on(gpu: &GpuContext, completion: &Arc<SurfaceCompletionTimeline>, once: OnceAsked) -> Self {
        let submits_it = Arc::new(SubmitsTheReservedWrite {
            gpu: gpu.clone(),
            once,
            times_asked: AtomicUsize::new(0),
            not_submitted: Mutex::default(),
            submitting: Mutex::default(),
        });
        let weakly = Arc::downgrade(&submits_it);
        let reserved = completion
            .reserve_the_value_of_a_later_write(&gpu.device().inner, weakly)
            .expect("a value is reserved");
        let value = reserved.signaled().value;
        *submits_it.not_submitted.lock() = Some(reserved);
        Self {
            completion: Arc::clone(completion),
            value,
            submits_it,
        }
    }

    fn was_asked_for(&self) -> bool {
        self.submits_it.times_asked.load(Ordering::SeqCst) > 0
    }

    fn give_up(&self) {
        let reserved = self.submits_it.not_submitted.lock().take();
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

impl Drop for WriteReserved {
    /// The submission signals the timeline's semaphore and holds it through
    /// nothing, unlike a batch's, which its context holds: the test keeps the
    /// surface, and its process, until the thread that made the submission
    /// ended and the queue is done with it.
    fn drop(&mut self) {
        let Some(submitting) = self.submits_it.submitting.lock().take() else {
            return;
        };
        let submitted = submitting.join();
        let device = &self.submits_it.gpu.device().inner;
        let completed = device.wait_for_every_queue_submission_in_snapshot(
            &device.snapshot_of_queue_submissions_made_so_far(),
            THE_QUEUE_IS_DONE_WITH_THE_RESERVED_WRITE_WITHIN,
        );
        if !std::thread::panicking() {
            submitted.expect("the reserved write is submitted");
            assert!(
                matches!(completed, Ok(true)),
                "the queue is not done with the reserved write: {completed:?}"
            );
        }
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
    completion_timeline_of(sandbox.host_inner(), SURFACE_ID)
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

/// Two lists of one compile, `on_the_surface` over the surface a write is
/// reserved on and one clearing another surface, submitted together: what each
/// came to.
fn submitted_with_a_list_over_another_surface(
    sandbox: &GpuContextLimitedAccess,
    mut on_the_surface: OnePassOverASurface,
) -> [crate::core::Result<()>; 2] {
    let _another = picture_whose_writes_signal_taking_copies(sandbox, ANOTHER_SURFACE_ID, 1);
    let mut on_another =
        OnePassOverASurface::clearing(sandbox.host_inner(), ANOTHER_SURFACE_ID, [1.0; 4]);
    on_the_surface
        .run_together_with_once_prepared(&mut on_another, || {})
        .try_into()
        .expect("both lists are answered")
}

/// Fail-without-fix: submit the lists of a compile together without looking
/// for a write reserved on what they write, and the whole compile is refused
/// for passing that write over.
#[test]
fn a_list_of_a_compile_writing_a_surface_goes_after_the_write_reserved_on_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (_picture, completion) = a_picture_taking_copies(&sandbox);
    let clear = OnePassOverASurface::clearing(gpu, SURFACE_ID, [1.0; 4]);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsSubmitted);
    for ran in submitted_with_a_list_over_another_surface(&sandbox, clear) {
        ran.expect("the list is submitted and completes");
    }
    reserved.assert_a_later_write_followed_it();
}

/// Fail-without-fix: look only at what the lists of a compile write, and one
/// samples the picture before the write reserved on it.
#[test]
fn a_list_of_a_compile_sampling_a_surface_goes_after_the_write_reserved_on_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (picture, completion) = a_picture_taking_copies(&sandbox);
    upload_into(gpu, &picture).expect("the pixel buffer is copied");
    let sampling = OnePassOverASurface::sampling(gpu, SURFACE_ID);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsSubmitted);
    for ran in submitted_with_a_list_over_another_surface(&sandbox, sampling) {
        ran.expect("the list is submitted and completes");
    }
    assert!(reserved.was_asked_for(), "the write was not asked for");
    assert_eq!(completion.latest_submitted_write(), Some(reserved.value));
}

/// Fail-without-fix: refuse the compile for the write one of its lists waits
/// for, and a list over other surfaces is lost with it.
#[test]
fn a_reserved_write_that_never_comes_refuses_only_the_list_of_a_compile_it_holds_up() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (_picture, completion) = a_picture_taking_copies(&sandbox);
    let clear = OnePassOverASurface::clearing(gpu, SURFACE_ID, [1.0; 4]);
    let reserved = WriteReserved::on(gpu, &completion, OnceAsked::ItIsLeft);
    gpu.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let [held_up, over_another_surface] =
        submitted_with_a_list_over_another_surface(&sandbox, clear);
    gpu.wait_on_a_batchs_submission_at_most(None);
    let refusal = held_up.expect_err("the list waits").to_string();
    assert!(
        refusal.contains("reserved and not submitted"),
        "refused for another reason: {refusal}"
    );
    over_another_surface.expect("a list over another surface is submitted and completes");
    reserved.give_up();
}

/// The green picture a write is reserved on, and another one, to be copied
/// into; each held while it is used.
fn a_green_picture_and_one_to_copy_it_into(
    sandbox: &GpuContextLimitedAccess,
) -> [PooledTextureHandle; 2] {
    let pictures = [SURFACE_ID, ANOTHER_SURFACE_ID]
        .map(|surface_id| picture_whose_writes_signal_taking_copies(sandbox, surface_id, 1));
    let painted = OnePassOverASurface::clearing(sandbox.host_inner(), SURFACE_ID, GREEN);
    painted.finish(painted.submit());
    pictures
}

/// The copy of the green picture into the other one, prepared with a value
/// reserved on what it writes, and that value.
fn a_copy_of_the_green_picture_prepared(
    gpu: &GpuContext,
) -> (OnePassOverASurface, PassListPrepared, u64) {
    let written = gpu
        .producer_registered_texture_for_surface_id(ANOTHER_SURFACE_ID)
        .expect("the other picture is registered");
    let mut copy = OnePassOverASurface::copying_the_texture(gpu, SURFACE_ID, ANOTHER_SURFACE_ID);
    let mut value = None;
    let prepared = copy.prepared_once_its_values_are_reserved(&mut |to_be_submitted| {
        value = to_be_submitted.completion_value_reserved_for(&written);
    });
    let value = value.expect("the copy reserves a value on what it writes");
    (copy, prepared, value)
}

fn assert_the_other_picture_is_green(gpu: &GpuContext) {
    let sampling = OnePassOverASurface::sampling(gpu, ANOTHER_SURFACE_ID);
    sampling.finish(sampling.submit());
    assert!(
        sampling
            .sampled_texels()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|texel| *texel == GREEN_RGBA),
        "the other picture is not the green copied into it"
    );
}

/// A list left behind a write outside its compile is submitted on its own,
/// signaling the value it reserved.
///
/// Fail-without-fix: have it take a value as any list submitted on its own
/// does, and it is refused for passing over the one it reserved itself.
#[test]
fn a_list_left_behind_a_reserved_write_signals_the_value_it_reserved_itself() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let _pictures = a_green_picture_and_one_to_copy_it_into(&sandbox);
    let copied_from = completion_timeline_of_the_picture(&sandbox);
    let copied_into = completion_timeline_of(gpu, ANOTHER_SURFACE_ID);
    let reserved = WriteReserved::on(gpu, &copied_from, OnceAsked::ItIsSubmitted);
    let (copy, prepared, value) = a_copy_of_the_green_picture_prepared(gpu);
    for ran in copy.finish_together(vec![prepared]) {
        ran.expect("the copy is submitted and completes");
    }
    assert!(reserved.was_asked_for(), "the write was not asked for");
    assert_eq!(copied_into.latest_submitted_write(), Some(value));
    assert!(copied_into.has_reached(value).expect("the timeline reads"));
    assert_the_other_picture_is_green(gpu);
}

/// The copy, left behind a write outside its compile, reserved a value on a
/// picture another list of the compile clears ahead of it, whose value is past
/// that one.
///
/// Fail-without-fix: keep the copy's value until it is submitted, and the
/// clear, its compile with it, is refused for passing the value over.
#[test]
fn a_list_left_gives_up_its_value_on_a_surface_another_list_writes_ahead_of_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let _pictures = a_green_picture_and_one_to_copy_it_into(&sandbox);
    let copied_from = completion_timeline_of_the_picture(&sandbox);
    let copied_into = completion_timeline_of(gpu, ANOTHER_SURFACE_ID);
    let _reserved = WriteReserved::on(gpu, &copied_from, OnceAsked::ItIsSubmitted);
    let (copy, left, value) = a_copy_of_the_green_picture_prepared(gpu);
    let mut clear = OnePassOverASurface::clearing(gpu, ANOTHER_SURFACE_ID, RED);
    let ahead = clear.prepared_once_its_values_are_reserved(&mut |_| {
        panic!("a second value is reserved on one picture");
    });
    for ran in copy.finish_together(vec![ahead, left]) {
        ran.expect("the list is submitted and completes");
    }
    assert!(copied_into.has_reached(value).expect("the timeline reads"));
    assert!(
        copied_into.latest_submitted_write() > Some(value + 1),
        "the clear and the copy each signal past the value given up"
    );
    assert!(!copied_into.a_write_is_reserved());
    assert_the_other_picture_is_green(gpu);
}

/// The list left behind a write outside its compile reserved a value on a
/// tensor another list of the compile only reads too: that list is submitted
/// after it, so a rewrite told of the value waits for both.
///
/// Fail-without-fix: submit the other list ahead, and the value is given up:
/// the rewrite goes on while the list left is yet to read the tensor.
#[test]
fn a_list_left_keeps_its_value_on_a_tensor_another_list_only_reads() {
    let sandbox = a_gpu_sandbox();
    let gpu = sandbox.host_inner();
    let _pictures = a_green_picture_and_one_to_copy_it_into(&sandbox);
    let copied_from = completion_timeline_of_the_picture(&sandbox);
    let helper = AHelperDrawingAndFillingATensor::acquiring(&sandbox, SURFACE_ID, true);
    let completion = the_completion_timeline_of_the_tensor(&sandbox, &helper.tensor_surface_id);
    let tensor = gpu
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(&helper.tensor_surface_id)
        .expect("the tensor is registered");
    let reading = || OnePassOverASurface::reading_the_buffer(gpu, &tensor, 1);

    let _reserved = WriteReserved::on(gpu, &copied_from, OnceAsked::ItIsSubmitted);
    let mut copying_and_reading =
        OnePassOverASurface::copying_the_texture(gpu, SURFACE_ID, ANOTHER_SURFACE_ID)
            .followed_by(reading());
    let left = copying_and_reading.prepared_once_its_values_are_reserved(&mut |to_be_submitted| {
        assert!(to_be_submitted.a_value_is_reserved_on_the_storage_buffer(&tensor));
    });
    let value = completion
        .latest_write_submitted_or_reserved()
        .expect("a value is reserved on the tensor");
    let mut reading_alone = reading();
    let other = reading_alone.prepared_once_its_values_are_reserved(&mut |_| {
        panic!("a second value is reserved on one tensor");
    });
    for ran in copying_and_reading.finish_together(vec![other, left]) {
        ran.expect("the list is submitted and completes");
    }
    assert_eq!(
        completion.latest_submitted_write(),
        Some(value + 1),
        "the list left signals the value it reserved, and the other the next"
    );
    assert!(!completion.a_write_is_reserved());
    assert_the_other_picture_is_green(gpu);
}

/// Fail-without-fix: reserve a value on a texture a helper acquired, and its own
/// renderer signals the same value for a picture of its own.
#[test]
fn no_value_is_reserved_on_a_texture_a_helper_may_write_itself() {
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
    let registry = EscalateHandleRegistry::new();
    let acquired =
        a_texture_acquired_by_the_helper(&sandbox, &registry, ANOTHER_HELPERS_PROCESS_ID);
    let submits_it = Arc::new(SubmitsTheReservedWrite {
        gpu: gpu.clone(),
        once: OnceAsked::ItIsLeft,
        times_asked: AtomicUsize::new(0),
        not_submitted: Mutex::default(),
        submitting: Mutex::default(),
    });
    let weakly = Arc::downgrade(&submits_it);
    let reserved = gpu
        .producer_registered_texture_for_surface_id(&acquired)
        .expect("the acquired texture is registered")
        .completion_timeline()
        .expect("a texture crossing to a helper carries a completion timeline")
        .reserve_the_value_of_a_later_write(&gpu.device().inner, weakly)
        .map(drop);
    let refusal = reserved.expect_err("no value is reserved").to_string();
    assert!(refusal.contains("a helper process acquired"), "{refusal}");
    service.stop();
}
