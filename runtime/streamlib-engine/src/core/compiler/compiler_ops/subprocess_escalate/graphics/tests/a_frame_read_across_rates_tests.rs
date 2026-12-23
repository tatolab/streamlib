// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame a faster reader reads across several of its ticks: a 60 Hz
//! composite over a 15 Hz mask names one version for four ticks. The version
//! is leased once, shared by every tick naming it, held while its reader
//! names it and then by the submissions still sampling it, and each tick
//! reads exactly the version it names.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_retained_program_across_frames_tests::{a_texture_the_helper_acquires, release};
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::a_stepped_clock_with_on_its_beat;
use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, RED, a_camera_frame_painted, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_registered_texture, a_surface, an_imported_texture, enabled_by,
    generation_of, importing, refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestFrameProgramResource,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseGpuPoolSlotFrame,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, hold_readers_back_while_submitting,
};
use crate::core::context::{ClaimsOfOneFrame, SurfaceClaimedAgainstProducerReuse};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramPassEnableBits, FrameProgramTickOutcome, FrameProgramTickRefusal,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// One tick of the 60 Hz reader.
const A_READER_TICK: Duration = Duration::from_micros(16_667);

/// The reader's ticks to each frame of the 15 Hz producer.
const READER_TICKS_TO_EACH_PRODUCED_FRAME: u64 = 4;

/// The frames the producer publishes in a run.
const FRAMES_PRODUCED: u64 = 8;

/// The red, out of 255, each version adds to the one before, so the inverse
/// a reader draws tells which version it sampled.
const RED_STEP_OF_A_VERSION: u64 = 24;

/// The color the producer paints `version` in.
fn painted_as_the_version(version: u64) -> [f32; 4] {
    [
        (version * RED_STEP_OF_A_VERSION) as f32 / 255.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// The version whose inverse is `inverted_red`, the red a reader drew.
fn version_whose_inverse_is(inverted_red: u8) -> u64 {
    ((255.0 - f64::from(inverted_red)) / RED_STEP_OF_A_VERSION as f64).round() as u64
}

/// A program inverting one imported rgba8 frame into `seen`.
fn an_inverting_reader_into(
    helper: &HelperDeclaringPrograms,
    seen: &str,
) -> EscalateResponseFrameProgramRetained {
    helper.declare_ok(a_program(
        "cross-rate reader",
        vec![an_imported_texture("rgba8_unorm"), a_surface(seen)],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ))
}

/// The delta of tick `tick` of `reader`, naming `frame`.
fn naming(
    reader: &EscalateResponseFrameProgramRetained,
    tick: u64,
    frame: &EscalateResponseGpuPoolSlotFrame,
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(reader, tick);
    delta.imported[0] = importing(frame, generation_of(frame));
    delta
}

/// The surface id of the version `frame` names.
fn surface_id_of(
    helper: &HelperDeclaringPrograms,
    frame: &EscalateResponseGpuPoolSlotFrame,
) -> String {
    helper
        .sandbox
        .host_inner()
        .published_frame_id_of_the_gpu_pool_slot_frame(
            &importing(frame, generation_of(frame)).into(),
        )
        .expect("a frame of a pool this process holds")
}

/// One version the producer published, and what its reader did with it.
struct VersionReadAcrossTicks {
    version: u64,
    surface_id: String,
    ticks_naming_it: Vec<u64>,
    newest_version_seen: u64,
}

/// A 15 Hz producer and a 60 Hz reader, paced in real time: the producer
/// publishes a version every fourth tick of the reader, and the reader names
/// the newest version published before its tick, as its mailbox delivers it
/// a tick late, so it names each version for four ticks, the last of them
/// while its producer has already published the next. Each version is
/// claimed once across its four ticks, and every tick draws exactly the
/// version it named, never the newer one its producer published meanwhile.
///
/// Red with a claim taken per tick: each version is claimed four times.
/// Red with the lease not holding the producer off the version's slot: the
/// producer hands the slot out again for its next version while the reader
/// still names the one before, and the reader's tick naming it is refused.
#[test]
fn a_fast_reader_claims_each_version_of_a_slow_producer_once_and_reads_no_newer() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "cross_rate_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "cross-rate-seen", SIDE);
    let reader = an_inverting_reader_into(&helper, "cross-rate-seen");

    let mut versions: Vec<VersionReadAcrossTicks> = Vec::new();
    let mut frames_published: Vec<EscalateResponseGpuPoolSlotFrame> = Vec::new();
    let mut named: Option<usize> = None;
    let run_started = Instant::now();
    for tick in 0..FRAMES_PRODUCED * READER_TICKS_TO_EACH_PRODUCED_FRAME {
        if tick % READER_TICKS_TO_EACH_PRODUCED_FRAME == 0 {
            let version = tick / READER_TICKS_TO_EACH_PRODUCED_FRAME + 1;
            let frame = a_camera_frame_painted(&helper, painted_as_the_version(version));
            versions.push(VersionReadAcrossTicks {
                version,
                surface_id: surface_id_of(&helper, &frame),
                ticks_naming_it: Vec::new(),
                newest_version_seen: 0,
            });
            frames_published.push(frame);
        }
        if let Some(named) = named {
            let frame = &frames_published[named];
            helper.tick_ran(&naming(&reader, tick, frame));
            read_until_no_list_runs(&helper);
            let seen = version_whose_inverse_is(helper.pixels_of("cross-rate-seen")[0]);
            let version = &mut versions[named];
            version.ticks_naming_it.push(tick);
            version.newest_version_seen = version.newest_version_seen.max(seen);
            assert_eq!(
                seen, version.version,
                "tick {tick} draws the version it names, neither an older nor a newer one"
            );
        }
        named = Some(frames_published.len() - 1);
        let next_tick_at = run_started + A_READER_TICK * u32::try_from(tick + 1).unwrap();
        std::thread::sleep(next_tick_at.saturating_duration_since(Instant::now()));
    }

    for version in &versions {
        let claims = SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&version.surface_id);
        println!(
            "version {} ({}): named on ticks {:?}, claims taken {}, still held {}, newest \
             version seen {}",
            version.version,
            version.surface_id,
            version.ticks_naming_it,
            claims.taken,
            claims.held,
            version.newest_version_seen
        );
    }
    let (last, earlier) = versions.split_last().expect("versions were published");
    for version in earlier {
        assert_eq!(
            version.ticks_naming_it.len() as u64,
            READER_TICKS_TO_EACH_PRODUCED_FRAME,
            "version {} is named on four ticks",
            version.version
        );
        assert_eq!(
            SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&version.surface_id),
            ClaimsOfOneFrame { taken: 1, held: 0 },
            "version {} is claimed once, and let go once its reader names a newer one and \
             its ticks completed",
            version.version
        );
    }
    assert_eq!(
        last.ticks_naming_it.len() as u64,
        READER_TICKS_TO_EACH_PRODUCED_FRAME - 1,
        "the last version is named on every tick after it is delivered"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&last.surface_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version the reader still names stays leased"
    );
}

