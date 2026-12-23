// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member of the beat reading the picture a member before it exports, both
//! answered while the compile drawing the picture can't be submitted yet: the
//! reader runs after the picture on the GPU, and each value either answer
//! stands for is reached.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::super::pass_lists::tick_test_hooks;
use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::a_tick_answered_before_its_submission_tests::completion_timeline_of;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, MemberOnTheBeat, ProjectWithNodesOnTheBeat,
    a_helper_and_its_worker, assert_it_ran, comes_to_hold, send_on_a_thread,
    wait_until_the_ticks_of_a_program_are_over,
};
use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_surface, an_imported_texture, refusal_of,
    taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    FrameProgramTickDispatch, FrameProgramWorkerUnderTest,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestExportedTexture,
    EscalateRequestFrameProgramResource, EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::FrameOfAGpuPoolSlotNotRead;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramDeltaImportedSlot, FrameProgramTickAnswered,
    FrameProgramTickRefusal, GpuPoolSlotFrameDescriptorBody,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

const SEEN: &str = "what-the-reader-saw";

/// The ticks after which every slot the exporter's pool rotates through was
/// drawn into, so a tick's plan holds as it is collected.
const TICKS_BEFORE_THE_ONE_LOOKED_AT: u64 = 8;

/// A picture a member exports.
fn an_exported_picture() -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
        output_pool_key: "picture".to_string(),
        rotation_depth: 1,
        shape: EscalateRequestTextureShapeDeclared {
            extent_rule: a_fixed_square(SIDE),
            format: "rgba8_unorm".to_string(),
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        },
    })
}

/// One member of the beat, with the program it declared.
struct MemberWithItsProgram {
    helper: HelperDeclaringPrograms,
    retained: EscalateResponseFrameProgramRetained,
    _worker: FrameProgramWorkerUnderTest,
}

impl MemberWithItsProgram {
    fn declaring(
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
        around: impl FnOnce(FrameProgramTickDispatch) -> FrameProgramTickDispatch,
        program: impl FnOnce(&HelperDeclaringPrograms) -> EscalateRequestDeclareFrameProgram,
    ) -> Self {
        let (helper, worker) = a_helper_and_its_worker(node, project, around);
        let retained = helper.declare_ok(program(&helper));
        Self {
            helper,
            retained,
            _worker: worker,
        }
    }

    /// The member exporting a picture painted the color each tick carries.
    fn exporting_a_picture(node: &str, project: &ProjectWithNodesOnTheBeat) -> Self {
        Self::exporting_a_picture_through(node, project, |tick| tick)
    }

    /// [`Self::exporting_a_picture`], its ticks run through what `around`
    /// makes of the engine's.
    fn exporting_a_picture_through(
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
        around: impl FnOnce(FrameProgramTickDispatch) -> FrameProgramTickDispatch,
    ) -> Self {
        Self::declaring(node, project, around, |helper| {
            a_program(
                "scene",
                vec![an_exported_picture()],
                vec![a_draw_pass(taking_its_color_per_frame(a_draw(
                    &helper.paint,
                    0,
                    None,
                    Some(RED),
                    a_fixed_square(SIDE),
                )))],
                Vec::new(),
            )
        })
    }

    /// The member inverting the picture each tick names into [`SEEN`].
    fn inverting_a_picture(node: &str, project: &ProjectWithNodesOnTheBeat) -> Self {
        Self::inverting_a_picture_into(a_surface(SEEN), node, project)
    }

    /// The member inverting the picture each tick names into `target`.
    fn inverting_a_picture_into(
        target: EscalateRequestFrameProgramResource,
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
    ) -> Self {
        Self::declaring(
            node,
            project,
            |tick| tick,
            |helper| {
                a_program(
                    "reader",
                    vec![an_imported_texture("rgba8_unorm"), target],
                    vec![a_draw_pass(a_draw(
                        &helper.invert,
                        1,
                        Some(0),
                        None,
                        a_fixed_square(SIDE),
                    ))],
                    Vec::new(),
                )
            },
        )
    }

    fn painting(&self, tick: u64, color: [f32; 4]) -> Box<FrameProgramDelta> {
        let mut delta = a_delta_of(&self.retained, tick);
        with_the_color(&mut delta, &self.retained, 0, color);
        delta
    }

