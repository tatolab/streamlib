// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member's tick answered once the value of its target is reserved, while
//! the rest of its compile still prepares: what is submitted by then, what
//! becomes of the tick where its submission fails or its program is released
//! after, and how its pass list reserves and submits its values.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::a_retained_program_across_frames_tests::{
    a_blue_painting, register_the_blue_paint, release,
};
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::a_rewrite_ordered;
use super::batches_held_back_under_test::STORAGE_BUFFER_READ_FRAGMENT_SLANG;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, MemberOnTheBeat, ProjectWithNodesOnTheBeat,
    a_draw_handed_off_at_its_submit_through_a_ring_of, a_helper_and_its_worker, assert_it_ran,
    comes_to_hold, each_ticks_twice_together, send_on_a_thread,
    wait_until_the_ticks_of_a_program_are_over,
};
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, RED, a_copy, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_surface, generation_of, importing, refusal_of,
};
use super::textures_acquired_under_test::ANOTHER_HELPERS_PROCESS_ID;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPassBinding, EscalateRequestFrameProgramResource,
    EscalateRequestImportedKind, EscalateRequestImportedPerFrame, EscalateRequestNodeOutputPool,
    EscalateStorageBufferRewrite,
};
use crate::core::context::GpuContext;
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::rhi::split_pool_slot_and_frame_generation;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FrameProgramDeltaImportedSlot, FrameProgramTickAnswered, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// The side of a texture the blue paint covers whole.
const SIDE_OF_THE_PAINTING: u32 = 64;

const A_VALUE_IS_SIGNALED_WITHIN: Duration = Duration::from_secs(10);

/// How long a test gives a reservation that must not be made yet.
const A_RESERVATION_TOO_EARLY_IS_MADE_WITHIN: Duration = Duration::from_millis(500);

/// How long a list wrongly waiting for its own compile does, in a test.
const A_WAIT_FOR_ITS_OWN_COMPILE_RUNS_OUT_AFTER: Duration = Duration::from_millis(200);

pub(super) type TickOnItsThread = JoinHandle<(Duration, FrameProgramTickAnswered)>;

/// Two members of one compile: the first draws into a target whose writes
/// signal, the second into one its tick waits for itself, and each ticked
/// twice.
fn two_members_of_one_compile() -> (ProjectWithNodesOnTheBeat, MemberOnTheBeat, MemberOnTheBeat) {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_early", 0), ("b_held", 0)]);
    let early = MemberOnTheBeat::drawing(
        "a_early",
        &project,
        a_draw_handed_off_at_its_submit_through_a_ring_of(4),
    );
    let held = MemberOnTheBeat::of("b_held", &project);
    each_ticks_twice_together(&[&early, &held]);
    early.wait_until_its_ticks_are_over();
    (project, early, held)
}

/// How a tick was answered whose compile could not be submitted at first.
pub(super) struct AnsweredWithTheRestHeld {
    pub(super) while_the_rest_was_held: bool,
    submissions_made_by_then: usize,
    pub(super) answered: FrameProgramTickAnswered,
    pub(super) the_rest_answered: FrameProgramTickAnswered,
}

/// Have the tick `send` sends collected in one compile with `held`'s tick
/// `tick`, which is kept from preparing, and so the compile from being
/// submitted, until the first is answered or had long enough to be, and
/// `before_the_submission` ran.
pub(super) fn tick_with_the_rest_held(
    held: &MemberOnTheBeat,
    tick: u64,
    send: impl FnOnce() -> TickOnItsThread,
    before_the_submission: impl FnOnce(),
) -> AnsweredWithTheRestHeld {
    let host = held.helper.sandbox.host_inner();
    let submissions_before = host.queue_submission_count();
    let (ticking, held_ticking, while_the_rest_was_held, submissions_made_by_then) = held
        .helper
        .registry
        .frame_programs_of_the_helper()
        .while_the_program_is_held(held.retained.program_id, || {
            let held_ticking = held.tick_on_its_thread(tick, GREEN);
            let ticking = send();
            let was_answered = comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
                ticking.is_finished()
            });
            let submissions = host.queue_submission_count() - submissions_before;
            before_the_submission();
            (ticking, held_ticking, was_answered, submissions)
        });
    AnsweredWithTheRestHeld {
        while_the_rest_was_held,
        submissions_made_by_then,
        answered: ticking.join().expect("the tick is answered").1,
        the_rest_answered: held_ticking.join().expect("the rest is answered").1,
    }
}