/// A frame of the node output pool `camera` whose latest write the GPU has yet
/// to finish, as its completion timeline says, until the test finishes it.
struct FrameTheGpuStillWrites {
    frame: EscalateResponseGpuPoolSlotFrame,
    surface_id: String,
    its_writes: SurfaceCompletionSignaled,
}

impl FrameTheGpuStillWrites {
    /// `version` painted by `producer`. Its pixels are in place, so a tick
    /// reading it draws it, and only its completion timeline tells it is
    /// unfinished: a driver exporting no timeline registers a pool's frames
    /// without one.
    fn painted_as(producer: &HelperDeclaringPrograms, version: u64) -> Self {
        let frame = a_camera_frame_painted(producer, painted_as_the_version(version));
        read_until_no_list_runs(producer);
        let surface_id = surface_id_of(producer, &frame);
        let host = producer.sandbox.host_inner();
        let registered = host
            .producer_registered_texture_for_surface_id(&surface_id)
            .expect("the frame's texture is registered");
        let timeline = HostVulkanTimelineSemaphore::new(host.device().inner.device(), 0)
            .expect("a host timeline");
        host.register_texture_with_completion_timeline(
            &surface_id,
            registered.texture().clone(),
            Some(Arc::new(timeline)),
        );
        let unfinished = host
            .producer_registered_texture_for_surface_id(&surface_id)
            .expect("the frame's texture is registered again");
        unfinished.note_the_access_left(registered.access_left());
        let its_writes = SurfaceCompletionSignaled {
            completion_timeline: Arc::clone(
                unfinished
                    .completion_timeline()
                    .expect("the timeline it was registered with"),
            ),
            value: 1,
        };
        hold_readers_back_while_submitting(std::slice::from_ref(&its_writes))
            .expect("no value is reserved before it")
            .note_they_were_submitted_once(|| {});
        Self {
            frame,
            surface_id,
            its_writes,
        }
    }

