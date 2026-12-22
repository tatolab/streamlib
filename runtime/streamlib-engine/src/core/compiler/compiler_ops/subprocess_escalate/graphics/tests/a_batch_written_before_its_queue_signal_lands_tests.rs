// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch answered at its submit, held back on the GPU past the bound on a
//! wait for its submission and its write then seen complete, read with its
//! queue value not reached: the helper's next batch does not take the GPU for
//! hung, and a later poll retires the batch with its GPU times once its queue
//! value is reached; its project's step coordinator, reading the budget of
//! frames in flight, frees its frame's place in the budget and reads the frame
//! again until its queue value lands. Read so twice the bound after its
//! submit, or read with no value of it reached past the bound, the GPU is
//! taken for hung.
//!
//! A read that is to find the batch past the bound and under twice it is made
//! with the batch's age set by the test, so a loaded machine slipping past
//! twice the bound before the read does not take the GPU for hung.

use std::sync::Arc;
use std::time::Duration;

use super::super::PassListAdmission;
use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::batches_held_back_under_test::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, drawing_into, kernels_drawing_frames,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu_sandbox;
use crate::core::context::{NextBatchCompletionReadUnderTest, ProjectClock, ProjectClockSpec};
use crate::core::runtime::{
    NextStepOpening, open_the_step_after_once_no_node_is_at_its_graphics_budget,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SURFACE_ID: &str = "written-before-its-queue-signal-lands";

/// The read of a batch past [`A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER`] and
/// under twice it with its queue value not reached, whatever the wall clock
/// read since its submit.
const FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT:
    NextBatchCompletionReadUnderTest =
    NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReachedRunningFor(
        Duration::from_millis(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER.as_millis() as u64 * 3 / 2),
    );

/// The read of a batch twice [`A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER`] after
/// its submit with its queue value not reached.
const FINDS_ITS_QUEUE_VALUE_NOT_REACHED_TWICE_THE_BOUND_AFTER_ITS_SUBMIT:
    NextBatchCompletionReadUnderTest =
    NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReachedRunningFor(
        Duration::from_millis(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER.as_millis() as u64 * 2),
    );

/// Draw `kernel_id` into the picture in `frame_number`, where it names one,
/// held back on the GPU while a checkout of the picture runs out, so the
/// batch is past the bound once let go; then let the GPU go and see the write
/// complete through a checkout. Every later wait on a batch's submission is
/// left bounded at [`A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER`].
fn drawn_past_the_bound_and_seen_written(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
    frame_number: Option<u64>,
) -> EscalateResponseOk {
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let mut batch = batch_of_one_under_test(drawing_into("held-back", kernel_id, SURFACE_ID));
    batch.frame_number = frame_number;
    let held_back = handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        frame_program_of(batch),
    )
    .expect("must produce a response");
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let checked_out_while_held_back =
        host.wait_for_every_write_submitted_to_the_surface(SURFACE_ID);
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let checked_out_once_let_go = host.wait_for_every_write_submitted_to_the_surface(SURFACE_ID);
    host.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));

    let EscalateResponse::Ok(held_back) = held_back else {
        panic!("the batch held back was not answered at its submit: {held_back:?}");
    };
    assert!(
        checked_out_while_held_back.is_err(),
        "a checkout was answered while the GPU was held back from drawing the picture"
    );
    assert!(
        checked_out_once_let_go.is_ok(),
        "{checked_out_once_let_go:?}"
    );
    held_back
}

/// The helper's next batch drawn once `read` is what the next read of
/// whether a batch completed finds and every wait on a batch's submission is
/// bounded at `longest_a_wait`, after a batch held back past
/// [`A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER`] and seen written.
fn the_next_batch_after_one_held_back_reading(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    read: NextBatchCompletionReadUnderTest,
    longest_a_wait: std::time::Duration,
) -> (EscalateResponseOk, EscalateResponse) {
    let host = sandbox.host_inner();
    let frames = kernels_drawing_frames(sandbox, registry, &[1, 2]);
    let held_back = drawn_past_the_bound_and_seen_written(sandbox, registry, &frames[0], None);
    host.wait_on_a_batchs_submission_at_most(Some(longest_a_wait));
    host.have_the_next_batch_completion_read_find(read);
    let next = draw(
        sandbox,
        registry,
        drawing_into("frame-2", &frames[1], SURFACE_ID),
    );
    host.wait_on_a_batchs_submission_at_most(None);
    (held_back, next)
}

