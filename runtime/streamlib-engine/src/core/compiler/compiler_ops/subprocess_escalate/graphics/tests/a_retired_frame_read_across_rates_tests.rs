// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame of a node on another rate whose pixels never come: a reader on a
//! live beat goes on drawing the version before it, and one that has none, that
//! insists on the frame, or that steps behind the step barrier is refused by
//! name.

use super::a_frame_read_across_rates_tests::{
    FrameTheGpuStillWrites, READER_TICKS_TO_EACH_PRODUCED_FRAME, an_inverting_reader_into, naming,
    naming_as_it_is_ready, painted_as_the_version, version_drawn_into,
};
use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::a_stepped_clock_with_on_its_beat;
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, a_camera_frame_painted, refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::context::{ClaimsOfOneFrame, SurfaceClaimedAgainstProducerReuse};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::FrameProgramTickRefusal;

/// A version awaited whose write never comes is retired, and its value signaled
/// with none: the reader goes on drawing the version before, awaits the next
/// one its producer names, and lets the retired one go.
///
/// Red with the retired version still awaited: its value is reached, so the
/// tick reads it, and it and every tick after are refused.
#[test]
fn a_reader_awaiting_a_version_never_drawn_awaits_the_next_instead() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("failing_producer", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("patient_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "never-drawn-seen");
    let reader = an_inverting_reader_into(&helper, "never-drawn-seen");
    let the_version_drawn_naming =
        |tick, frame| version_drawn_into("never-drawn-seen", &helper, &reader, tick, frame);
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    read_until_no_list_runs(&producer);
    assert_eq!(the_version_drawn_naming(1, &first), 1);
    let never_drawn = FrameTheGpuStillWrites::painted_as(&producer, 2);
    assert_eq!(the_version_drawn_naming(2, &never_drawn.frame), 1);

    give_up_the_write_of(&producer, &never_drawn);

    let next = FrameTheGpuStillWrites::painted_as(&producer, 3);
    assert_eq!(
        the_version_drawn_naming(3, &next.frame),
        1,
        "the tick draws the version before while the GPU still writes the next"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&never_drawn.surface_id),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "the version never drawn is let go"
    );
    next.finish();
    assert_eq!(the_version_drawn_naming(4, &next.frame), 3);
}

/// Retire `never_drawn`, a frame whose write never comes, then signal the value
/// its readers wait for.
fn give_up_the_write_of(producer: &HelperDeclaringPrograms, never_drawn: &FrameTheGpuStillWrites) {
    let retire = producer
        .registry
        .what_retires_frames_whose_pixels_never_come(
            producer.sandbox.host_inner(),
            vec![never_drawn.surface_id.clone()],
        );
    retire();
    never_drawn.finish();
}