    fn finish(&self) {
        self.its_writes
            .completion_timeline
            .timeline()
            .signal_host(self.its_writes.value)
            .expect("the frame's timeline is signaled");
    }
}

/// The delta of tick `tick` of `reader`, naming `frame` as one of a node on
/// another rate.
fn naming_as_it_is_ready(
    reader: &EscalateResponseFrameProgramRetained,
    tick: u64,
    frame: &EscalateResponseGpuPoolSlotFrame,
) -> Box<FrameProgramDelta> {
    let mut delta = naming(reader, tick, frame);
    delta.imported[0].ready_or_previous = 1;
    delta
}

/// A 15 Hz producer and a 60 Hz reader, each a node of its own, with every
/// version of the producer still on the GPU for the first two ticks naming it:
/// both ticks are answered at their submit, blocked on nothing, and draw the
/// version before; the ticks after draw the version named. Each version is
/// claimed once across its four ticks.
///
/// Red with a frame not ready read as it is named: the ticks draw the version
/// their producer has not finished, held back on the GPU with it.
#[test]
fn a_fast_reader_draws_the_version_before_until_a_slow_producer_s_next_is_ready() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("slow_producer", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("fast_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "ready-or-previous-seen");
    let reader = an_inverting_reader_into(&helper, "ready-or-previous-seen");
    let version_drawn = || {
        read_until_no_list_runs(&helper);
        version_whose_inverse_is(helper.pixels_of("ready-or-previous-seen")[0])
    };

    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    read_until_no_list_runs(&producer);
    let mut tick = 1;
    helper.tick_ran(&naming_as_it_is_ready(&reader, tick, &first));
    assert_eq!(version_drawn(), 1, "a finished version is read as named");
    let mut version_ids = vec![surface_id_of(&helper, &first)];

    for version in 2..=FRAMES_PRODUCED {
        let frame = FrameTheGpuStillWrites::painted_as(&producer, version);
        version_ids.push(frame.surface_id.clone());
        for _ in 0..2 {
            tick += 1;
            let answered = helper.tick_ran(&naming_as_it_is_ready(&reader, tick, &frame.frame));
            assert_eq!(
                (answered.outcome(), answered.host_waits_on_gpu_work_ns),
                (Some(FrameProgramTickOutcome::Submitted), 0),
                "tick {tick} is submitted without waiting on its producer"
            );
            assert_eq!(
                version_drawn(),
                version - 1,
                "tick {tick} draws the version before the one the GPU still writes"
            );
        }
        frame.finish();
        for _ in 0..2 {
            tick += 1;
            helper.tick_ran(&naming_as_it_is_ready(&reader, tick, &frame.frame));
            assert_eq!(version_drawn(), version, "tick {tick} draws it, finished");
        }
    }
    let last = version_ids.pop().expect("versions were published");
    for version_id in &version_ids {
        assert_eq!(
            SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(version_id),
            ClaimsOfOneFrame { taken: 1, held: 0 },
            "{version_id} is claimed once, and let go as its reader reads the next"
        );
    }
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&last),
        ClaimsOfOneFrame { taken: 1, held: 1 }
    );
}

