// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's rewrite in place of a tensor storage buffer it acquired waits
//! for every batch, its own or another helper's, that read the tensor and was
//! answered at its submit: the order of the rewrite is refused while the GPU is
//! held back from the batch reading it, once its wait runs out, and answered
//! once let go. A surface that is no tensor the helper acquired is refused by name. While
//! the helper holds a writable view of the tensor, from the rewrite's start
//! to its end, a batch reading it is answered only once it is done.
//!
//! On Windows every batch reading such a tensor waits on the GPU before its
//! reply, so the tests of one answered at its submit are of Linux and macOS.

use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use super::batches_held_back_under_test::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, AHelperReadingATensor, a_picture_no_other_process_reads,
    assert_the_batch_waited_on_the_gpu_while_held_back,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestOrderAStorageBufferRewrite, EscalateStorageBufferRewrite,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop;

/// `helper`'s batch reading its tensor, held back on the GPU, its wait on the
/// GPU bounded by [`A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER`]: refused where the
/// batch waits on the GPU, answered where it is answered at its submit.
pub(super) fn a_read_of_the_tensor_held_back_on_the_gpu(
    sandbox: &GpuContextLimitedAccess,
    helper: &AHelperReadingATensor,
    request_id: &str,
) -> EscalateResponse {
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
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
    let read = draw(sandbox, &helper.registry, helper.drawing(request_id));
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    read
}

/// The helper's order of `rewrite` of the tensor `surface_id`, answered.
pub(super) fn a_rewrite_ordered(
    sandbox: &GpuContextLimitedAccess,
    registry: &Arc<EscalateHandleRegistry>,
    request_id: &str,
    surface_id: &str,
    rewrite: EscalateStorageBufferRewrite,
) -> EscalateResponse {
    answered(
        sandbox,
        registry,
        EscalateRequest::OrderAStorageBufferRewrite(EscalateRequestOrderAStorageBufferRewrite {
            request_id: request_id.to_string(),
            rewrite,
            surface_id: surface_id.to_string(),
        }),
    )
}

/// A batch whose draw only reads a tensor storage buffer another process may
/// import, its shader declaring it a `StructuredBuffer`, is held back on the
/// GPU and still answered at its submit: nothing it hands its readers is new,
/// so it waits on the GPU for nothing, and a rewrite of the tensor waits for
/// it instead.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_batch_only_reading_a_storage_buffer_another_process_reads_is_handed_off_at_its_submit() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-beside-a-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-tensor");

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
    let while_held_back = draw(&sandbox, &helper.registry, helper.drawing("frame-1"));
    let waited_while_held_back =
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    assert!(
        matches!(while_held_back, EscalateResponse::Ok(_)),
        "the batch only reading a tensor storage buffer was not answered at its submit: \
         {while_held_back:?}"
    );
    assert_eq!(
        waited_while_held_back, 0,
        "the batch only reading a tensor storage buffer waited on the GPU"
    );
}

/// A batch only reading the helper's tensor is held back on the GPU and
/// answered at its submit. The helper's order of a rewrite of the tensor goes
/// to wait for the batch, and is refused once that wait runs out while the
/// GPU is still held: a write in place answered then would land while the GPU
/// reads the tensor. Let go, the order is answered.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_rewrite_of_a_tensor_a_batch_reads_waits_for_the_batch_to_complete() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-beside-a-rewritten-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-rewritten-tensor");
    a_rewrite_waits_for_the_batch_of(&helper, &helper, &sandbox);
}

/// As the helper's own, so a batch of another helper reading the tensor, which
/// it resolved by the tensor's surface id.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_rewrite_of_a_tensor_another_helpers_batch_reads_waits_for_the_batch_to_complete() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-two-helpers-draw");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-two-helpers-draw");
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);
    a_rewrite_waits_for_the_batch_of(&another, &helper, &sandbox);
}