pub(super) fn completion_timeline_of(
    gpu: &GpuContext,
    surface_id: &str,
) -> Arc<SurfaceCompletionTimeline> {
    Arc::clone(
        gpu.producer_registered_texture_for_surface_id(surface_id)
            .expect("the surface is registered")
            .completion_timeline()
            .expect("the surface carries a completion timeline"),
    )
}

/// The answer names no wait on the GPU, and its CPU time stops as it is given.
///
/// Fail-without-fix: answer the tick once its compile is submitted, and it
/// waits for the member that still prepares.
#[test]
fn a_tick_is_answered_before_its_compile_is_submitted() {
    let (_project, early, held) = two_members_of_one_compile();
    let ticked = tick_with_the_rest_held(&held, 3, || early.tick_on_its_thread(3, GREEN), || ());
    assert!(
        ticked.while_the_rest_was_held,
        "the tick waited for the rest of its compile"
    );
    assert_eq!(ticked.submissions_made_by_then, 0);
    assert_eq!(
        ticked.answered.outcome(),
        Some(FrameProgramTickOutcome::Submitted)
    );
    assert_eq!(ticked.answered.gpu_wait_ns, 0);
    assert!(ticked.answered.cpu_ns_through_the_submit > 0);
    assert_it_ran(&ticked.the_rest_answered);
    early.wait_until_its_ticks_are_over();
    early.helper.assert_every_pixel_of_is(
        &early.surface_id,
        GREEN_RGBA,
        "the tick is submitted after its answer",
    );
}

/// The answer stands; the value it had readers wait for is signaled with no
/// write, and the node's next tick, and only that one, is refused.
///
/// Fail-without-fix: keep the values of a refused list, and its readers wait
/// for good; or only log the failure, and the node never learns of it.
#[test]
fn a_tick_failing_once_answered_signals_its_value_and_has_the_next_refused_once() {
    let (project, early, held) = two_members_of_one_compile();
    let reached_before = early.value_its_target_reached();
    let ticked = tick_with_the_rest_held(
        &held,
        3,
        || early.tick_on_its_thread(3, GREEN),
        || {
            held.helper
                .sandbox
                .host_inner()
                .refuse_the_next_submission_of_lists_together();
        },
    );
    assert!(ticked.while_the_rest_was_held, "the tick is answered early");
    assert_it_ran(&ticked.answered);
    assert_eq!(
        refusal_of(&ticked.the_rest_answered),
        Some(FrameProgramTickRefusal::RunRefused),
        "a tick answered after the submission is refused itself"
    );
    assert_the_failed_tick_left_no_reader_waiting_and_is_told_of_once(
        &project,
        &early,
        &held,
        reached_before,
    );
}

/// The first tick fails while it is recorded, its answer given already, and
/// the rest of its compile runs.
///
/// Fail-without-fix: keep the values of a list refused while it is recorded,
/// and its readers wait for good.
#[test]
fn a_tick_whose_recording_fails_once_answered_signals_its_value_and_has_the_next_refused_once() {
    let (project, early, held) = two_members_of_one_compile();
    let reached_before = early.value_its_target_reached();
    let ticked = tick_with_the_rest_held(
        &held,
        3,
        || {
            early
                .helper
                .sandbox
                .host_inner()
                .refuse_the_next_recording_of_a_list_of_a_compile();
            early.tick_on_its_thread(3, GREEN)
        },
        || (),
    );
    assert!(ticked.while_the_rest_was_held, "the tick is answered early");
    assert_it_ran(&ticked.answered);
    assert_it_ran(&ticked.the_rest_answered);
    assert_the_failed_tick_left_no_reader_waiting_and_is_told_of_once(
        &project,
        &early,
        &held,
        reached_before,
    );
}