/// A producer that names a newer version on each of its reader's ticks, each
/// still on the GPU as it is named, never leaves the reader at the version it
/// began with: a tick reads the version it awaited once that one completes,
/// though the one it names is not ready.
///
/// Red with the version awaited passed over: the reader draws the first
/// version for as long as its producer keeps ahead of it.
#[test]
fn a_reader_moves_on_to_each_version_that_completes_while_newer_ones_run() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("busy_producer", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("busy_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "always-behind-seen");
    let reader = an_inverting_reader_into(&helper, "always-behind-seen");
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    read_until_no_list_runs(&producer);
    helper.tick_ran(&naming_as_it_is_ready(&reader, 1, &first));
    read_until_no_list_runs(&helper);

    let mut unfinished: Option<FrameTheGpuStillWrites> = None;
    for version in 2..=FRAMES_PRODUCED {
        let frame = FrameTheGpuStillWrites::painted_as(&producer, version);
        if let Some(before) = &unfinished {
            before.finish();
        }
        helper.tick_ran(&naming_as_it_is_ready(&reader, version, &frame.frame));
        read_until_no_list_runs(&helper);
        assert_eq!(
            version_whose_inverse_is(helper.pixels_of("always-behind-seen")[0]),
            version - 1,
            "the tick naming version {version} draws the newest one finished as it ran"
        );
        unfinished = Some(frame);
    }
}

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
    let the_version_drawn_naming = |tick: u64, frame: &EscalateResponseGpuPoolSlotFrame| {
        helper.tick_ran(&naming_as_it_is_ready(&reader, tick, frame));
        read_until_no_list_runs(&helper);
        version_whose_inverse_is(helper.pixels_of("never-drawn-seen")[0])
    };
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
    let mut the_version_drawn_naming = |frame: &EscalateResponseGpuPoolSlotFrame| {
        tick += 1;
        helper.tick_ran(&naming_as_it_is_ready(&reader, tick, frame));
        read_until_no_list_runs(&helper);
        version_whose_inverse_is(helper.pixels_of("failed-picture-seen")[0])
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
    let mut the_version_drawn_naming = |frame: &EscalateResponseGpuPoolSlotFrame| {
        tick += 1;
        helper.tick_ran(&naming_as_it_is_ready(&reader, tick, frame));
        read_until_no_list_runs(&helper);
        version_whose_inverse_is(helper.pixels_of("awaited-picture-seen")[0])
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

/// A frame of the tick's own rate is read as it is named, still on the GPU or
/// not.
///
/// Red with every frame not ready passed over: a node fed on its own beat
/// draws a frame behind it.
#[test]
fn a_frame_of_the_tick_s_own_rate_is_read_though_the_gpu_still_writes_it() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("same_rate_producer", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("same_rate_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "same-rate-seen");
    let reader = an_inverting_reader_into(&helper, "same-rate-seen");
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    helper.tick_ran(&naming(&reader, 1, &first));
    read_until_no_list_runs(&helper);

    let next = FrameTheGpuStillWrites::painted_as(&producer, 2);
    helper.tick_ran(&naming(&reader, 2, &next.frame));
    read_until_no_list_runs(&helper);
    assert_eq!(
        version_whose_inverse_is(helper.pixels_of("same-rate-seen")[0]),
        2,
        "the tick draws the frame of its own rate, ordered after its writes"
    );
}

/// Behind the step barrier a frame of another rate is read as it is named,
/// though the GPU still writes it, so a stepped project draws the same pictures
/// however fast its GPU is.
///
/// Red with the barrier not asked after: the tick draws the version before,
/// which a faster GPU would not.
#[test]
fn a_frame_of_another_rate_is_read_as_named_behind_the_step_barrier() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    gpu.graphics_frames_in_flight_budget()
        .follow_the_project_clock(a_stepped_clock_with_on_its_beat(&[]));
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let producer = HelperDeclaringPrograms::of_the_node_over("stepped_producer", sandbox.clone());
    let helper = HelperDeclaringPrograms::of_the_node_over("stepped_reader", sandbox);
    let _seen = picture_whose_writes_signal(&helper.sandbox, "stepped-seen");
    let reader = an_inverting_reader_into(&helper, "stepped-seen");
    let first = a_camera_frame_painted(&producer, painted_as_the_version(1));
    helper.tick_ran(&naming_as_it_is_ready(&reader, 1, &first));
    read_until_no_list_runs(&helper);

    let next = FrameTheGpuStillWrites::painted_as(&producer, 2);
    helper.tick_ran(&naming_as_it_is_ready(&reader, 2, &next.frame));
    read_until_no_list_runs(&helper);
    assert_eq!(
        version_whose_inverse_is(helper.pixels_of("stepped-seen")[0]),
        2
    );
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
    helper.tick_ran(&naming_as_it_is_ready(&reader, 3, &next.frame));
    read_until_no_list_runs(&helper);
    assert_eq!(
        version_whose_inverse_is(helper.pixels_of("failed-step-seen")[0]),
        3
    );
}

/// A version its reader moves on from while the GPU still samples it is let
/// go only once the last submission that read it completes: with the GPU held
/// back from the second tick naming it, a tick naming the next version leaves
/// its one claim held, and letting the GPU go lets it go.
///
/// Red with the lease let go as its reader moves on: the claim is gone while
/// the held-back ticks still sample the frame.
#[test]
fn a_version_is_let_go_once_the_last_submission_reading_it_completes() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "moving_on_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = picture_whose_writes_signal(&helper.sandbox, "moving-on-seen");
    let reader = an_inverting_reader_into(&helper, "moving-on-seen");
    let first = a_camera_frame_painted(&helper, RED);
    helper.tick_ran(&naming(&reader, 1, &first));
    read_until_no_list_runs(&helper);
    let next = a_camera_frame_painted(&helper, GREEN);
    let (first_id, next_id) = (
        surface_id_of(&helper, &first),
        surface_id_of(&helper, &next),
    );
    assert_ne!(
        (first.pool.as_str(), first.slot),
        (next.pool.as_str(), next.slot),
        "the version the reader names keeps its slot from its producer"
    );

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let gpu_held = held_back.guard();
    assert_eq!(
        helper.tick_ran(&naming(&reader, 2, &first)).outcome(),
        Some(FrameProgramTickOutcome::Submitted)
    );
    assert_eq!(
        helper.tick_ran(&naming(&reader, 3, &next)).outcome(),
        Some(FrameProgramTickOutcome::Submitted),
        "the tick naming the next version is the second of the node's frames in flight"
    );
    let first_while_sampled = SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&first_id);
    let let_go_at = Instant::now();
    gpu_held.let_go();
    read_until_no_list_runs(&helper);
    let first_once_complete = SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&first_id);
    println!(
        "the version moved on from: {first_while_sampled:?} while its ticks were held back on \
         the GPU, {first_once_complete:?} {:?} after the GPU was let go",
        let_go_at.elapsed()
    );
    assert_eq!(
        first_while_sampled,
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "one claim, across both ticks naming it, held while the GPU still samples the version"
    );
    assert_eq!(
        first_once_complete,
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "let go once the last submission sampling it completes"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&next_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version the reader names now stays leased"
    );
}