/// On a live beat a 60 Hz reader over a 15 Hz producer one of whose pictures
/// failed names the retired frame on each tick until the next is handed over:
/// no tick is refused, each draws the version before, and then the next.
///
/// Red with a retired frame refused though the slot holds the version before:
/// the reader's node loses all four ticks.
#[test]
fn a_fast_reader_draws_the_version_before_while_it_names_one_that_failed() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("failing_once", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("unharmed_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "failed-picture-seen");
    let reader = an_inverting_reader_into(&helper, "failed-picture-seen");
    let mut tick = 0;
    let mut the_version_drawn_naming = |frame| {
        tick += 1;
        version_drawn_into("failed-picture-seen", &helper, &reader, tick, frame)
    };
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    read_until_no_list_runs(&producer);
    assert_eq!(the_version_drawn_naming(&first), 1);

    let failed = FrameTheGpuStillWrites::painted_as(&producer, 2);
    give_up_the_write_of(&producer, &failed);
    for _ in 0..READER_TICKS_TO_EACH_PRODUCED_FRAME {
        assert_eq!(the_version_drawn_naming(&failed.frame), 1);
    }

    let next = FrameTheGpuStillWrites::painted_as(&producer, 3);
    next.finish();
    for _ in 0..READER_TICKS_TO_EACH_PRODUCED_FRAME {
        assert_eq!(the_version_drawn_naming(&next.frame), 3);
    }
}

/// A reader naming a retired frame reads the version it awaited, once that one
/// is complete, not the older one it read last.
///
/// Red with only the version read last looked at: the tick draws the first
/// version again.
#[test]
fn a_reader_naming_a_retired_frame_moves_on_to_the_version_it_awaited() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("failing_third", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("moving_on_past_it", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "awaited-picture-seen");
    let reader = an_inverting_reader_into(&helper, "awaited-picture-seen");
    let mut tick = 0;
    let mut the_version_drawn_naming = |frame| {
        tick += 1;
        version_drawn_into("awaited-picture-seen", &helper, &reader, tick, frame)
    };
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    read_until_no_list_runs(&producer);
    assert_eq!(the_version_drawn_naming(&first), 1);

    let awaited = FrameTheGpuStillWrites::painted_as(&producer, 2);
    assert_eq!(the_version_drawn_naming(&awaited.frame), 1);
    awaited.finish();
    let failed = FrameTheGpuStillWrites::painted_as(&producer, 3);
    give_up_the_write_of(&producer, &failed);
    assert_eq!(the_version_drawn_naming(&failed.frame), 2);
}

/// A retired frame is refused by name where the slot naming it as it is ready
/// holds none from before, and where the slot insists on the frame it names.
///
/// Red with every retired frame passed over: the tick insisting on it draws
/// the version before.
#[test]
fn a_retired_frame_is_refused_where_none_is_held_before_or_the_slot_insists_on_it() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("failing_first", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("refused_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "retired-frame-seen");
    let reader = an_inverting_reader_into(&helper, "retired-frame-seen");
    let failed = FrameTheGpuStillWrites::painted_as(&producer, 1);
    give_up_the_write_of(&producer, &failed);
    let retired = Some(FrameProgramTickRefusal::ImportedFrameRetired);

    let holding_none = helper.tick(&naming_as_it_is_ready(&reader, 1, &failed.frame));
    assert_eq!(refusal_of(&holding_none), retired);

    let drawn = a_camera_frame_painted(&producer, painted_as_the_version(2));
    read_until_no_list_runs(&producer);
    helper.tick_ran(&naming_as_it_is_ready(&reader, 2, &drawn));
    let insisting = helper.tick(&naming(&reader, 3, &failed.frame));
    assert_eq!(refusal_of(&insisting), retired);
    read_until_no_list_runs(&helper);
}

/// Behind the step barrier a retired frame of another rate is refused by name,
/// though the slot holds the version before: a stepped project waits for each
/// picture it names, and an older one drawn in its place would pass for it. The
/// next picture is read.
///
/// Red with the barrier not asked after: the tick draws the version before.
#[test]
fn a_retired_frame_of_another_rate_is_refused_behind_the_step_barrier() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    gpu.graphics_frames_in_flight_budget()
        .follow_the_project_clock(a_stepped_clock_with_on_its_beat(&[]));
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("failing_step", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("refused_step", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "failed-step-seen");
    let reader = an_inverting_reader_into(&helper, "failed-step-seen");
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    helper.tick_ran(&naming_as_it_is_ready(&reader, 1, &first));
    read_until_no_list_runs(&helper);

    let failed = FrameTheGpuStillWrites::painted_as(&producer, 2);
    give_up_the_write_of(&producer, &failed);
    let naming_the_failed_one = helper.tick(&naming_as_it_is_ready(&reader, 2, &failed.frame));
    assert_eq!(
        refusal_of(&naming_the_failed_one),
        Some(FrameProgramTickRefusal::ImportedFrameRetired)
    );

    let next = FrameTheGpuStillWrites::painted_as(&producer, 3);
    next.finish();
    assert_eq!(
        version_drawn_into("failed-step-seen", &helper, &reader, 3, &next.frame),
        3
    );
}
