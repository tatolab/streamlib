// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node running ahead of a GPU held back from drawing: its frames past its
//! project's budget of frames in flight are dropped where the project's clock
//! runs on its own, and none is where it runs behind the step barrier, whose
//! next step is held instead. Nothing waits on the GPU on the CPU meanwhile. A
//! GPU held back past the longest a batch's submission may run is taken for
//! hung, and fails the node or the stepped project.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::{
    HELD_BACK_FOR, picture_whose_writes_signal, red_of_every_pixel,
};
use super::batches_held_back_under_test::{A_BATCH_REACHES_THE_QUEUE_WITHIN, drawing_into};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::context::{
    GraphicsFrameAdmission, ProjectClock, ProjectClockSpec, TickOfTheBeatAtOneDepth,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use streamlib_runtime_client_contract::local_api_wire_contract::GraphicsFramesInFlight;

/// The frames the test draws ahead of the held-back GPU.
const FRAMES_DRAWN_AHEAD: u64 = 8;

/// How often a coordinator waiting on the GPU reads the budget again with no
/// frame completing, in place of the engine's own 5 ms: long enough to tell a
/// step opened by a frame completing from one opened by reading again.
const THE_BUDGET_IS_READ_AGAIN_EVERY: Duration = Duration::from_secs(5);

/// The longest a batch's submission may run, in place of the engine's own,
/// for a test that holds the GPU back past it to see the hang found.
const A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER: Duration = Duration::from_millis(200);

/// Each `(kernel id, frame number)` drawing that frame number over a picture,
/// through a ring of slots wide enough that no batch the test submits waits for
/// a free one: the ring bounds a kernel's draws in flight on its own.
fn kernels_drawing_frames_through_every_slot(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_numbers: &[u8],
) -> Vec<String> {
    frame_numbers
        .iter()
        .map(|&frame_number| {
            let mut registration = register_from_slang(
                &format!("drawn-ahead-frame-{frame_number}"),
                &frame_number_fragment_slang(frame_number),
            );
            registration.descriptor_sets_in_flight = FRAMES_DRAWN_AHEAD as u32 + 1;
            register_graphics_kernel_or_panic(sandbox, registry, registration).handle_id
        })
        .collect()
}

/// A draw of `kernel_id` over `surface_id` in the node's frame `frame_number`,
/// answered.
fn drawn_in_frame(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
    surface_id: &str,
    frame_number: u64,
) -> EscalateResponseOk {
    let mut batch = batch_of_one_under_test(drawing_into(
        &format!("frame-{frame_number}"),
        kernel_id,
        surface_id,
    ));
    {
        batch.frame_number = Some(frame_number);
    }
    let request = frame_program_of(batch);
    match handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("must produce a response")
    {
        EscalateResponse::Ok(answered) => answered,
        other => panic!("frame {frame_number} was refused: {other:?}"),
    }
}

/// How many of the node's frames are still running on the GPU.
fn frames_in_flight(sandbox: &GpuContextLimitedAccess, registry: &EscalateHandleRegistry) -> usize {
    registry
        .pass_lists_of_the_helper()
        .frames_in_flight(sandbox.host_inner())
        .expect("the node's frames are read")
}

/// Wait, without blocking on the GPU, until none of the node's frames runs.
fn wait_until_no_frame_runs(sandbox: &GpuContextLimitedAccess, registry: &EscalateHandleRegistry) {
    let waiting_since = Instant::now();
    while frames_in_flight(sandbox, registry) > 0 {
        assert!(
            waiting_since.elapsed() < A_BATCH_REACHES_THE_QUEUE_WITHIN,
            "the node's frames never completed once the GPU was let go"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A node draws frame after frame while the GPU is held back from its first.
/// Its first frames up to the budget are answered at their submit, and every
/// later one is dropped, counted, and said so in its reply: the frames in
/// flight never pass the budget, and no batch waited on the GPU. A second
/// batch of a frame already in flight still goes. Let go, the frames complete
/// and the next frame draws.
///
/// Fail-without-fix: hold every project to the default, and a project naming
/// one frame has two in flight.
#[test]
fn a_node_ahead_of_a_held_gpu_has_its_frames_past_the_projects_budget_dropped_and_waits_for_none() {
    for frames in 1..=GraphicsFramesInFlight::MOST {
        a_node_ahead_of_a_held_gpu_in_a_project_naming(
            GraphicsFramesInFlight::of(frames).expect("a count a project names"),
        );
    }
}

fn a_node_ahead_of_a_held_gpu_in_a_project_naming(frames_named: GraphicsFramesInFlight) {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (picture, _) = picture_whose_writes_signal(&sandbox, "drawn-ahead-of-the-gpu");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1, 2]);
    let budget = host.graphics_frames_in_flight_budget();
    budget.let_each_node_have_in_flight(frames_named);
    let frames_each_node_may_have_in_flight = frames_named.frames() as usize;

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let waits_before = host.counted_host_waits_on_gpu_work_count();
    let dropped_before = budget.frames_dropped();
    let mut frames_dropped = Vec::new();
    let mut deepest = 0;
    for frame_number in 0..FRAMES_DRAWN_AHEAD {
        let answered = drawn_in_frame(
            &sandbox,
            &registry,
            &frames[0],
            "drawn-ahead-of-the-gpu",
            frame_number,
        );
        if answered.dropped_at_the_frames_in_flight_budget == Some(true) {
            assert!(
                answered.texture_layouts_after_the_run.is_none(),
                "a dropped frame's reply names no layout: nothing of it was submitted"
            );
            frames_dropped.push(frame_number);
        }
        deepest = deepest.max(frames_in_flight(&sandbox, &registry));
    }
    let newest_frame_in_flight = frames_each_node_may_have_in_flight as u64 - 1;
    let second_batch_of_a_frame_in_flight = drawn_in_frame(
        &sandbox,
        &registry,
        &frames[0],
        "drawn-ahead-of-the-gpu",
        newest_frame_in_flight,
    );

    assert!(
        deepest <= frames_each_node_may_have_in_flight,
        "the node's frames in flight reached {deepest}, past its budget of \
         {frames_each_node_may_have_in_flight}"
    );
    assert_eq!(
        deepest, frames_each_node_may_have_in_flight,
        "the node's frames in flight never reached its budget, so the GPU was not held back"
    );
    assert_eq!(
        frames_dropped,
        (newest_frame_in_flight + 1..FRAMES_DRAWN_AHEAD).collect::<Vec<_>>(),
        "every frame past the budget, and only those, is dropped"
    );
    assert_eq!(
        budget.frames_dropped() - dropped_before,
        frames_dropped.len(),
        "every dropped frame is counted"
    );
    assert_eq!(
        second_batch_of_a_frame_in_flight.dropped_at_the_frames_in_flight_budget, None,
        "a later batch of a frame already in flight is part of that frame, and goes"
    );
    assert_eq!(
        host.counted_host_waits_on_gpu_work_count() - waits_before,
        0,
        "no batch waited on the GPU while it was held back"
    );

    gpu.let_go();
    wait_until_no_frame_runs(&sandbox, &registry);
    let after_the_gpu_caught_up = drawn_in_frame(
        &sandbox,
        &registry,
        &frames[1],
        "drawn-ahead-of-the-gpu",
        FRAMES_DRAWN_AHEAD,
    );
    assert_eq!(
        after_the_gpu_caught_up.dropped_at_the_frames_in_flight_budget, None,
        "once the GPU caught up, the next frame draws"
    );
    let pixels_not_frame_2 = red_of_every_pixel(&sandbox, picture.texture())
        .iter()
        .filter(|&&red| red != 2)
        .count();
    assert_eq!(
        pixels_not_frame_2, 0,
        "{pixels_not_frame_2} pixels are not the frame drawn once the GPU caught up"
    );
}

/// A stepped clock, behind the step barrier from its start, with its first
/// step open.
fn a_stepped_clock_with_its_first_step_open() -> Arc<ProjectClock> {
    let project_clock = a_stepped_clock_whose_first_step_waits();
    assert_eq!(project_clock.open_the_waiting_step(), Some(0));
    project_clock
}

/// A stepped clock, behind the step barrier from its start, whose first step
/// waits to be opened.
fn a_stepped_clock_whose_first_step_waits() -> Arc<ProjectClock> {
    Arc::new(ProjectClock::starting_now(ProjectClockSpec::Stepped {
        step_ns: 1_000_000,
        pace: None,
        stop_after_steps: None,
    }))
}

/// The GPU a test held back from the next batch of graphics draws, let go of
/// however the test ends.
pub(super) struct GpuHeldBackFromTheNextBatch {
    host_device: Arc<crate::vulkan::rhi::HostVulkanDevice>,
    gate: Arc<HostVulkanTimelineSemaphore>,
}

impl GpuHeldBackFromTheNextBatch {
    pub(super) fn holding(sandbox: &GpuContextLimitedAccess) -> Self {
        let host_device = Arc::clone(&sandbox.host_inner().device().inner);
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        sandbox
            .host_inner()
            .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
        Self { host_device, gate }
    }

    pub(super) fn let_go_on_drop(&self) -> GpuLetGoOnDrop<'_> {
        GpuLetGoOnDrop::holding_back(&self.host_device, &self.gate)
    }
}

/// On a project whose clock runs behind the step barrier, a node drawing frame
/// after frame while the GPU is held back has none dropped, and the step
/// coordinator does not open the next step while the node is at its budget:
/// let go, it opens it as the frames complete, long before it would read the
/// budget again.
#[test]
fn a_stepped_project_at_its_budget_drops_no_frame_and_opens_its_next_step_once_under_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let project_gpu = sandbox.host_inner();
    let project_clock = a_stepped_clock_with_its_first_step_open();
    project_gpu
        .graphics_frames_in_flight_budget()
        .follow_the_project_clock(Arc::clone(&project_clock));
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "drawn-in-steps");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);
    let dropped_before = project_gpu
        .graphics_frames_in_flight_budget()
        .frames_dropped();

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let (stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
    let (open_while_the_gpu_was_held, opening, opened_after) = std::thread::scope(|scope| {
        // Dropped before the scope joins the coordinator's thread, a panic included.
        let gpu = held_back.let_go_on_drop();
        for step in 0..FRAMES_DRAWN_AHEAD {
            let answered = drawn_in_frame(&sandbox, &registry, &frames[0], "drawn-in-steps", step);
            assert_eq!(
                answered.dropped_at_the_frames_in_flight_budget, None,
                "frame {step} was dropped, where a project behind the step barrier drops none"
            );
        }
        let opening = scope.spawn(|| {
            crate::core::runtime::open_the_step_after_once_no_node_is_at_its_graphics_budget(
                &project_clock,
                project_gpu,
                0,
                THE_BUDGET_IS_READ_AGAIN_EVERY,
                &stop_request_arrival,
            )
        });
        let held_since = Instant::now();
        while !opening.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let open_while_the_gpu_was_held = project_clock.step_open_behind_the_barrier();
        gpu.let_go();
        let let_go_at = Instant::now();
        while !opening.is_finished() && let_go_at.elapsed() < A_BATCH_REACHES_THE_QUEUE_WITHIN {
            std::thread::sleep(Duration::from_millis(5));
        }
        let opened_after = let_go_at.elapsed();
        if !opening.is_finished() {
            let _ = stop_requested.try_send(());
        }
        let opening = opening.join().expect("the coordinator's thread");
        (open_while_the_gpu_was_held, opening, opened_after)
    });
    assert_eq!(
        open_while_the_gpu_was_held,
        Some(0),
        "the next step opened while the node had its budget of frames on the held-back GPU"
    );
    assert_eq!(
        opening,
        crate::core::runtime::NextStepOpening::Opened,
        "the next step stayed shut once the GPU caught up"
    );
    assert!(
        opened_after < THE_BUDGET_IS_READ_AGAIN_EVERY / 2,
        "the next step opened {opened_after:?} after the GPU was let go: at the next reading of \
         the budget, not as the frame holding the node there completed"
    );
    assert_eq!(project_clock.step_open_behind_the_barrier(), Some(1));
    assert_eq!(
        project_gpu
            .graphics_frames_in_flight_budget()
            .frames_dropped()
            - dropped_before,
        0,
        "a project behind the step barrier drops no frame"
    );
}