/// `helper`'s order of a rewrite of its tensor waits for the batch of `reader`
/// reading it.
fn a_rewrite_waits_for_the_batch_of(
    reader: &AHelperReadingATensor,
    helper: &AHelperReadingATensor,
    sandbox: &GpuContextLimitedAccess,
) {
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let answered_with_nothing_reading = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-before-any-read",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let ended_before_any_read = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-ends-before-any-read",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Ends,
    );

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
    let read_while_held_back = draw(sandbox, &reader.registry, reader.drawing("frame-1"));
    let rewrites_waiting_before = helper
        .registry
        .rewrites_waiting_for_a_submission_reading_the_buffers();
    let rewrite_while_held_back = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-while-held-back",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let rewrites_waiting_while_held_back = helper
        .registry
        .rewrites_waiting_for_a_submission_reading_the_buffers()
        - rewrites_waiting_before;
    let noted_once_refused = sandbox
        .host_inner()
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(&helper.tensor_surface_id)
        .expect("the tensor resolves")
        .host_inner()
        .batches_and_rewrites()
        .is_being_rewritten();
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let rewrite_once_let_go = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-once-let-go",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    gpu.drain();

    assert!(
        matches!(answered_with_nothing_reading, EscalateResponse::Ok(_)),
        "{answered_with_nothing_reading:?}"
    );
    assert!(
        matches!(ended_before_any_read, EscalateResponse::Ok(_)),
        "{ended_before_any_read:?}"
    );
    assert!(
        matches!(read_while_held_back, EscalateResponse::Ok(_)),
        "the batch reading the tensor was not answered at its submit: {read_while_held_back:?}"
    );
    assert_eq!(
        rewrites_waiting_while_held_back, 1,
        "the order of the rewrite did not go to wait for the batch reading the tensor"
    );
    assert_the_batch_waited_on_the_gpu_while_held_back(
        rewrite_while_held_back,
        "the rewrite of the tensor was ordered while the GPU still reads it",
    );
    assert!(
        !noted_once_refused,
        "the refused rewrite is still noted under way"
    );
    assert!(
        matches!(rewrite_once_let_go, EscalateResponse::Ok(_)),
        "{rewrite_once_let_go:?}"
    );
}

/// How long a rewrite ordered while a batch is between its submission and its
/// noting is watched for an answer.
const A_REWRITE_IS_WATCHED_FOR: Duration = Duration::from_millis(500);

/// `submit` a batch reading `helper`'s tensor, held back on the GPU, while the
/// helper orders a rewrite of the tensor once the queue has taken the batch
/// and before it is noted on the tensor. The order is not answered in between,
/// and is refused once its wait for the batch runs out while the GPU is held
/// back from the read.
fn a_rewrite_ordered_in_the_midst_of_a_submit_waits_for_the_batch<Submitted>(
    sandbox: &GpuContextLimitedAccess,
    helper: &AHelperReadingATensor,
    submit: impl FnOnce() -> Submitted,
) -> Submitted {
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let (answered, answer) = mpsc::channel();
    let (watched, watch) = mpsc::channel();
    host.run_once_the_next_pass_list_is_submitted({
        let sandbox = sandbox.clone();
        let registry = Arc::clone(&helper.registry);
        let tensor_surface_id = helper.tensor_surface_id.clone();
        move || {
            thread::spawn(move || {
                let _ = answered.send(a_rewrite_ordered(
                    &sandbox,
                    &registry,
                    "rewrite-in-the-midst",
                    &tensor_surface_id,
                    EscalateStorageBufferRewrite::Begins,
                ));
            });
            let meanwhile = answer.recv_timeout(A_REWRITE_IS_WATCHED_FOR).ok();
            let _ = watched.send((meanwhile, answer));
        }
    });
    let submitted = submit();
    let (answered_before_the_batch_was_noted, answer) =
        watch.recv().expect("the batch was submitted");
    let answered_while_held_back = answered_before_the_batch_was_noted.is_none().then(|| {
        answer
            .recv_timeout(Duration::from_secs(10))
            .expect("the order is answered or refused")
    });
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    assert!(
        answered_before_the_batch_was_noted.is_none(),
        "the rewrite was answered before the batch reading the tensor was noted on it: \
         {answered_before_the_batch_was_noted:?}"
    );
    assert_the_batch_waited_on_the_gpu_while_held_back(
        answered_while_held_back.expect("read above, as none came before"),
        "the rewrite was ordered while the GPU still reads the tensor",
    );
    submitted
}

