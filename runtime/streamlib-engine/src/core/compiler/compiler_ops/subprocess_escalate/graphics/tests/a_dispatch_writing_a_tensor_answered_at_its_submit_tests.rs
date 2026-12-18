// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list dispatching a kernel that writes a tensor storage buffer carrying a
//! completion timeline is answered at its submit, naming the value its
//! submission signals on the tensor's timeline: the tensor's readers wait for
//! that value, the helper's rewrite of the tensor in the helper, a checkout of
//! it in the engine. A batch only reading such a tensor signals its timeline
//! too, so a rewrite waits for the read. A tick of a retained program writing
//! one, whose answer
//! names no value, is still answered once the GPU has run it. A tensor a
//! helper acquires carries a completion timeline where the device exports
//! one.

use std::sync::Arc;

use super::a_batch_writing_a_shared_storage_buffer_tests::{
    AHelperDrawingAndFillingATensor, the_completion_timeline_of_the_tensor,
};
use super::a_picture_handed_off_at_its_submit_tests::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, AHelperReadingATensor, picture_whose_writes_signal,
};
use super::a_pixel_buffer_written_once_the_gpu_read_it_tests::answered_while_held_back_or_once_let_go;
use super::a_retained_program_s_imported_storage_buffer_tests::a_dispatch;
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::a_rewrite_ordered;
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, a_compute_kernel, a_delta_of, a_program,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateStorageBufferRewrite,
};
use crate::iceoryx2::FrameProgramTickOutcome;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// Writes each of the four scores of the tensor it binds its index.
const FILL_THE_SCORES_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<int> scores;
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    scores[invocation.x] = int(invocation.x);
}
";

/// A list drawing a picture and filling a tensor that carries a completion
/// timeline, held back on the GPU, is answered at its submit with no wait on
/// the GPU, naming the value it signals on the tensor's timeline, which the
/// timeline reaches only once the GPU is let go. Meanwhile the helper's
/// order to rewrite the tensor is answered at once with that value to wait
/// for, and a checkout of the tensor, which waits for every batch binding it,
/// is refused once its wait runs out; let go, the checkout is answered.
///
/// Mental-revert: take a written storage buffer as ordered against its
/// readers only by its batch's wait, and the list held back is refused once
/// its wait runs out; order the rewrite by waiting for the batches binding
/// the tensor, and it is refused while held back too.
#[test]
fn a_list_writing_a_tensor_carrying_a_completion_timeline_is_answered_at_its_submit() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-signaled-tensor");
    let helper = AHelperDrawingAndFillingATensor::acquiring(
        &sandbox,
        "picture-beside-a-signaled-tensor",
        true,
    );
    let completion_timeline =
        the_completion_timeline_of_the_tensor(&sandbox, &helper.tensor_surface_id);

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let while_held_back = helper.draw_and_fill(&sandbox, "fill-1");
    let waited_while_held_back =
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    let signaled_while_held_back = completion_timeline
        .timeline()
        .current_value()
        .expect("the tensor's timeline reads");
    let checked_out_while_held_back = sandbox
        .host_inner()
        .wait_for_every_write_submitted_to_the_surface(&helper.tensor_surface_id);
    let rewrite_while_held_back = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-while-held-back",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let rewrite_ended = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-ends",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Ends,
    );
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let checked_out_once_let_go = sandbox
        .host_inner()
        .wait_for_every_write_submitted_to_the_surface(&helper.tensor_surface_id);
    gpu.drain();

    let EscalateResponse::Ok(answered) = while_held_back else {
        panic!(
            "the list writing a tensor carrying a completion timeline was not answered at its \
             submit: {while_held_back:?}"
        );
    };
    assert_eq!(
        waited_while_held_back, 0,
        "the list writing a tensor carrying a completion timeline waited on the GPU"
    );
    let named = answered
        .tensor_completions_after_the_run
        .iter()
        .flatten()
        .find(|completion| completion.surface_id == helper.tensor_surface_id)
        .expect("the reply names the value the list signals on the tensor's timeline");
    let named_value: u64 = named
        .timeline_value
        .parse()
        .expect("a decimal timeline value");
    assert!(
        signaled_while_held_back < named_value,
        "the tensor's timeline reached {signaled_while_held_back}, the value the list names \
         ({named_value}) or past it, while the GPU was held back from the list"
    );
    let EscalateResponse::Ok(rewrite_while_held_back) = rewrite_while_held_back else {
        panic!(
            "the order to rewrite the tensor waited for the batch binding it: \
             {rewrite_while_held_back:?}"
        );
    };
    assert_eq!(
        rewrite_while_held_back.timeline_value,
        Some(named_value.to_string()),
        "the order to rewrite the tensor did not name the value its writes wait for"
    );
    assert!(
        matches!(rewrite_ended, EscalateResponse::Ok(_)),
        "{rewrite_ended:?}"
    );
    assert!(
        checked_out_while_held_back.is_err(),
        "a checkout of the tensor was answered while the GPU was held back from writing it"
    );
    assert!(
        checked_out_once_let_go.is_ok(),
        "{checked_out_once_let_go:?}"
    );
    assert!(
        completion_timeline
            .timeline()
            .current_value()
            .expect("the tensor's timeline reads")
            >= named_value,
        "the checkout was answered before the list's write of the tensor completed"
    );
}