/// The helper's next batch reads the held-back batch with its queue value not
/// reached and the value it signals on the picture reached: it is answered,
/// the held-back batch neither taken for hung nor retired, and the node is
/// not failed. A later poll, its queue value reached, retires it with its GPU
/// times, which are present where the queue writes them, and no wait on the
/// GPU.
#[test]
fn a_batch_whose_write_is_seen_complete_before_its_queue_value_is_retired_by_a_later_poll() {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let (held_back, next) = the_next_batch_after_one_held_back_reading(
        &sandbox,
        &registry,
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT,
        A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER,
    );

    let EscalateResponse::Ok(next) = next else {
        panic!("the next batch was refused: {next:?}");
    };
    let held_back_batch_number = held_back
        .batch_number
        .expect("a batch's reply carries its number");
    assert!(
        !next
            .gpu_times_of_completed_batches
            .iter()
            .flatten()
            .any(|times| times.batch_number == held_back_batch_number),
        "batch {held_back_batch_number} was retired before its queue value was reached: {next:?}"
    );
    assert_eq!(
        registry.failure_the_node_reported_of_itself(),
        None,
        "the node was failed for a batch the GPU had finished"
    );
    let waits_before = host.counted_host_waits_on_gpu_work_count();
    let [held_back_times, next_times] =
        gpu_times_later_replies_carry_for(&sandbox, &registry, [&held_back, &next]);
    let waited = host.counted_host_waits_on_gpu_work_count() - waits_before;
    assert_eq!(waited, 0, "retiring the held-back batch waited on the GPU");
    assert_eq!(
        held_back_times.gpu_execution_ms.is_some(),
        next_times.gpu_execution_ms.is_some(),
        "the held-back batch was retired without the GPU times the queue writes: \
         {held_back_times:?}, next to {next_times:?}"
    );
}