/// Fail-without-fix: note the batch in a step of its own after its submission,
/// and the order finds no batch to wait for and is answered at once.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_rewrite_ordered_as_another_helpers_batch_is_submitted_waits_for_the_batch() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-rewritten-at-the-submit");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-rewritten-at-the-submit");
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);

    let read =
        a_rewrite_ordered_in_the_midst_of_a_submit_waits_for_the_batch(&sandbox, &helper, || {
            draw(&sandbox, &another.registry, another.drawing("frame-1"))
        });

    assert!(matches!(read, EscalateResponse::Ok(_)), "{read:?}");
}

/// As a batch submitted on its own, so the batches of a compile submitted
/// together, two of which read the tensor.
#[test]
fn a_rewrite_ordered_as_a_compiles_batches_are_submitted_together_waits_for_them() {
    let sandbox = a_gpu_sandbox();
    if crate::core::test_support::skipped_for_want_of_memory_export(sandbox.host_inner()) {
        return;
    }
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-rewritten-at-a-compile");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-rewritten-at-a-compile");
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);
    let host = sandbox.host_inner();
    let lists = [helper.draw_bound(&sandbox), another.draw_bound(&sandbox)];
    let prepared = lists
        .iter()
        .map(|bound| {
            let passes = host.lower_the_pass_list(bound).expect("the draw lowers");
            host.prepare_the_lowered_passes_to_submit_with_others(passes, None)
        })
        .collect();

    let submitted =
        a_rewrite_ordered_in_the_midst_of_a_submit_waits_for_the_batch(&sandbox, &helper, || {
            host.submit_the_pass_lists_prepared_together(prepared)
        });

    for list in submitted {
        let in_flight = list.in_flight.expect("the list is submitted");
        assert!(
            in_flight.tensors_being_rewritten_at_its_submit().is_empty(),
            "no rewrite was under way as the lists were submitted"
        );
        host.wait_for_the_pass_list(in_flight)
            .expect("the list completes");
    }
}

/// The order of a rewrite naming a picture, which is no tensor storage buffer,
/// is refused by name.
#[test]
fn a_rewrite_of_a_surface_that_is_no_tensor_the_helper_acquired_is_refused_by_name() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "a-picture-not-a-tensor");
    let registry = EscalateHandleRegistry::new();

    let refused = a_rewrite_ordered(
        &sandbox,
        &registry,
        "rewrite",
        "a-picture-not-a-tensor",
        EscalateStorageBufferRewrite::Begins,
    );

    let EscalateResponse::Err(refusal) = refused else {
        panic!("the order of a rewrite of a picture was answered: {refused:?}");
    };
    assert!(
        refusal
            .message
            .contains("names no tensor this helper acquired"),
        "{}",
        refusal.message
    );
}

/// `helper` orders a rewrite of its tensor, as handing out a writable view
/// of it does, before a batch of `reader` reading the tensor. Held back on the GPU, that
/// batch is answered only once it is done, refused once its wait runs out,
/// since the helper may write the tensor while the GPU reads it. Once the
/// rewrite ends, a batch reading the tensor is answered at its submit again.
fn a_batch_reading_a_tensor_written_outside_the_engine_waits_for_the_gpu(
    sandbox: &GpuContextLimitedAccess,
    helper: &AHelperReadingATensor,
    reader: &AHelperReadingATensor,
) {
    let begun = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-begins",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );

    let read_while_the_view_is_out =
        a_read_of_the_tensor_held_back_on_the_gpu(sandbox, reader, "frame-1");
    let ended = a_rewrite_ordered(
        sandbox,
        &helper.registry,
        "rewrite-ends",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Ends,
    );
    let read_once_the_view_is_closed =
        a_read_of_the_tensor_held_back_on_the_gpu(sandbox, reader, "frame-2");

    assert!(matches!(begun, EscalateResponse::Ok(_)), "{begun:?}");
    assert!(matches!(ended, EscalateResponse::Ok(_)), "{ended:?}");
    assert_the_batch_waited_on_the_gpu_while_held_back(
        read_while_the_view_is_out,
        "the batch reading a tensor the helper holds a writable view of was answered before the \
         GPU read it",
    );
    assert!(
        matches!(read_once_the_view_is_closed, EscalateResponse::Ok(_)),
        "the batch reading the tensor once its writable view closed was not answered at its \
         submit: {read_once_the_view_is_closed:?}"
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_batch_reading_a_one_off_tensor_the_helper_holds_a_writable_view_of_waits_for_the_gpu() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-beside-a-written-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-written-tensor");
    a_batch_reading_a_tensor_written_outside_the_engine_waits_for_the_gpu(
        &sandbox, &helper, &helper,
    );
}

/// As the helper's own batch, so one of another helper reading the tensor.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_batch_reading_a_one_off_tensor_another_helper_holds_a_writable_view_of_waits_for_the_gpu() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-two-helpers-share");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-two-helpers-share");
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);
    a_batch_reading_a_tensor_written_outside_the_engine_waits_for_the_gpu(
        &sandbox, &helper, &another,
    );
}