/// A batch handed off at its submit whose GPU work never completes, held back
/// past the longest a batch's submission may run, fails its node at the
/// helper's next batch, naming the hang, rather than having every later frame
/// dropped.
#[test]
fn a_hung_gpu_fails_the_node_at_its_next_batch() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "drawn-on-a-hung-gpu");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let gpu = held_back.let_go_on_drop();
    host.wait_on_a_batchs_submission_at_most(Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER));
    let hung = drawn_in_frame(&sandbox, &registry, &frames[0], "drawn-on-a-hung-gpu", 0);
    assert_eq!(hung.dropped_at_the_frames_in_flight_budget, None);
    std::thread::sleep(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER * 2);
    let mut next =
        batch_of_one_under_test(drawing_into("frame-1", &frames[0], "drawn-on-a-hung-gpu"));
    next.frame_number = Some(1);
    let next = frame_program_of(next);
    let next = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        next,
    )
    .expect("must produce a response");
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    let refusal = refusal_message(next);
    assert!(
        refusal.contains("taken for hung"),
        "the next batch is refused naming the hang: {refusal}"
    );
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(failure.contains("taken for hung"), "{failure}");
}

/// A batch drawn outside any frame, which the budget does not count, whose GPU
/// work never completes, held back past the longest a batch's submission may
/// run, fails its node at the helper's next batch, naming the hang: its own
/// submission is read for the hang, not the node's frames.
#[test]
fn a_hung_gpu_under_a_batch_drawn_outside_a_frame_fails_the_node_at_its_next_batch() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "drawn-outside-a-frame");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let gpu = held_back.let_go_on_drop();
    host.wait_on_a_batchs_submission_at_most(Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER));
    let hung = draw(
        &sandbox,
        &registry,
        drawing_into("hung", &frames[0], "drawn-outside-a-frame"),
    );
    assert!(matches!(hung, EscalateResponse::Ok(_)), "{hung:?}");
    std::thread::sleep(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER * 2);
    let next = draw(
        &sandbox,
        &registry,
        drawing_into("next", &frames[0], "drawn-outside-a-frame"),
    );
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    let refusal = refusal_message(next);
    assert!(
        refusal.contains("taken for hung"),
        "the next batch is refused naming the hang: {refusal}"
    );
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(failure.contains("taken for hung"), "{failure}");
}