/// Assert the value of `early`'s tick, which failed once answered, is
/// signaled past `reached_before`, and the tick counted; that `early`'s next
/// tick is refused for it, and that both members draw on after it.
fn assert_the_failed_tick_left_no_reader_waiting_and_is_told_of_once(
    project: &ProjectWithNodesOnTheBeat,
    early: &MemberOnTheBeat,
    held: &MemberOnTheBeat,
    reached_before: u64,
) {
    assert!(
        comes_to_hold(A_VALUE_IS_SIGNALED_WITHIN, || {
            early.value_its_target_reached() > reached_before
        }),
        "the value the answer stands for is never signaled"
    );
    early.wait_until_its_ticks_are_over();
    let failed_once_answered = || {
        early
            .helper
            .registry
            .frame_programs_of_the_helper()
            .ticks_failed_once_answered()
    };
    assert_eq!(failed_once_answered(), 1);

    let tick_both = |tick| {
        let both = [
            early.tick_on_its_thread(tick, BLUE),
            held.tick_on_its_thread(tick, BLUE),
        ];
        project.compile_until_each_is_answered(&both, true);
        both.map(|ticking| ticking.join().expect("the tick is answered").1)
    };
    let [refused, ran] = tick_both(4);
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::RunRefused),
        "the node is told by its next tick"
    );
    assert_it_ran(&ran);
    for answered in tick_both(5) {
        assert_it_ran(&answered);
    }
    early.wait_until_its_ticks_are_over();
    assert_eq!(failed_once_answered(), 1);
    early
        .helper
        .assert_every_pixel_of_is(&early.surface_id, BLUE_RGBA, "the node draws on");
}

/// What a tick answered ahead of its submission leaves to run where that never
/// comes runs once, before the value its readers wait for is signaled, however
/// the submission fails; one submitted runs nothing.
///
/// Fail-without-fix: give the values up first, and a reader held back for one
/// reads a frame nothing draws.
#[test]
fn what_runs_where_a_list_is_never_submitted_runs_before_its_value_is_signaled() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let _picture = a_square_picture_whose_writes_signal(&sandbox, "written", SIDE_OF_THE_PAINTING);
    let completion = completion_timeline_of(gpu, "written");
    let refusals: [(&str, Option<fn(&GpuContext)>); 3] = [
        (
            "its submission is refused",
            Some(GpuContext::refuse_the_next_submission_of_lists_together),
        ),
        (
            "its recording is refused",
            Some(GpuContext::refuse_the_next_recording_of_a_list_of_a_compile),
        ),
        ("it is submitted", None),
    ];
    for (what_becomes_of_it, refuse) in refusals {
        if let Some(refuse) = refuse {
            refuse(gpu);
        }
        let value_still_reserved_as_it_ran = Arc::new(Mutex::new(Vec::new()));
        let mut value = None;
        let mut clear = OnePassOverASurface::clearing(gpu, "written", GREEN);
        let prepared = clear.prepared_with_what_runs_where_never_submitted(&mut |_| {
            let reserved = completion
                .latest_write_submitted_or_reserved()
                .expect("the clear reserves a value");
            value = Some(reserved);
            let completion = Arc::clone(&completion);
            let noted = Arc::clone(&value_still_reserved_as_it_ran);
            Some(Box::new(move || {
                noted
                    .lock()
                    .expect("nothing panicked")
                    .push(completion.a_write_is_reserved());
            }))
        });
        let ran = clear.finish_together(vec![prepared]);
        assert_eq!(ran[0].is_err(), refuse.is_some(), "{what_becomes_of_it}");
        let expected = if refuse.is_some() { vec![true] } else { vec![] };
        assert_eq!(
            *value_still_reserved_as_it_ran
                .lock()
                .expect("nothing panicked"),
            expected,
            "{what_becomes_of_it}"
        );
        let value = value.expect("the clear is answered once its value is reserved");
        assert!(
            comes_to_hold(A_VALUE_IS_SIGNALED_WITHIN, || {
                completion.has_reached(value).expect("the timeline reads")
            }),
            "{what_becomes_of_it}, and its value is never signaled"
        );
    }
}