/// The GPU times the helper's replies carry for each batch `answered`
/// answered, asked for with batches of nothing until replies have carried
/// every one.
fn gpu_times_later_replies_carry_for<const BATCHES: usize>(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    answered: [&EscalateResponseOk; BATCHES],
) -> [EscalateResponseGpuTimesOfACompletedBatch; BATCHES] {
    let batch_numbers = answered.map(|reply| {
        reply
            .batch_number
            .expect("a batch's reply carries its number")
    });
    let mut carried: [Option<EscalateResponseGpuTimesOfACompletedBatch>; BATCHES] =
        std::array::from_fn(|_| None);
    let asking_since = std::time::Instant::now();
    while carried.iter().any(Option::is_none) {
        assert!(
            asking_since.elapsed() < std::time::Duration::from_secs(10),
            "no reply carried the GPU times of every batch of {batch_numbers:?}"
        );
        let EscalateResponse::Ok(reply) = handle_escalate_op(
            sandbox,
            registry,
            &WhatAHelperPlacedNodeReaches::default(),
            batch_of("asking-for-the-gpu-times", Vec::new()),
        )
        .expect("must produce a response") else {
            panic!("a batch of nothing failed");
        };
        for times in reply.gpu_times_of_completed_batches.into_iter().flatten() {
            if let Some(index) = batch_numbers.iter().position(|&n| n == times.batch_number) {
                carried[index] = Some(times);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    carried.map(|times| times.expect("every batch's GPU times were carried"))
}

/// The helper's next batch reads the held-back batch with only the value it
/// signals on the picture reached twice the bound after its submit, as a hung
/// batch whose surface another signaler raised is read: it is refused naming
/// the held-back batch and the hang, and the node is failed.
#[test]
fn a_batch_with_only_its_write_seen_complete_twice_the_bound_after_its_submit_is_taken_for_hung() {
    let sandbox = a_gpu_sandbox();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let (_, next) = the_next_batch_after_one_held_back_reading(
        &sandbox,
        &registry,
        NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReached,
        A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER / 2,
    );

    let refusal = refusal_message(next);
    assert!(
        refusal.contains("batch 0")
            && refusal.contains("writes seen complete")
            && refusal.contains("taken for hung"),
        "the next batch is refused naming the hung batch: {refusal}"
    );
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(failure.contains("taken for hung"), "{failure}");
}

/// The helper's next batch reads the held-back batch past the bound with no
/// value of it reached, as a batch still running on a hung GPU is read: it is
/// refused naming the held-back batch and the hang, and the node is failed.
#[test]
fn a_batch_with_no_value_of_it_reached_past_the_bound_is_taken_for_hung() {
    let sandbox = a_gpu_sandbox();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let (_, next) = the_next_batch_after_one_held_back_reading(
        &sandbox,
        &registry,
        NextBatchCompletionReadUnderTest::FindsNoValueOfItReached,
        A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER,
    );

    let refusal = refusal_message(next);
    assert!(
        refusal.contains("batch 0") && refusal.contains("taken for hung"),
        "the next batch is refused naming the hung batch: {refusal}"
    );
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(failure.contains("taken for hung"), "{failure}");
}

/// The project's step coordinator opening each step after the first once no
/// node is at its budget, after a frame held back past the bound and seen
/// written, with no further batch of the node: before each opening, the next
/// of `reads` is what the next read of whether a batch completed finds. Each
/// opening, and the counted host waits on the GPU they made.
fn the_steps_after_a_frame_held_back_opening<const OPENINGS: usize>(
    reads: [NextBatchCompletionReadUnderTest; OPENINGS],
) -> ([NextStepOpening; OPENINGS], usize) {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::Stepped {
        step_ns: 1_000_000,
        pace: None,
        stop_after_steps: None,
    }));
    assert_eq!(project_clock.open_the_waiting_step(), Some(0));
    host.graphics_frames_in_flight_budget()
        .follow_the_project_clock(Arc::clone(&project_clock));
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    drawn_past_the_bound_and_seen_written(&sandbox, &registry, &frames[0], Some(0));
    let (_stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
    let waits_before = host.counted_host_waits_on_gpu_work_count();
    let mut step_index = 0;
    let openings = reads.map(|read| {
        host.have_the_next_batch_completion_read_find(read);
        let opening = open_the_step_after_once_no_node_is_at_its_graphics_budget(
            &project_clock,
            host,
            step_index,
            std::time::Duration::from_millis(20),
            &stop_request_arrival,
        );
        step_index += 1;
        opening
    });
    let waited = host.counted_host_waits_on_gpu_work_count() - waits_before;
    host.wait_on_a_batchs_submission_at_most(None);
    (openings, waited)
}

/// The step coordinator reads the project's budget of frames in flight and
/// finds the held-back frame's queue value not reached and the value it
/// signals on the picture reached: the frame's place in the budget is freed,
/// the next step opens, and the coordinator did not wait on the GPU.
#[test]
fn the_step_coordinator_lets_go_of_a_frame_whose_write_is_seen_complete() {
    let ([opening], waited) = the_steps_after_a_frame_held_back_opening([
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT,
    ]);
    assert!(
        matches!(opening, NextStepOpening::Opened),
        "the next step did not open: {opening:?}"
    );
    assert_eq!(waited, 0, "the step coordinator waited on the GPU");
}

/// The step coordinator of a project on a free clock reads the frames of a node that draws a
/// frame and sends nothing more: the frame, its write seen complete and its queue value not
/// reached twice the bound after its submit, fails the node naming it.
///
/// Fail-without-fix: with the node's frames read only at its next batch, a quiet node's hung
/// frame is never told.
#[test]
fn a_quiet_nodes_frame_whose_queue_value_never_lands_fails_the_node() {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    drawn_past_the_bound_and_seen_written(&sandbox, &registry, &frames[0], Some(0));
    let read_running_for = |running_for| {
        host.have_the_next_batch_completion_read_find(
            NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReachedRunningFor(running_for),
        );
        host.graphics_frames_in_flight_budget()
            .fail_each_node_with_a_frame_taken_for_hung(host);
    };
    let bound = host.longest_a_wait_on_a_batchs_submission();

    read_running_for(bound + bound / 2);
    let failure_before_twice_the_bound = registry.failure_the_node_reported_of_itself();
    read_running_for(bound * 2);
    host.wait_on_a_batchs_submission_at_most(None);

    assert_eq!(failure_before_twice_the_bound, None);
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed with no further batch");
    assert!(
        failure.contains("frame 0") && failure.contains("taken for hung"),
        "{failure}"
    );
}

/// The step coordinator reads the held-back frame past the bound with no
/// value of it reached, as a frame still running on a hung GPU is read: the
/// project's next step fails naming the hang.
#[test]
fn the_step_coordinator_takes_a_frame_with_no_value_of_it_reached_past_the_bound_for_hung() {
    let ([opening], _) = the_steps_after_a_frame_held_back_opening([
        NextBatchCompletionReadUnderTest::FindsNoValueOfItReached,
    ]);
    match opening {
        NextStepOpening::TheGpuFailed(reason) => assert!(
            reason.contains("frame 0") && reason.contains("taken for hung"),
            "the next step failed naming another reason: {reason}"
        ),
        other => panic!("the next step did not fail on the hung GPU: {other:?}"),
    }
}

/// The step coordinator frees the place in the budget of a frame whose write
/// is seen complete, opening the next step, and with no further batch of the
/// node reads the frame again at the step after: still with its queue value
/// not reached twice the bound after its submit, the frame is taken for hung,
/// and the project's next step fails naming it.
#[test]
fn the_step_coordinator_takes_a_frame_whose_write_is_seen_complete_for_hung_twice_the_bound_after_its_submit()
 {
    let ([first_opening, second_opening], _) = the_steps_after_a_frame_held_back_opening([
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT,
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_TWICE_THE_BOUND_AFTER_ITS_SUBMIT,
    ]);
    assert!(
        matches!(first_opening, NextStepOpening::Opened),
        "the step after the first did not open: {first_opening:?}"
    );
    match second_opening {
        NextStepOpening::TheGpuFailed(reason) => assert!(
            reason.contains("frame 0")
                && reason.contains("writes seen complete")
                && reason.contains("taken for hung"),
            "the next step failed naming another reason: {reason}"
        ),
        other => panic!("the frame still landing was not taken for hung: {other:?}"),
    }
}

/// The node's frame `frame_number` admitted against the project's budget and
/// not submitted, so it counts as running while the admission is held.
fn admitted_and_not_submitted(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_number: u64,
) -> PassListAdmission {
    let mut pass_lists = registry.pass_lists_of_the_helper();
    let numbered = pass_lists.number_the_next_batch(Some(frame_number));
    pass_lists
        .admit(
            sandbox.host_inner(),
            numbered,
            crate::core::context::AFramePastTheBudget::IsDropped,
            || registry.what_tells_the_node_it_failed(),
        )
        .expect("reading the node's frames")
}

/// A node with its budget of frames in flight, one of them held back past
/// the bound and seen written, admits its next frame once the held-back
/// frame's queue value is read not reached and its write seen complete: the
/// frame's place in the budget is freed, and the frame is still tracked.
#[test]
fn a_frame_whose_write_is_seen_complete_frees_its_place_in_the_budget() {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let budget = host
        .graphics_frames_in_flight_budget()
        .frames_each_node_may_have_in_flight() as u64;
    let running: Vec<_> = (1..budget)
        .map(|frame_number| {
            let admission = admitted_and_not_submitted(&sandbox, &registry, frame_number);
            assert!(
                matches!(admission, PassListAdmission::Admitted(Some(_))),
                "frame {frame_number} was not admitted under the budget"
            );
            admission
        })
        .collect();
    drawn_past_the_bound_and_seen_written(&sandbox, &registry, &frames[0], Some(0));
    host.have_the_next_batch_completion_read_find(
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT,
    );
    let next = admitted_and_not_submitted(&sandbox, &registry, budget);
    let tracked = registry.pass_lists_of_the_helper().frames_tracked();
    host.wait_on_a_batchs_submission_at_most(None);

    match &next {
        PassListAdmission::Admitted(Some(_)) => {}
        PassListAdmission::Admitted(None) => panic!("the next frame reserved nothing"),
        PassListAdmission::DroppedAtTheFramesInFlightBudget { frames_in_flight } => panic!(
            "the next frame was dropped with {frames_in_flight} frames in flight: the frame \
             whose write is seen complete still counted"
        ),
    }
    assert_eq!(
        tracked,
        budget as usize + 1,
        "the frame whose write is seen complete was not tracked until its queue value lands"
    );
    drop(running);
}

/// A frame whose write is seen complete, tracked while its queue value lands,
/// is no longer tracked once a read of the budget finds its queue value
/// reached.
#[test]
fn a_frame_whose_queue_value_lands_is_no_longer_tracked() {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    drawn_past_the_bound_and_seen_written(&sandbox, &registry, &frames[0], Some(0));
    host.have_the_next_batch_completion_read_find(
        FINDS_ITS_QUEUE_VALUE_NOT_REACHED_BETWEEN_THE_BOUND_AND_TWICE_IT,
    );
    let running_while_landing = registry
        .pass_lists_of_the_helper()
        .frames_in_flight(host)
        .expect("reading the node's frames");
    let tracked_while_landing = registry.pass_lists_of_the_helper().frames_tracked();
    host.wait_on_a_batchs_submission_at_most(None);
    let reading_since = std::time::Instant::now();
    let mut tracked_once_landed = tracked_while_landing;
    while tracked_once_landed > 0 && reading_since.elapsed() < Duration::from_secs(10) {
        registry
            .pass_lists_of_the_helper()
            .frames_in_flight(host)
            .expect("reading the node's frames");
        tracked_once_landed = registry.pass_lists_of_the_helper().frames_tracked();
        std::thread::sleep(Duration::from_millis(1));
    }

    assert_eq!(
        (running_while_landing, tracked_while_landing),
        (0, 1),
        "the frame whose write is seen complete was counted, or not tracked, while its queue \
         value landed"
    );
    assert_eq!(
        tracked_once_landed, 0,
        "the frame was still tracked once its queue value was reached"
    );
}