/// A helper torn down, as one that died is, lets go of the version its
/// reader still named: its programs go, and with them their leases, so the
/// producer may hand the slot out again once no submission reads it.
///
/// Red with the programs kept past the teardown: the version stays leased
/// by a reader that is gone.
#[test]
fn a_torn_down_helper_lets_go_of_the_version_its_reader_named() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "torn_down_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "torn-down-seen", SIDE);
    let reader = an_inverting_reader_into(&helper, "torn-down-seen");
    let frame = a_camera_frame_painted(&helper, RED);
    let frame_id = surface_id_of(&helper, &frame);
    helper.tick_ran(&naming(&reader, 1, &frame));
    read_until_no_list_runs(&helper);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&frame_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version its reader names is leased"
    );

    release_everything_a_torn_down_helper_held(&helper.sandbox, &helper.registry);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&frame_id),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "the torn-down helper's lease is let go"
    );
}

/// A program invalidated, a texture it draws into released by its helper,
/// lets go of the version its reader last named: it runs no more, so it names
/// none, and the producer may hand the slot out again.
///
/// Red with the leases kept by an invalidated program: the version stays
/// leased for as long as the helper keeps the program.
#[test]
fn an_invalidated_program_lets_go_of_the_version_its_reader_named() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "invalidated_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let drawn_into = a_texture_the_helper_acquires(&helper, SIDE);
    let reader = helper.declare_ok(a_program(
        "invalidated reader",
        vec![an_imported_texture("rgba8_unorm"), a_surface(&drawn_into)],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let frame = a_camera_frame_painted(&helper, RED);
    let frame_id = surface_id_of(&helper, &frame);
    helper.tick_ran(&naming(&reader, 1, &frame));
    read_until_no_list_runs(&helper);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&frame_id),
        ClaimsOfOneFrame { taken: 1, held: 1 }
    );

    release(&helper, &drawn_into);
    assert_eq!(
        helper.tick(&naming(&reader, 2, &frame)).outcome(),
        Some(FrameProgramTickOutcome::Invalidated)
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&frame_id),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "an invalidated program's lease is let go"
    );
}

/// A program of two imports drawn into `seen`: pass 0 inverts import 0, and
/// pass 1, run by enable bit 0, inverts import 1 over it.
fn a_reader_of_two_imports_into(
    helper: &HelperDeclaringPrograms,
    seen: &str,
) -> EscalateResponseFrameProgramRetained {
    helper.declare_ok(a_program(
        "two-import reader",
        vec![
            an_imported_texture("rgba8_unorm"),
            an_imported_texture("rgba8_unorm"),
            a_surface(seen),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.invert,
                2,
                Some(0),
                None,
                a_fixed_square(SIDE),
            )),
            a_draw_pass(enabled_by(
                a_draw(&helper.invert, 2, Some(1), None, a_fixed_square(SIDE)),
                0,
            )),
        ],
        Vec::new(),
    ))
}