/// An imported pixel buffer is its producer's to rewrite where nothing on the
/// GPU is noted reading it, which the submission is what notes.
///
/// Fail-without-fix: answer the tick at its collection as any other, and a
/// write of the pixel buffer lands before the copy reads it.
#[test]
fn a_tick_copying_out_of_an_imported_pixel_buffer_is_answered_at_its_submit() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_copying", 0), ("b_held", 0)]);
    let held = MemberOnTheBeat::of("b_held", &project);
    let (helper, _worker) = a_helper_and_its_worker("a_copying", &project, |tick| tick);
    let gpu = helper.sandbox.host_inner();
    let live_service = LiveSurfaceShareServiceForATest::wired_into(gpu);
    let _picture =
        a_square_picture_whose_writes_signal(&helper.sandbox, "copied-into", SIDE_OF_THE_PAINTING);
    let (frame_id, pixels) = gpu
        .acquire_pixel_buffer(
            SIDE_OF_THE_PAINTING,
            SIDE_OF_THE_PAINTING,
            PixelFormat::Rgba32,
        )
        .expect("a pixel buffer frame");
    let green: Vec<u8> = GREEN_RGBA
        .into_iter()
        .cycle()
        .take(pixels.plane_size(0) as usize)
        .collect();
    pixels
        .write_this_plane_from(0, &green)
        .expect("the pixel buffer takes the pixels");
    let frame_id = frame_id.to_string();
    let (pool_slot_key, generation) =
        split_pool_slot_and_frame_generation(&frame_id).expect("a frame of a pool");
    let (claim_table, row) = live_service
        .check_out_leases()
        .gpu_pool_claim_tables()
        .table_and_row_index_of_the_slot(pool_slot_key)
        .expect("a pixel buffer's slot leases a claim-table row");
    let retained = helper.declare_ok(a_program(
        "copier",
        vec![
            EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                kind: EscalateRequestImportedKind::PixelBuffer,
                format: "rgba32".to_string(),
                usage: Vec::new(),
                shape: Vec::new(),
            }),
            a_surface("copied-into"),
        ],
        vec![a_copy(0, 1, None)],
        Vec::new(),
    ));
    let channel = retained
        .channel
        .clone()
        .expect("a retained program's reply names its channel");
    let copy = |tick| {
        let mut delta = a_delta_of(&retained, tick);
        delta.imported[0] = FrameProgramDeltaImportedSlot {
            pool: claim_table.pool_uuid(),
            slot: row,
            ready_or_previous: 0,
            generation,
        };
        send_on_a_thread(channel.clone(), delta)
    };
    for tick in 1..=2 {
        let both = [copy(tick), held.tick_on_its_thread(tick, RED)];
        project.compile_until_each_is_answered(&both, true);
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    }

    let ticked = tick_with_the_rest_held(&held, 3, || copy(3), || ());

    assert!(
        !ticked.while_the_rest_was_held,
        "the tick is answered before anything notes the pixel buffer it reads"
    );
    assert_it_ran(&ticked.answered);
    assert_it_ran(&ticked.the_rest_answered);
    helper.assert_every_pixel_of_is("copied-into", GREEN_RGBA, "the pixel buffer's green");
}