/// On a project behind the step barrier, a node's frame whose GPU work never
/// completes, held back past the longest a batch's submission may run, fails
/// the project's next step naming the hang, rather than holding it forever.
#[test]
fn a_hung_gpu_fails_a_stepped_projects_next_step() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let project_gpu = sandbox.host_inner();
    let project_clock = a_stepped_clock_with_its_first_step_open();
    project_gpu
        .graphics_frames_in_flight_budget()
        .follow_the_project_clock(Arc::clone(&project_clock));
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "stepped-on-a-hung-gpu");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let (stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
    let opening = std::thread::scope(|scope| {
        // Dropped before the scope joins the coordinator's thread, a panic included.
        let gpu = held_back.let_go_on_drop();
        for step in 0..2 {
            drawn_in_frame(
                &sandbox,
                &registry,
                &frames[0],
                "stepped-on-a-hung-gpu",
                step,
            );
        }
        project_gpu.wait_on_a_batchs_submission_at_most(Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER));
        let opening = scope.spawn(|| {
            crate::core::runtime::open_the_step_after_once_no_node_is_at_its_graphics_budget(
                &project_clock,
                project_gpu,
                0,
                Duration::from_millis(20),
                &stop_request_arrival,
            )
        });
        let watching_since = Instant::now();
        while !opening.is_finished() && watching_since.elapsed() < A_BATCH_REACHES_THE_QUEUE_WITHIN
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        if !opening.is_finished() {
            let _ = stop_requested.try_send(());
        }
        let opening = opening.join().expect("the coordinator's thread");
        project_gpu.wait_on_a_batchs_submission_at_most(None);
        gpu.let_go();
        gpu.drain();
        opening
    });
    match opening {
        crate::core::runtime::NextStepOpening::TheGpuFailed(reason) => assert!(
            reason.contains("taken for hung"),
            "the next step failed naming another reason: {reason}"
        ),
        other => panic!("the next step did not fail on the hung GPU: {other:?}"),
    }
    assert_eq!(
        project_clock.step_open_behind_the_barrier(),
        Some(0),
        "the next step opened on a hung GPU"
    );
}