    fn reading(
        &self,
        tick: u64,
        picture: &GpuPoolSlotFrameDescriptorBody,
    ) -> Box<FrameProgramDelta> {
        let mut delta = a_delta_of(&self.retained, tick);
        delta.imported[0] = FrameProgramDeltaImportedSlot {
            pool: picture.pool,
            slot: picture.slot,
            ready_or_previous: 0,
            generation: picture.generation,
        };
        delta
    }

    fn send(
        &self,
        delta: Box<FrameProgramDelta>,
    ) -> std::thread::JoinHandle<(std::time::Duration, FrameProgramTickAnswered)> {
        let channel = self
            .retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel");
        send_on_a_thread(channel, delta)
    }

    fn wait_until_its_ticks_are_over(&self) {
        wait_until_the_ticks_of_a_program_are_over(&self.helper.registry, self.retained.program_id);
    }
}

/// Run tick `tick` of the beat: each of `exporters` paints red with `held`,
/// then `reader` reads the picture of the first.
fn run_a_whole_tick(
    project: &ProjectWithNodesOnTheBeat,
    tick: u64,
    exporters: &[&MemberWithItsProgram],
    held: &MemberOnTheBeat,
    reader: &MemberWithItsProgram,
) {
    let first: Vec<_> = exporters
        .iter()
        .map(|exporter| exporter.send(exporter.painting(tick, RED)))
        .chain([held.tick_on_its_thread(tick, RED)])
        .collect();
    project.compile_until_each_is_answered(&first, true);
    let answered: Vec<_> = first
        .into_iter()
        .map(|ticking| ticking.join().expect("the tick is answered").1)
        .collect();
    answered.iter().for_each(assert_it_ran);
    let then = [reader.send(reader.reading(tick, &the_picture_exported_by(&answered[0])))];
    project.compile_until_each_is_answered(&then, true);
    for ticking in then {
        assert_it_ran(&ticking.join().expect("the tick is answered").1);
    }
    for member in exporters {
        member.wait_until_its_ticks_are_over();
    }
    reader.wait_until_its_ticks_are_over();
}

fn is_answered_in_time<Answered>(ticking: &std::thread::JoinHandle<Answered>) -> bool {
    comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
        ticking.is_finished()
    })
}

fn the_picture_exported_by(answered: &FrameProgramTickAnswered) -> GpuPoolSlotFrameDescriptorBody {
    answered
        .exported_frames()
        .first()
        .expect("the tick names the picture it exported")
        .gpu_pool_slot_frame()
}