/// A tick reading a tensor a helper may rewrite is answered once it is
/// submitted with the rest of its compile; one whose submission finds a
/// writable view of the tensor out, once the GPU read it. The program imports
/// the tensor: one it named as a one-off has no value to reserve, which alone
/// keeps a tick from being answered at its collection.
///
/// Fail-without-fix: answer the tick at its collection as any other, or name
/// no tensor being rewritten where lists are submitted together, and the
/// helper writes on into what the GPU reads.
#[test]
fn a_tick_reading_a_tensor_being_rewritten_is_answered_once_the_gpu_read_it() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_reading", 0), ("b_held", 0)]);
    let held = MemberOnTheBeat::of("b_held", &project);
    let (helper, _worker) = a_helper_and_its_worker("a_reading", &project, |tick| tick);
    let host = helper.sandbox.host_inner();
    let _picture =
        a_square_picture_whose_writes_signal(&helper.sandbox, "drawn-into", SIDE_OF_THE_PAINTING);
    let live_service = LiveSurfaceShareServiceForATest::wired_into(host);
    host.have_tensors_acquired_carry_no_completion_timeline();
    let acquired = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "int32".to_string(),
            shape: vec![4],
            node_output_pool: Some(EscalateRequestNodeOutputPool {
                pool_key: "scores".to_string(),
                rotation_depth: 1,
            }),
        }),
    );
    let EscalateResponse::Ok(tensor) = acquired else {
        panic!("acquiring a tensor storage buffer failed: {acquired:?}");
    };
    let frame = tensor
        .gpu_pool_slot_frame
        .as_ref()
        .expect("a frame of a pool whose slots lease claim-table rows names its row");
    // The helper writing the tensor maps it through a check-out.
    let check_out_leases = live_service.check_out_leases();
    check_out_leases
        .record_check_out_lease(&tensor.handle_id, check_out_leases.mint_holder_id())
        .expect("the frame checks out");
    let kernel = register_graphics_kernel_or_panic(
        &helper.sandbox,
        &helper.registry,
        register_from_slang("reading-a-tensor", STORAGE_BUFFER_READ_FRAGMENT_SLANG),
    );
    let mut reading = a_draw(
        &kernel.handle_id,
        0,
        None,
        None,
        a_fixed_square(SIDE_OF_THE_PAINTING),
    );
    reading.bindings = vec![EscalateRequestDrawPassBinding {
        kind: EscalateGraphicsBindingKind::StorageBuffer,
        name: "scores".to_string(),
        resource: 1,
        element: 0,
    }];
    let retained = helper.declare_ok(a_program(
        "reader",
        vec![
            a_surface("drawn-into"),
            EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                kind: EscalateRequestImportedKind::StorageBuffer,
                format: "int32".to_string(),
                usage: Vec::new(),
                shape: vec![4],
            }),
        ],
        vec![a_draw_pass(reading)],
        Vec::new(),
    ));
    let channel = retained
        .channel
        .clone()
        .expect("a retained program's reply names its channel");
    let read = |tick| {
        let mut delta = a_delta_of(&retained, tick);
        delta.imported[0] = importing(frame, generation_of(frame));
        send_on_a_thread(channel.clone(), delta)
    };
    for tick in 1..=2 {
        let both = [read(tick), held.tick_on_its_thread(tick, RED)];
        project.compile_until_each_is_answered(&both, true);
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    }
    let assert_the_tick_shares_its_submission_and_is_answered = |tick, outcome| {
        let submissions_before = host.queue_submission_count();
        let ticked = tick_with_the_rest_held(&held, tick, || read(tick), || ());
        assert!(
            !ticked.while_the_rest_was_held,
            "tick {tick} is answered before its submission looks for a rewrite of what it reads"
        );
        assert_it_ran(&ticked.the_rest_answered);
        assert_eq!(
            host.queue_submission_count() - submissions_before,
            1,
            "tick {tick} is submitted with the rest of its compile"
        );
        assert_eq!(ticked.answered.outcome(), Some(outcome), "tick {tick}");
    };
    let order = |rewrite| {
        let ordered = a_rewrite_ordered(
            &helper.sandbox,
            &helper.registry,
            "rewrite",
            &tensor.handle_id,
            rewrite,
        );
        assert!(matches!(ordered, EscalateResponse::Ok(_)), "{ordered:?}");
    };

    assert_the_tick_shares_its_submission_and_is_answered(3, FrameProgramTickOutcome::Submitted);
    order(EscalateStorageBufferRewrite::Begins);
    assert_the_tick_shares_its_submission_and_is_answered(4, FrameProgramTickOutcome::Completed);
    order(EscalateStorageBufferRewrite::Ends);
    wait_until_the_ticks_of_a_program_are_over(&helper.registry, retained.program_id);
}

