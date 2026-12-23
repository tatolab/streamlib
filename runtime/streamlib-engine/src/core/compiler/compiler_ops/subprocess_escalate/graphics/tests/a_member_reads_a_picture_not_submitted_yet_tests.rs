// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member of the beat reading the picture a member before it exports, both
//! answered while the compile drawing the picture can't be submitted yet: the
//! reader runs after the picture on the GPU, and each value either answer
//! stands for is reached.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, MemberOnTheBeat, ProjectWithNodesOnTheBeat,
    a_helper_and_its_worker, assert_it_ran, comes_to_hold, send_on_a_thread,
};
use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, RED, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_surface, an_imported_texture, taking_its_color_per_frame,
    with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::FrameProgramWorkerUnderTest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestExportedTexture,
    EscalateRequestFrameProgramResource, EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramDeltaImportedSlot, FrameProgramTickAnswered,
    GpuPoolSlotFrameDescriptorBody,
};

const SIDE: u32 = 64;

const SEEN: &str = "what-the-reader-saw";

/// The ticks after which every slot the exporter's pool rotates through was
/// drawn into, so a tick's plan holds as it is collected.
const TICKS_BEFORE_THE_ONE_LOOKED_AT: u64 = 8;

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
        program: impl FnOnce(&HelperDeclaringPrograms) -> EscalateRequestDeclareFrameProgram,
    ) -> Self {
        let (helper, worker) = a_helper_and_its_worker(node, project, |tick| tick);
        let retained = helper.declare_ok(program(&helper));
        Self {
            helper,
            retained,
            _worker: worker,
        }
    }

    /// The member exporting a picture painted the color each tick carries.
    fn exporting_a_picture(node: &str, project: &ProjectWithNodesOnTheBeat) -> Self {
        Self::declaring(node, project, |helper| {
            a_program(
                "scene",
                vec![EscalateRequestFrameProgramResource::Export(
                    EscalateRequestExportedTexture {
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
                    },
                )],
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
        Self::declaring(node, project, |helper| {
            a_program(
                "reader",
                vec![an_imported_texture("rgba8_unorm"), a_surface(SEEN)],
                vec![a_draw_pass(a_draw(
                    &helper.invert,
                    1,
                    Some(0),
                    None,
                    a_fixed_square(SIDE),
                ))],
                Vec::new(),
            )
        })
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
        self.helper
            .registry
            .frame_programs_of_the_helper()
            .while_the_program_is_held(self.retained.program_id, || ());
    }
}

fn the_picture_exported_by(answered: &FrameProgramTickAnswered) -> GpuPoolSlotFrameDescriptorBody {
    answered
        .exported_frames()
        .first()
        .expect("the tick names the picture it exported")
        .gpu_pool_slot_frame()
}

fn completion_timeline_of(gpu: &GpuContext, surface_id: &str) -> Arc<SurfaceCompletionTimeline> {
    Arc::clone(
        gpu.producer_registered_texture_for_surface_id(surface_id)
            .expect("the surface is registered")
            .completion_timeline()
            .expect("the surface carries a completion timeline"),
    )
}

/// The reader's compile is the reader alone, submitted behind the exporter's,
/// which waits for a third member still preparing.
///
/// Fail-without-fix: have a list submitted on its own signal a value past the
/// one it reserved itself, and the reader's tick fails once it was answered.
#[test]
fn a_member_reading_a_picture_not_submitted_yet_is_answered_and_runs_after_it() {
    let project =
        ProjectWithNodesOnTheBeat::stepping(&[("a_exporter", 0), ("b_held", 0), ("c_reader", 1)]);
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
        let first = [
            exporter.send(exporter.painting(tick, RED)),
            held.tick_on_its_thread(tick, RED),
        ];
        project.compile_until_each_is_answered(&first, true);
        let [exported, rest] = first.map(|ticking| ticking.join().expect("the tick is answered").1);
        assert_it_ran(&exported);
        assert_it_ran(&rest);
        let then = [reader.send(reader.reading(tick, &the_picture_exported_by(&exported)))];
        project.compile_until_each_is_answered(&then, true);
        for ticking in then {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
        exporter.wait_until_its_ticks_are_over();
        reader.wait_until_its_ticks_are_over();
    }

    let tick = TICKS_BEFORE_THE_ONE_LOOKED_AT + 1;
    let submissions_before = gpu.queue_submission_count();
    let (picture, held_ticking, reading, both_were_answered, value_reserved, submissions) = held
        .helper
        .registry
        .frame_programs_of_the_helper()
        .while_the_program_is_held(held.retained.program_id, || {
            let answered_in_time = |ticking: &std::thread::JoinHandle<_>| {
                comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
                    ticking.is_finished()
                })
            };
            let held_ticking = held.tick_on_its_thread(tick, GREEN);
            let exporting = exporter.send(exporter.painting(tick, GREEN));
            assert!(
                answered_in_time(&exporting),
                "the exporter waited for the rest of its compile"
            );
            let exported = exporting.join().expect("the tick is answered").1;
            assert_it_ran(&exported);
            let picture = the_picture_exported_by(&exported);
            let reading = reader.send(reader.reading(tick, &picture));
            let both_were_answered = answered_in_time(&reading);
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