/// The reader, fed by a node off the GPU too, is in the collection after the
/// exporter's, which waits for a third member still preparing: it is submitted
/// alone, behind the exporter's.
///
/// Fail-without-fix: have a list submitted on its own signal a value past the
/// one it reserved itself, and the reader's tick fails once it was answered.
#[test]
fn a_member_reading_a_picture_not_submitted_yet_is_answered_and_runs_after_it() {
    let project = ProjectWithNodesOnTheBeat::stepping_with_links(
        &[
            ("a_exporter", 0),
            ("b_held", 0),
            ("off_the_gpu", 1),
            ("c_reader", 2),
        ],
        &[
            ("a_exporter", "off_the_gpu"),
            ("off_the_gpu", "c_reader"),
            ("a_exporter", "c_reader"),
        ],
    );
    let held = MemberOnTheBeat::of("b_held", &project);
    let gpu = held.helper.sandbox.host_inner().clone();
    // A picture of an output pool carries a completion timeline only where one exports.
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.device().inner.supports_semaphore_export(),
    ) {
        return;
    }
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let exporter = MemberWithItsProgram::exporting_a_picture("a_exporter", &project);
    let (_seen, _) = a_square_picture_whose_writes_signal(&held.helper.sandbox, SEEN, SIDE);
    let reader = MemberWithItsProgram::inverting_a_picture("c_reader", &project);
    let seen = completion_timeline_of(&gpu, SEEN);
    for tick in 1..=TICKS_BEFORE_THE_ONE_LOOKED_AT {
        run_a_whole_tick(&project, tick, &[&exporter], &held, &reader);
    }

    let tick = TICKS_BEFORE_THE_ONE_LOOKED_AT + 1;
    let submissions_before = gpu.queue_submission_count();
    let waits_before = gpu.waits_of_a_batch_for_a_reserved_write();
    let (picture, held_ticking, reading, both_were_answered, value_reserved, submissions) = held
        .helper
        .registry
        .frame_programs_of_the_helper()
        .while_the_program_is_held(held.retained.program_id, || {
            let held_ticking = held.tick_on_its_thread(tick, GREEN);
            let exporting = exporter.send(exporter.painting(tick, GREEN));
            assert!(
                is_answered_in_time(&exporting),
                "the exporter waited for the rest of its compile"
            );
            let exported = exporting.join().expect("the tick is answered").1;
            assert_it_ran(&exported);
            let picture = the_picture_exported_by(&exported);
            let reading = reader.send(reader.reading(tick, &picture));
            let both_were_answered = is_answered_in_time(&reading);
            assert!(
                comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
                    gpu.waits_of_a_batch_for_a_reserved_write() > waits_before
                }),
                "the reader is not held back for the picture's compile"
            );
            (
                picture,
                held_ticking,
                reading,
                both_were_answered,
                seen.latest_write_submitted_or_reserved(),
                gpu.queue_submission_count() - submissions_before,
            )
        });
    assert!(
        both_were_answered,
        "the reader waited for the picture's compile"
    );
    assert_eq!(submissions, 0, "nothing was submitted by either answer");
    assert_it_ran(&reading.join().expect("the tick is answered").1);
    assert_it_ran(&held_ticking.join().expect("the rest is answered").1);
    exporter.wait_until_its_ticks_are_over();
    reader.wait_until_its_ticks_are_over();

    reader.helper.assert_every_pixel_of_is(
        SEEN,
        MAGENTA_RGBA,
        "the reader inverts the green its picture was painted once it was answered",
    );
    let picture_id = gpu
        .published_frame_id_of_the_gpu_pool_slot_frame(&picture)
        .expect("a frame of a pool this process holds");
    for (completion, value) in [
        (
            completion_timeline_of(&gpu, &picture_id),
            picture.timeline_value,
        ),
        (seen, value_reserved.expect("the reader's value")),
    ] {
        completion
            .wait_for_every_submitted_write_at_most(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN)
            .expect("the GPU runs the ticks");
        assert!(
            completion.has_reached(value).expect("the timeline reads"),
            "the value {value} an answer stands for is never signaled"
        );
    }
    for member in [&exporter, &reader] {
        assert_eq!(
            member
                .helper
                .registry
                .frame_programs_of_the_helper()
                .ticks_failed_once_answered(),
            0
        );
    }
}