/// The program and its kernel are released once the tick is answered and
/// before it is submitted: it still paints.
///
/// Fail-without-fix: skip a tick whose program was released since, and what
/// its answer stands for is never painted.
#[test]
fn a_program_released_once_its_tick_is_answered_is_submitted_anyway() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_released", 0), ("b_held", 0)]);
    let held = MemberOnTheBeat::of("b_held", &project);
    let (helper, _worker) = a_helper_and_its_worker("a_released", &project, |tick| tick);
    let kernel_id = register_the_blue_paint(&helper);
    let (program, _registered_first) = a_blue_painting(&helper, "painting", &kernel_id, "painted");
    let _painted = helper
        .sandbox
        .escalate(|full| {
            let painted = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(
                    SIDE_OF_THE_PAINTING,
                    SIDE_OF_THE_PAINTING,
                    TextureFormat::Rgba8Unorm,
                )
                .with_usage(
                    TextureUsages::STORAGE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                "painted",
                painted.texture().clone(),
                Some(completion_timeline),
            );
            Ok(painted)
        })
        .expect("a storage image whose writes signal");
    let retained = helper.declare_ok(program);
    let channel = retained
        .channel
        .clone()
        .expect("a retained program's reply names its channel");
    let paint = |tick| send_on_a_thread(channel.clone(), a_delta_of(&retained, tick));
    let programs = helper.registry.frame_programs_of_the_helper();
    for tick in 1..=2 {
        let both = [paint(tick), held.tick_on_its_thread(tick, RED)];
        project.compile_until_each_is_answered(&both, true);
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    }
    wait_until_the_ticks_of_a_program_are_over(&helper.registry, retained.program_id);
    let painted_red = OnePassOverASurface::clearing(helper.sandbox.host_inner(), "painted", RED);
    painted_red.finish(painted_red.submit());

    let ticked = tick_with_the_rest_held(
        &held,
        3,
        || paint(3),
        || {
            programs.let_go_of_every_program();
            release(&helper, &kernel_id);
        },
    );
    assert!(ticked.while_the_rest_was_held, "the tick is answered early");
    assert_it_ran(&ticked.answered);
    assert_it_ran(&ticked.the_rest_answered);
    helper.assert_every_pixel_of_is("painted", BLUE_RGBA, "the answered tick paints");
}

/// A helper acquired the target to write it itself, so no value is reserved
/// on it: the tick takes its value as it is submitted and is answered then.
///
/// Fail-without-fix: refuse a tick no value can be reserved for, and every
/// tick into such a target fails.
#[test]
fn a_tick_no_value_is_reserved_for_is_answered_once_it_is_submitted() {
    let (_project, early, held) = two_members_of_one_compile();
    completion_timeline_of(early.helper.sandbox.host_inner(), &early.surface_id)
        .note_the_helper_process_may_signal_it(ANOTHER_HELPERS_PROCESS_ID);
    let ticked = tick_with_the_rest_held(&held, 3, || early.tick_on_its_thread(3, GREEN), || ());
    assert!(
        !ticked.while_the_rest_was_held,
        "the tick is answered with no value reserved"
    );
    assert_eq!(
        ticked.answered.outcome(),
        Some(FrameProgramTickOutcome::Submitted)
    );
    assert_it_ran(&ticked.the_rest_answered);
    early
        .helper
        .assert_every_pixel_of_is(&early.surface_id, GREEN_RGBA, "the tick draws");
}