/// A clock that has come to run behind the step barrier, as a scaled clock
/// sped past real time does, while a node has its budget of frames on the GPU
/// held back: the step it waits on is not opened until the node is under its
/// budget.
#[test]
fn a_waiting_step_opens_only_once_no_node_is_at_its_budget() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let project_gpu = sandbox.host_inner();
    let project_clock = a_stepped_clock_whose_first_step_waits();
    project_gpu
        .graphics_frames_in_flight_budget()
        .follow_the_project_clock(Arc::clone(&project_clock));
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "drawn-before-a-step-opens");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let (stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
    let (open_while_the_gpu_was_held, opening) = std::thread::scope(|scope| {
        // Dropped before the scope joins the coordinator's thread, a panic included.
        let gpu = held_back.let_go_on_drop();
        for frame in 0..2 {
            drawn_in_frame(
                &sandbox,
                &registry,
                &frames[0],
                "drawn-before-a-step-opens",
                frame,
            );
        }
        let opening = scope.spawn(|| {
            crate::core::runtime::open_the_waiting_step_once_no_node_is_at_its_graphics_budget(
                &project_clock,
                project_gpu,
                THE_BUDGET_IS_READ_AGAIN_EVERY,
                &stop_request_arrival,
            )
        });
        let held_since = Instant::now();
        while !opening.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let open_while_the_gpu_was_held = project_clock.step_open_behind_the_barrier();
        gpu.let_go();
        let let_go_at = Instant::now();
        while !opening.is_finished() && let_go_at.elapsed() < A_BATCH_REACHES_THE_QUEUE_WITHIN {
            std::thread::sleep(Duration::from_millis(5));
        }
        if !opening.is_finished() {
            let _ = stop_requested.try_send(());
        }
        let opening = opening.join().expect("the coordinator's thread");
        gpu.drain();
        (open_while_the_gpu_was_held, opening)
    });
    assert_eq!(
        open_while_the_gpu_was_held, None,
        "the waiting step opened while the node had its budget of frames on the held-back GPU"
    );
    assert_eq!(opening, crate::core::runtime::NextStepOpening::Opened);
    assert_eq!(project_clock.step_open_behind_the_barrier(), Some(0));
}