/// Three members, each drawing from the picture of the one before, on one beat:
/// each is answered before anything is submitted, the leaf in the root's own
/// tick, and the three go to the queue in one submission, however long each
/// takes to come. Their ids are in no order of their depths.
///
/// Fail-without-fix: collect each depth on its own, and a tick makes three
/// submissions; or submit the lists of one compile in the order of their
/// nodes' ids, whatever each reads, and the leaf draws from a picture its own
/// compile has yet to draw.
#[test]
fn a_chain_of_three_members_is_submitted_once_a_tick_under_load_as_idle() {
    let project = ProjectWithNodesOnTheBeat::stepping_with_links(
        &[("c_root", 0), ("b_middle", 1), ("a_leaf", 2)],
        &[("c_root", "b_middle"), ("b_middle", "a_leaf")],
    );
    let gpu = project.gpu.clone();
    // A picture of an output pool carries a completion timeline only where one exports.
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.device().inner.supports_semaphore_export(),
    ) {
        return;
    }
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let root = MemberWithItsProgram::exporting_a_picture("c_root", &project);
    let (_seen, _) = a_square_picture_whose_writes_signal(&root.helper.sandbox, SEEN, SIDE);
    let middle =
        MemberWithItsProgram::inverting_a_picture_into(an_exported_picture(), "b_middle", &project);
    let leaf = MemberWithItsProgram::inverting_a_picture("a_leaf", &project);
    let submissions_of_a_tick = |tick, color, after_the_one_before| {
        let submissions_before = gpu.queue_submission_count();
        let run = |ticking: std::thread::JoinHandle<(Duration, FrameProgramTickAnswered)>| {
            let answered = ticking.join().expect("the tick is answered").1;
            assert_it_ran(&answered);
            std::thread::sleep(after_the_one_before);
            answered
        };
        let drawn = the_picture_exported_by(&run(root.send(root.painting(tick, color))));
        let inverted = the_picture_exported_by(&run(middle.send(middle.reading(tick, &drawn))));
        run(leaf.send(leaf.reading(tick, &inverted)));
        for member in [&root, &middle, &leaf] {
            member.wait_until_its_ticks_are_over();
        }
        gpu.queue_submission_count() - submissions_before
    };
    for tick in 1..=TICKS_BEFORE_THE_ONE_LOOKED_AT {
        submissions_of_a_tick(tick, RED, Duration::ZERO);
    }

    let under_load = Duration::from_millis(60);
    for (later, after_the_one_before) in [(1, Duration::ZERO), (2, under_load), (3, Duration::ZERO)]
    {
        let tick = TICKS_BEFORE_THE_ONE_LOOKED_AT + later;
        assert_eq!(
            submissions_of_a_tick(tick, GREEN, after_the_one_before),
            1,
            "tick {tick}, each member {after_the_one_before:?} after the one before"
        );
        // The first green tick is the one that tells: every picture before it is red's.
        leaf.helper.assert_every_pixel_of_is(
            SEEN,
            GREEN_RGBA,
            "the leaf draws from the root's green through the middle's inverse of it",
        );
    }
}

/// The queue refuses a compile two exporters were answered ahead of: neither
/// picture is drawn, and a reader that comes after is refused rather than
/// shown what its slot held.
///
/// Fail-without-fix: only signal the values given up, and the reader samples
/// a picture nothing drew.
#[test]
fn a_refused_submission_retires_every_picture_its_ticks_were_answered_with() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[
        ("a_exporter", 0),
        ("another_exporter", 0),
        ("b_held", 0),
        ("c_reader", 1),
    ]);
    let held = MemberOnTheBeat::of("b_held", &project);
    let gpu = held.helper.sandbox.host_inner().clone();
    // A picture of an output pool carries a completion timeline only where one exports.
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.device().inner.supports_semaphore_export(),
    ) {
        return;
    }
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let exporters = ["a_exporter", "another_exporter"]
        .map(|node| MemberWithItsProgram::exporting_a_picture(node, &project));
    let (_seen, _) = a_square_picture_whose_writes_signal(&held.helper.sandbox, SEEN, SIDE);
    let reader = MemberWithItsProgram::inverting_a_picture("c_reader", &project);
    for tick in 1..=TICKS_BEFORE_THE_ONE_LOOKED_AT {
        run_a_whole_tick(&project, tick, &exporters.each_ref(), &held, &reader);
    }

    let tick = TICKS_BEFORE_THE_ONE_LOOKED_AT + 1;
    let (pictures, held_ticking) = held
        .helper
        .registry
        .frame_programs_of_the_helper()
        .while_the_program_is_held(held.retained.program_id, || {
            let held_ticking = held.tick_on_its_thread(tick, GREEN);
            let pictures = exporters
                .each_ref()
                .map(|exporter| exporter.send(exporter.painting(tick, GREEN)))
                .map(|exporting| {
                    assert!(
                        is_answered_in_time(&exporting),
                        "the exporter waited for the rest of its compile"
                    );
                    let exported = exporting.join().expect("the tick is answered").1;
                    assert_it_ran(&exported);
                    the_picture_exported_by(&exported)
                });
            for picture in &pictures {
                gpu.frame_id_of_a_gpu_pool_slot_frame_still_published(picture)
                    .expect("the picture is published until its compile fails");
            }
            gpu.refuse_the_next_submission_of_lists_together();
            (pictures, held_ticking)
        });
    let _refused_too = held_ticking.join().expect("the rest is answered");
    for exporter in &exporters {
        exporter.wait_until_its_ticks_are_over();
        assert_eq!(
            exporter
                .helper
                .registry
                .frame_programs_of_the_helper()
                .ticks_failed_once_answered(),
            1
        );
    }

    for picture in &pictures {
        assert!(
            matches!(
                gpu.frame_id_of_a_gpu_pool_slot_frame_still_published(picture),
                Err(FrameOfAGpuPoolSlotNotRead::Retired(_))
            ),
            "slot {} still publishes a picture nothing drew",
            picture.slot
        );
    }
    let reading = [reader.send(reader.reading(tick, &pictures[1]))];
    project.compile_until_each_is_answered(&reading, true);
    let [reading] = reading;
    assert_eq!(
        refusal_of(&reading.join().expect("the tick is answered").1),
        Some(FrameProgramTickRefusal::ImportedFrameRetired)
    );
}