/// A tick refused as it runs leaves its program leasing the versions the
/// last tick that ran named, and lets go of the version it claimed: a tick
/// naming a new version for one import, and no frame for another import a
/// pass it runs reads, is refused, the version named before still leased and
/// the new one claimed only for the refused tick.
///
/// Red with the versions leased as the delta is read, before the tick runs:
/// the version named before is let go, and the new one stays leased by a
/// program no tick of which read it.
#[test]
fn a_refused_tick_keeps_the_versions_leased_before_and_lets_go_of_its_own() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "refused_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "refused-reader-seen", SIDE);
    let reader = a_reader_of_two_imports_into(&helper, "refused-reader-seen");
    let leased = a_camera_frame_painted(&helper, RED);
    let mut ran = naming(&reader, 1, &leased);
    ran.pass_enabled = FrameProgramPassEnableBits::default();
    helper.tick_ran(&ran);
    read_until_no_list_runs(&helper);
    let candidate = a_camera_frame_painted(&helper, GREEN);
    let (leased_id, candidate_id) = (
        surface_id_of(&helper, &leased),
        surface_id_of(&helper, &candidate),
    );

    let refused = helper.tick(&naming(&reader, 2, &candidate));
    read_until_no_list_runs(&helper);

    assert_eq!(
        (
            refused.outcome(),
            refusal_of(&refused),
            refused.refused_pass,
            refused.refused_subject
        ),
        (
            Some(FrameProgramTickOutcome::Refused),
            Some(FrameProgramTickRefusal::ImportedSlotNamesNoFrame),
            1,
            1
        ),
        "the pass reading the import named no frame refuses the tick"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&leased_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version the last tick that ran named stays leased"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&candidate_id),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "the version only the refused tick named is let go"
    );
}

/// A tick dropped before anything of it is submitted, every slot of the pool
/// it exports through held, leaves its program leasing the versions the last
/// tick that ran named, and lets go of the version it claimed.
///
/// Red with the versions leased as the delta is read, before the tick runs:
/// the version named before is let go, and the new one stays leased by a
/// program no tick of which read it.
#[test]
fn a_dropped_tick_keeps_the_versions_leased_before_and_lets_go_of_its_own() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "dropped_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let reader = helper.declare_ok(a_program(
        "dropped reader",
        vec![
            an_imported_texture("rgba8_unorm"),
            EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
                output_pool_key: "dropped-reader-out".to_string(),
                rotation_depth: 1,
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: a_fixed_square(SIDE),
                    format: "rgba8_unorm".to_string(),
                    usage: vec![
                        "render_attachment".to_string(),
                        "texture_binding".to_string(),
                    ],
                },
            }),
        ],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let leased = a_camera_frame_painted(&helper, RED);
    let host = helper.sandbox.host_inner();
    let mut exports_held = Vec::new();
    let mut tick = 0;
    loop {
        tick += 1;
        assert!(tick <= 64, "the export's pool never ran out of slots");
        let answered = helper.tick(&naming(&reader, tick, &leased));
        match answered.outcome() {
            Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed) => {
                let exported = answered
                    .exported_frames()
                    .first()
                    .copied()
                    .expect("the tick names the frame it exported");
                let frame_id = host
                    .published_frame_id_of_the_gpu_pool_slot_frame(&exported.gpu_pool_slot_frame())
                    .expect("a frame of a pool this process holds");
                exports_held.push(
                    helper
                        .sandbox
                        .claim_surface_against_producer_reuse(&frame_id)
                        .expect("a frame just published is claimed"),
                );
            }
            Some(FrameProgramTickOutcome::EveryOutputSlotHeld) => break,
            other => panic!("tick {tick} was answered {other:?}"),
        }
    }
    let candidate = a_camera_frame_painted(&helper, GREEN);
    let (leased_id, candidate_id) = (
        surface_id_of(&helper, &leased),
        surface_id_of(&helper, &candidate),
    );

    let dropped = helper.tick(&naming(&reader, tick + 1, &candidate));
    read_until_no_list_runs(&helper);

    assert_eq!(
        dropped.outcome(),
        Some(FrameProgramTickOutcome::EveryOutputSlotHeld)
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&leased_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version the last tick that ran named stays leased"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&candidate_id),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "the version only the dropped tick named is let go"
    );
    drop(exports_held);
}