/// A batch whose draw only reads a tensor carrying a completion timeline,
/// held back on the GPU, is answered at its submit naming the value it
/// signals on the tensor's timeline. The helper's order to rewrite the tensor
/// is answered at once with a value at least that one, which the timeline has
/// not reached while the GPU is held: the helper's writes wait for the read.
///
/// Fail-without-fix: signal a tensor's timeline only from a batch writing it,
/// and the read names no value, nor does the rewrite wait for it.
#[test]
fn a_batch_only_reading_a_tensor_signals_its_completion_timeline() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-read-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-read-tensor");
    let completion_timeline =
        the_completion_timeline_of_the_tensor(&sandbox, &helper.tensor_surface_id);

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
    let read_while_held_back = draw(&sandbox, &helper.registry, helper.drawing("read-1"));
    let rewrite_while_held_back = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-while-the-read-is-held-back",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let reached_while_held_back = completion_timeline
        .timeline()
        .current_value()
        .expect("the tensor's timeline reads");
    let rewrite_ended = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-ends",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Ends,
    );
    gpu.let_go();
    gpu.drain();

    let EscalateResponse::Ok(read) = read_while_held_back else {
        panic!("the batch only reading the tensor was not answered: {read_while_held_back:?}");
    };
    let read_value: u64 = read
        .tensor_completions_after_the_run
        .iter()
        .flatten()
        .find(|completion| completion.surface_id == helper.tensor_surface_id)
        .expect("the read names the value it signals on the tensor's timeline")
        .timeline_value
        .parse()
        .expect("a decimal timeline value");
    let EscalateResponse::Ok(rewrite) = rewrite_while_held_back else {
        panic!("the order to rewrite the tensor was not answered: {rewrite_while_held_back:?}");
    };
    let rewrite_waits_for: u64 = rewrite
        .timeline_value
        .as_deref()
        .expect("the order to rewrite the tensor names a value to wait for")
        .parse()
        .expect("a decimal timeline value");
    assert!(
        rewrite_waits_for >= read_value,
        "the rewrite waits for {rewrite_waits_for}, short of the read's {read_value}"
    );
    assert!(
        reached_while_held_back < rewrite_waits_for,
        "the tensor's timeline reached {reached_while_held_back} while the GPU was held back \
         from the read, past the {rewrite_waits_for} the rewrite waits for"
    );
    assert!(
        matches!(rewrite_ended, EscalateResponse::Ok(_)),
        "{rewrite_ended:?}"
    );
}

/// A tick of a retained program dispatching a kernel that writes a tensor
/// carrying a completion timeline is still answered only once the GPU has
/// run it: the tick's answer names no value on the tensor's timeline, so the
/// helper could not order its rewrite of the tensor after the write.
///
/// Mental-revert: take a tick's answer as naming the values it signals, and
/// the tick held back is answered at its submit.
#[test]
fn a_retained_programs_tick_writing_a_tensor_is_answered_only_once_written() {
    let helper = HelperDeclaringPrograms::of_the_node("tensor_filler");
    let acquired = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "int32".to_string(),
            shape: vec![4],
            node_output_pool: None,
        }),
    );
    let EscalateResponse::Ok(acquired) = acquired else {
        panic!("acquiring a tensor storage buffer failed: {acquired:?}");
    };
    the_completion_timeline_of_the_tensor(&helper.sandbox, &acquired.handle_id);
    let fill = a_compute_kernel(&helper, FILL_THE_SCORES_SLANG);
    let kept = helper.declare_ok(a_program(
        "tensor filler",
        vec![EscalateRequestFrameProgramResource::SurfaceId(
            acquired.handle_id,
        )],
        vec![a_dispatch(&fill, &[("scores", 0)])],
        Vec::new(),
    ));

    let host_device = Arc::clone(&helper.sandbox.host_inner().device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    helper
        .sandbox
        .host_inner()
        .hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
    let (answered_while_held_back, once_let_go) = answered_while_held_back_or_once_let_go(
        &host_device,
        &gate,
        || {},
        || helper.tick(&a_delta_of(&kept, 1)).outcome(),
    );

    assert!(
        answered_while_held_back.is_none(),
        "the tick writing a tensor was answered while the GPU was held back: \
         {answered_while_held_back:?}"
    );
    assert_eq!(
        once_let_go,
        Some(Some(FrameProgramTickOutcome::Completed)),
        "the tick was not answered once written"
    );
}

/// A tensor a helper acquires carries a completion timeline where the device
/// exports a timeline semaphore, one that exports, and none where it exports
/// none.
///
/// Mental-revert: give an acquired tensor no completion timeline, and on a
/// device that exports one it carries none.
#[test]
fn a_tensor_acquired_carries_a_completion_timeline_where_the_device_exports_one() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let acquired = answered(
        &sandbox,
        &registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "float32".to_string(),
            shape: vec![4],
            node_output_pool: None,
        }),
    );
    let EscalateResponse::Ok(acquired) = acquired else {
        panic!("acquiring a tensor storage buffer failed: {acquired:?}");
    };
    let tensor = sandbox
        .host_inner()
        .buffer_of_the_slot_in_the_parent_wide_map(&acquired.handle_id)
        .expect("the helper's tensor is in the parent-wide map");
    let device_exports_a_timeline = sandbox
        .host_inner()
        .device()
        .inner
        .supports_semaphore_export();

    assert_eq!(
        tensor
            .completion_timeline()
            .map(|completion_timeline| completion_timeline.timeline().is_exportable()),
        device_exports_a_timeline.then_some(true),
        "the tensor's completion timeline does not follow whether the device exports one"
    );
}