/// A tick is skipped at its roots while the members deeper on the beat still
/// have the budget of earlier ticks running, and runs at a depth whose own
/// and deeper members are under it, whatever its roots have running.
///
/// Fail-without-fix: read the tick's own depth alone, and its roots draw a
/// tick its followers then skip.
#[test]
fn a_tick_is_skipped_from_its_roots_on_while_deeper_members_are_behind() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    // A tick admitted and not yet submitted counts as running.
    let admitted = |depth: u32, number: u64| match budget
        .admit_a_member_of(
            gpu,
            &TickOfTheBeatAtOneDepth::numbered(depth, number),
            false,
        )
        .expect("the ticks running are read")
    {
        GraphicsFrameAdmission::Admitted(reservation) => Some(reservation),
        GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { .. } => None,
    };
    let of_the_followers = [admitted(1, 0), admitted(1, 1)];
    assert!(of_the_followers.iter().all(Option::is_some));
    assert!(
        admitted(0, 2).is_none(),
        "the followers are two ticks behind"
    );
    assert!(admitted(1, 2).is_none());
    drop(of_the_followers);

    let of_the_roots = [admitted(0, 3), admitted(0, 4)];
    assert!(of_the_roots.iter().all(Option::is_some));
    assert!(
        admitted(1, 3).is_some(),
        "its roots' own ticks hold no follower"
    );
    assert_eq!(budget.ticks_skipped(), 2);
}

