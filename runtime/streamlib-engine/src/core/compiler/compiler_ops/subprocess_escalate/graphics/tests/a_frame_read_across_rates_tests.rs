// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame a faster reader reads across several of its ticks: a 60 Hz
//! composite over a 15 Hz mask names one version for four ticks. The version
//! is leased once, shared by every tick naming it, held while its reader
//! names it and then by the submissions still sampling it, and each tick
//! reads exactly the version it names.

use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_retained_program_across_frames_tests::{a_texture_the_helper_acquires, release};
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, RED, a_camera_frame_painted, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_registered_texture, a_surface, an_imported_texture, generation_of,
    importing,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseGpuPoolSlotFrame,
};
use crate::core::context::{ClaimsOfOneFrame, SurfaceClaimedAgainstProducerReuse};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{FrameProgramDelta, FrameProgramTickOutcome};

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
/// claimed once across its four ticks, and every tick draws the version it
/// named, never the newer one its producer published meanwhile.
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
        assert_eq!(
            version.newest_version_seen, version.version,
            "no tick naming version {} draws a newer one",
            version.version
        );
    }
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&last.surface_id),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the version the reader still names stays leased"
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