/// Give every picture the pool of `picture` publishes a completion timeline
/// where it carries none, as a driver exporting no semaphore leaves it.
fn give_each_picture_of_the_pool_a_completion_timeline(
    gpu: &GpuContext,
    picture: GpuPoolSlotFrameDescriptorBody,
) {
    let store = gpu.surface_store().expect("the service is wired in");
    let claim_table = store
        .check_out_leases()
        .expect("the service leases check-outs")
        .gpu_pool_claim_tables()
        .table_named(&picture.pool)
        .expect("the exporter's pool");
    for row in claim_table.rows_leased_to_slots() {
        let (generation, _) = claim_table
            .published_generation_of_the_row(row.row_index)
            .expect("a leased row is one of the table's");
        let picture_id = gpu
            .published_frame_id_of_the_gpu_pool_slot_frame(&GpuPoolSlotFrameDescriptorBody {
                slot: row.row_index,
                generation,
                ..picture
            })
            .expect("a frame of a pool this process holds");
        let Some(registered) = gpu
            .producer_registered_texture_for_surface_id(&picture_id)
            .filter(|registered| registered.completion_timeline().is_none())
        else {
            continue;
        };
        let timeline = HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
            .expect("a host timeline");
        gpu.register_texture_with_completion_timeline(
            &picture_id,
            registered.texture().clone(),
            Some(Arc::new(timeline)),
        );
        gpu.producer_registered_texture_for_surface_id(&picture_id)
            .expect("the picture's texture is registered again")
            .note_the_access_a_write_left(registered.access_left());
    }
}

/// A tick answered with a picture before its compile is submitted, which the
/// queue then refuses, retires the picture, whatever the driver exports.
///
/// Fail-without-fix: answer the tick with nothing to run where its list is
/// never submitted, and the picture stays published.
#[test]
fn a_tick_answered_ahead_of_a_refused_submission_retires_its_picture() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("exporter", 0)]);
    let gpu = project.gpu.clone();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let picture_of_the_tick_before = Mutex::new(None);
    let exporter =
        MemberWithItsProgram::exporting_a_picture_through("exporter", &project, |tick| {
            let gpu = project.gpu.clone();
            Arc::new(
                move |delta: &FrameProgramDelta,
                      answer_now: &mut dyn FnMut(&FrameProgramTickAnswered)| {
                    let mut picture_before =
                        picture_of_the_tick_before.lock().expect("nothing panicked");
                    if let Some(picture) = picture_before.take() {
                        let gpu = gpu.clone();
                        tick_test_hooks::between_the_next_resolution_and_its_passes(move || {
                            give_each_picture_of_the_pool_a_completion_timeline(&gpu, picture);
                        });
                    }
                    let answered = tick(delta, answer_now);
                    *picture_before = Some(the_picture_exported_by(&answered));
                    answered
                },
            )
        });
    let the_picture_of_tick = |tick| {
        let (_, exported) = exporter
            .send(exporter.painting(tick, GREEN))
            .join()
            .expect("the tick is answered");
        assert_it_ran(&exported);
        exporter.wait_until_its_ticks_are_over();
        the_picture_exported_by(&exported)
    };
    the_picture_of_tick(1);

    gpu.refuse_the_next_submission_of_lists_together();
    let never_drawn = the_picture_of_tick(2);

    assert!(
        matches!(
            gpu.frame_id_of_a_gpu_pool_slot_frame_still_published(&never_drawn),
            Err(FrameOfAGpuPoolSlotNotRead::Retired(_))
        ),
        "the slot still publishes a picture nothing drew"
    );
}