/// A tick whose deeper members ask before its roots, as unlinked nodes do, is
/// not one of the ticks still running its roots are held to.
///
/// Fail-without-fix: count it among them, and its roots skip a tick with one
/// earlier one running, which its deeper members then draw without them.
#[test]
fn a_tick_its_deeper_members_began_first_does_not_hold_back_its_roots() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    let admitted = |depth: u32, number: u64| match budget
        .admit_a_member_of(
            gpu,
            &TickOfTheBeatAtOneDepth::numbered(depth, number),
            false,
        )
        .expect("the ticks running are read")
    {
        GraphicsFrameAdmission::Admitted(reservation) => Some(reservation),
        GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { .. } => None,
    };
    let _of_the_followers = [admitted(1, 0), admitted(1, 1)].map(|ran| ran.expect("it runs"));
    let _of_the_roots = admitted(0, 1).expect("one earlier tick is running");
    assert!(
        admitted(0, 2).is_none(),
        "the followers have two earlier ticks running"
    );
    assert_eq!(budget.ticks_skipped(), 1);
}

/// A member whose frame an earlier program of it already began goes on with it
/// in a tick skipped for a member that had begun none, whichever of them asks
/// first. The tick counts as skipped once a frame of it is dropped.
///
/// Fail-without-fix: answer a begun frame as the tick is answered, and a node
/// draws its frame's first programs and drops its last; have it run the tick
/// for them all, and the others submit past the budget.
#[test]
fn a_frame_already_begun_goes_on_in_a_tick_the_others_skip() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    let admitted = |tick: &TickOfTheBeatAtOneDepth, was_begun| match budget
        .admit_a_member_of(gpu, tick, was_begun)
        .expect("the ticks running are read")
    {
        GraphicsFrameAdmission::Admitted(reservation) => Some(reservation),
        GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { .. } => None,
    };
    let earlier = [0, 1].map(|number| TickOfTheBeatAtOneDepth::numbered(0, number));
    let _running = earlier
        .each_ref()
        .map(|tick| admitted(tick, false).expect("under the budget"));

    let skipped = TickOfTheBeatAtOneDepth::numbered(0, 2);
    assert!(admitted(&skipped, false).is_none());
    assert!(admitted(&skipped, true).is_some());
    assert!(admitted(&skipped, false).is_none());

    let begun_first = TickOfTheBeatAtOneDepth::numbered(0, 3);
    assert!(admitted(&begun_first, true).is_some());
    assert_eq!(
        budget.ticks_skipped(),
        1,
        "no frame of the tick was dropped yet"
    );
    assert!(admitted(&begun_first, false).is_none());
    assert!(admitted(&begun_first, false).is_none());
    assert_eq!(budget.ticks_skipped(), 2);
}