/// A helper acquired one of the two surfaces a list writes, to write it
/// itself: the list takes its values as it is submitted, and nothing else goes
/// to the queue.
///
/// Fail-without-fix: reserve a value on each surface until one takes none, and
/// the one before it is given up by a submission of its own.
#[test]
fn a_list_writing_a_surface_no_value_is_reserved_on_makes_only_its_own_submission() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    for (written, acquired) in [
        (["first-of-two", "acquired-second"], 1),
        (["acquired-first", "second-of-two"], 0),
    ] {
        let _pictures = written.map(|surface_id| {
            a_square_picture_whose_writes_signal(&sandbox, surface_id, SIDE_OF_THE_PAINTING)
        });
        completion_timeline_of(gpu, written[acquired])
            .note_the_helper_process_may_signal_it(ANOTHER_HELPERS_PROCESS_ID);
        let mut clear = OnePassOverASurface::clearing_each(gpu, &written, GREEN);
        let submissions_before = gpu.queue_submission_count();
        let mut answered = false;
        let prepared = clear.prepared_once_its_values_are_reserved(&mut |_| answered = true);
        for ran in clear.finish_together(vec![prepared]) {
            ran.expect("the clear is submitted and completes");
        }
        assert!(!answered, "a value is reserved on {}", written[acquired]);
        assert_eq!(
            gpu.queue_submission_count() - submissions_before,
            1,
            "the list writing {written:?} goes to the queue alone"
        );
    }
}

/// Fail-without-fix: reserve the values before taking the lock, and a
/// submission that found nothing reserved signals past one.
#[test]
fn a_list_reserves_no_value_while_a_submission_is_being_made() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let (_picture, _) =
        a_square_picture_whose_writes_signal(&sandbox, "written", SIDE_OF_THE_PAINTING);
    let completion = completion_timeline_of(gpu, "written");
    let mut clear = OnePassOverASurface::clearing(gpu, "written", GREEN);
    let times_answered = AtomicUsize::new(0);
    let (reserved_meanwhile, ran) = std::thread::scope(|scope| {
        let a_submission_is_made = gpu.hold_the_lock_every_pass_list_submits_under();
        let clearing = scope.spawn(|| {
            let prepared = clear.prepared_once_its_values_are_reserved(&mut |_| {
                times_answered.fetch_add(1, Ordering::SeqCst);
            });
            clear.finish_together(vec![prepared])
        });
        let reserved_meanwhile = comes_to_hold(A_RESERVATION_TOO_EARLY_IS_MADE_WITHIN, || {
            completion.a_write_is_reserved()
        });
        drop(a_submission_is_made);
        (reserved_meanwhile, clearing.join().expect("the clear"))
    });
    for ran in ran {
        ran.expect("the clear is submitted and completes");
    }
    assert!(
        !reserved_meanwhile,
        "a value is reserved under a submission"
    );
    assert_eq!(times_answered.load(Ordering::SeqCst), 1);
}

/// Fail-without-fix: hold a list back behind every value reserved, its own
/// compile's included, and it waits for itself until its wait runs out.
#[test]
fn a_compile_waits_for_no_value_its_own_lists_reserved() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let written = ["written-first", "written-second"];
    let _pictures = written.map(|surface_id| {
        a_square_picture_whose_writes_signal(&sandbox, surface_id, SIDE_OF_THE_PAINTING)
    });
    let [mut first, mut second] =
        written.map(|surface_id| OnePassOverASurface::clearing(gpu, surface_id, GREEN));
    let prepared = vec![
        first.prepared_once_its_values_are_reserved(&mut |_| ()),
        second.prepared_once_its_values_are_reserved(&mut |_| ()),
    ];
    for surface_id in written {
        assert!(
            completion_timeline_of(gpu, surface_id).a_write_is_reserved(),
            "{surface_id} has its value reserved"
        );
    }
    let submissions_before = gpu.queue_submission_count();
    gpu.wait_on_a_batchs_submission_at_most(Some(A_WAIT_FOR_ITS_OWN_COMPILE_RUNS_OUT_AFTER));
    let ran = first.finish_together(prepared);
    gpu.wait_on_a_batchs_submission_at_most(None);
    for ran in ran {
        ran.expect("the clear is submitted and completes");
    }
    assert_eq!(
        gpu.queue_submission_count() - submissions_before,
        1,
        "both lists go to the queue in one submission"
    );
}