/// A helper holding a writable view of its tensor orders another, refused as
/// its wait for a batch of another helper runs out: the first view is still
/// out, so that helper's next batch reading the tensor still waits.
#[test]
fn a_refused_rewrite_leaves_the_one_already_under_way() {
    let sandbox = a_gpu_sandbox();
    if crate::core::test_support::skipped_for_want_of_memory_export(sandbox.host_inner()) {
        return;
    }
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-beside-two-rewrites");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-two-rewrites");
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);
    let order = |request_id| {
        a_rewrite_ordered(
            &sandbox,
            &helper.registry,
            request_id,
            &helper.tensor_surface_id,
            EscalateStorageBufferRewrite::Begins,
        )
    };
    let first = order("first-rewrite");

    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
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
    let _read_while_held_back = draw(&sandbox, &another.registry, another.drawing("frame-1"));
    let second = order("second-rewrite");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    let read_with_the_first_view_out =
        a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &another, "frame-2");

    assert!(matches!(first, EscalateResponse::Ok(_)), "{first:?}");
    assert_the_batch_waited_on_the_gpu_while_held_back(
        second,
        "the second rewrite was ordered while the GPU still reads the tensor",
    );
    assert_the_batch_waited_on_the_gpu_while_held_back(
        read_with_the_first_view_out,
        "the batch reading the tensor was answered at its submit while the first writable view \
         is still out",
    );
}

/// As a one-off's, so a frame of a node output pool the helper holds a
/// writable view of and binds in its own batch: the binding names the frame
/// by its surface id, as any binding names a tensor, and holding the frame
/// against its producer's reuse keeps none of the helper's own writes off it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_batch_reading_a_pool_frame_the_helper_holds_a_writable_view_of_waits_for_the_gpu() {
    let sandbox = a_gpu_sandbox();
    let _picture =
        a_picture_no_other_process_reads(&sandbox, "picture-beside-a-written-pool-frame");
    let helper = AHelperReadingATensor::drawing_over_a_frame_of_the_pool(
        &sandbox,
        "picture-beside-a-written-pool-frame",
        "written-tensors",
    );
    a_batch_reading_a_tensor_written_outside_the_engine_waits_for_the_gpu(
        &sandbox, &helper, &helper,
    );
}

/// The order of a rewrite naming a geometry buffer, which resolves to a
/// buffer but no tensor, is refused by name as such.
#[test]
fn a_rewrite_of_a_geometry_buffer_is_refused_as_no_tensor() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let geometry = answered(
        &sandbox,
        &registry,
        EscalateRequest::CreateGeometryBuffer(EscalateRequestCreateGeometryBuffer {
            byte_size: "64".to_string(),
            request_id: "create-vertices".to_string(),
            usage: vec![EscalateGeometryBufferUsage::Vertex],
        }),
    );
    let EscalateResponse::Ok(geometry) = geometry else {
        panic!("creating a geometry buffer failed: {geometry:?}");
    };

    let refused = a_rewrite_ordered(
        &sandbox,
        &registry,
        "rewrite",
        &geometry.handle_id,
        EscalateStorageBufferRewrite::Begins,
    );

    let EscalateResponse::Err(refusal) = refused else {
        panic!("the order of a rewrite of a geometry buffer was answered: {refused:?}");
    };
    assert!(
        refusal
            .message
            .contains("is a buffer, but no tensor storage buffer another process may import"),
        "{}",
        refusal.message
    );
}