/// A tick counts for as long as any member of it may yet submit: the member
/// that asked first giving up leaves it counted for the others, and it is let
/// go of with the last of them.
///
/// Fail-without-fix: let the first member take the tick with it, and a third
/// tick runs beside the two still preparing.
#[test]
fn a_tick_counts_until_the_last_of_its_members_gives_up() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    let admitted = |tick: &TickOfTheBeatAtOneDepth| match budget
        .admit_a_member_of(gpu, tick, false)
        .expect("the ticks running are read")
    {
        GraphicsFrameAdmission::Admitted(reservation) => Some(reservation),
        GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { .. } => None,
    };
    let [
        of_two_members,
        of_one,
        past_the_budget,
        once_one_is_let_go_of,
    ] = [0, 1, 2, 3].map(|number| TickOfTheBeatAtOneDepth::numbered(0, number));
    let first_member = admitted(&of_two_members).expect("under the budget");
    let second_member = admitted(&of_two_members).expect("its tick runs");
    let _still_preparing = admitted(&of_one).expect("under the budget");

    drop(first_member);
    assert!(
        admitted(&past_the_budget).is_none(),
        "the second member of the first tick may yet submit"
    );
    drop(second_member);
    assert!(admitted(&once_one_is_let_go_of).is_some());
}

/// Ticks deciding at once take the budget's places between them and no more:
/// each is counted as it is decided.
///
/// Fail-without-fix: count a tick only once its member goes on to be
/// admitted, and ticks deciding together all read the places as free.
#[test]
fn ticks_deciding_at_once_never_take_more_than_the_budgets_places() {
    const TICKS_DECIDING_AT_ONCE: u64 = 8;
    const ROUNDS: u64 = 50;
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    for round in 0..ROUNDS {
        let every_tick_is_ready = std::sync::Barrier::new(TICKS_DECIDING_AT_ONCE as usize);
        let admitted: Vec<_> = std::thread::scope(|scope| {
            let deciding: Vec<_> = (0..TICKS_DECIDING_AT_ONCE)
                .map(|tick| {
                    let every_tick_is_ready = &every_tick_is_ready;
                    scope.spawn(move || {
                        let tick = TickOfTheBeatAtOneDepth::numbered(
                            0,
                            round * TICKS_DECIDING_AT_ONCE + tick,
                        );
                        every_tick_is_ready.wait();
                        budget
                            .admit_a_member_of(gpu, &tick, false)
                            .expect("the ticks running are read")
                    })
                })
                .collect();
            deciding
                .into_iter()
                .map(|deciding| deciding.join().expect("a tick decides"))
                .collect()
        });
        let ran = admitted
            .iter()
            .filter(|admission| matches!(admission, GraphicsFrameAdmission::Admitted(_)))
            .count();
        assert_eq!(ran, budget.frames_each_node_may_have_in_flight());
    }
}

/// How long the helper's wait for room for another frame took to answer.
fn waited_for_room(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> Duration {
    let request = serde_json::from_value(serde_json::json!({
        "op": "wait_for_room_for_another_frame",
        "request_id": "r-room",
    }))
    .expect("the wait is a request the wire names");
    let asked_at = Instant::now();
    match handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("the wait is answered")
    {
        EscalateResponse::Ok(_) => asked_at.elapsed(),
        refused @ EscalateResponse::Err(_) => panic!("the wait was refused: {refused:?}"),
    }
}

/// A node at its budget that asks for room before its next frame is answered
/// as the GPU completes one, and that frame is not dropped. With room it is
/// answered at once, as it is before its first frame; held back past the
/// longest wait it is answered with none, so a hung GPU holds no helper.
///
/// Fail-without-fix: answer without a wait, and the frame after is dropped.
#[test]
fn a_node_that_waits_for_room_before_its_next_frame_has_it_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let budget = sandbox.host_inner().graphics_frames_in_flight_budget();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "drawn-once-there-is-room");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames_through_every_slot(&sandbox, &registry, &[1]);
    let drawn = |frame_number| {
        drawn_in_frame(
            &sandbox,
            &registry,
            &frames[0],
            "drawn-once-there-is-room",
            frame_number,
        )
        .dropped_at_the_frames_in_flight_budget
    };
    let at_once = Duration::from_millis(50);
    assert!(waited_for_room(&sandbox, &registry) < at_once);

    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let gpu = held_back.let_go_on_drop();
    let frames_named = budget.frames_each_node_may_have_in_flight() as u64;
    assert_eq!(drawn(0), None);
    assert!(waited_for_room(&sandbox, &registry) < at_once);
    for frame_number in 1..frames_named {
        assert_eq!(drawn(frame_number), None);
    }
    let waited_on_a_held_gpu = waited_for_room(&sandbox, &registry);
    assert!(
        (Duration::from_millis(100)..Duration::from_secs(1)).contains(&waited_on_a_held_gpu),
        "the wait on a held GPU ended after {waited_on_a_held_gpu:?}"
    );

    let dropped_before = budget.frames_dropped();
    let waited = std::thread::scope(|scope| {
        let (asks, asked) = std::sync::mpsc::channel();
        let (sandbox, registry) = (&sandbox, &registry);
        let waiting = scope.spawn(move || {
            asks.send(()).expect("the test listens");
            waited_for_room(sandbox, registry)
        });
        asked.recv().expect("the waiting thread asks");
        std::thread::sleep(Duration::from_millis(20));
        gpu.let_go();
        waiting.join().expect("the waiting thread")
    });
    assert!(
        waited >= Duration::from_millis(15),
        "answered {waited:?} after it was asked, while the GPU was still held"
    );
    assert_eq!(drawn(frames_named), None, "there was room for it");
    assert_eq!(budget.frames_dropped(), dropped_before);
    wait_until_no_frame_runs(&sandbox, &registry);
}

/// A node that waits for room is held to the ticks still running at its depth
/// and deeper, as its next tick is; not in a project naming one frame in
/// flight, nor behind the step barrier.
///
/// Fail-without-fix: read the node's own frames alone, and it prepares a frame
/// of a tick skipped for its deeper members.
#[test]
fn a_node_waits_for_room_among_the_ticks_its_deeper_members_still_run() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let budget = gpu.graphics_frames_in_flight_budget();
    let node = budget.count_the_frames_of_a_new_node(Box::new(|_| {}));
    let _of_the_followers = [0, 1].map(|number| {
        budget
            .admit_a_member_of(gpu, &TickOfTheBeatAtOneDepth::numbered(1, number), false)
            .expect("the ticks running are read")
    });
    let longest_wait = Duration::from_millis(30);
    let waits_it_out_as = |node, depth| {
        let asked_at = Instant::now();
        budget
            .wait_until_another_frame_may_run(gpu, node, depth, longest_wait)
            .expect("the ticks running are read");
        asked_at.elapsed() >= longest_wait
    };
    assert!(
        waits_it_out_as(None, Some(0)),
        "a node whose first frame was dropped waits for its tick too"
    );
    let waits_it_out = |depth| waits_it_out_as(Some(&node), depth);
    assert!(waits_it_out(Some(0)), "its followers are two ticks behind");
    assert!(!waits_it_out(Some(2)), "nothing as deep as it runs");
    assert!(!waits_it_out(None), "it has no frame of its own running");

    budget.let_each_node_have_in_flight(GraphicsFramesInFlight::of(1).expect("one frame"));
    assert!(
        !waits_it_out(Some(0)),
        "one frame in flight is waited on by none"
    );
    budget.let_each_node_have_in_flight(GraphicsFramesInFlight::DEFAULT);
    budget.follow_the_project_clock(a_stepped_clock_with_its_first_step_open());
    assert!(
        !waits_it_out(Some(0)),
        "the next step waits for the GPU itself"
    );
}
