// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame an import read, as the answer to a tick given before its
//! submission names it: the one the program leases from then on, though the
//! tick then fails.

use super::a_frame_read_across_rates_tests::{
    FrameTheGpuStillWrites, an_inverting_reader_into, naming_as_it_is_ready,
    painted_as_the_version, surface_id_of, surface_id_read,
};
use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::a_tick_answered_before_its_submission_tests::{
    AnsweredWithTheRestHeld, TickOnItsThread, tick_with_the_rest_held,
};
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, ProjectWithNodesOnTheBeat, a_helper_and_its_worker, assert_it_ran,
    send_on_a_thread, wait_until_the_ticks_of_a_program_are_over,
};
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, RED, a_camera_frame_painted, refusal_of,
};
use crate::core::compiler::compiler_ops::subprocess_bridge::FrameProgramWorkerUnderTest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseGpuPoolSlotFrame,
};
use crate::core::context::{
    ClaimsOfOneFrame, PooledTextureHandle, SurfaceClaimedAgainstProducerReuse,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{FrameProgramTickAnswered, FrameProgramTickRefusal};

const SIDE: u32 = 64;

/// A member reading the frames of a camera on another rate, and one its
/// compile is held by.
struct ReaderAcrossRatesOnTheBeat {
    camera: HelperDeclaringPrograms,
    helper: HelperDeclaringPrograms,
    reader: EscalateResponseFrameProgramRetained,
    held: MemberOnTheBeat,
    /// The frame the reader read in its first two ticks.
    first_frame_id: String,
    project: ProjectWithNodesOnTheBeat,
    _seen: PooledTextureHandle,
    _worker: FrameProgramWorkerUnderTest,
    _live_service: LiveSurfaceShareServiceForATest,
}

impl ReaderAcrossRatesOnTheBeat {
    /// The two members, each ticked twice, the reader over the camera's first
    /// frame. The GPU's budget follows no clock here, so a frame not ready is
    /// read as on a free clock.
    fn having_read_a_first_frame() -> Self {
        let project = ProjectWithNodesOnTheBeat::stepping(&[("a_reading", 0), ("b_held", 0)]);
        let live_service = LiveSurfaceShareServiceForATest::wired_into(&project.gpu);
        let held = MemberOnTheBeat::of("b_held", &project);
        let (helper, worker) = a_helper_and_its_worker("a_reading", &project, |tick| tick);
        let camera = HelperDeclaringPrograms::of_the_node_over("a_camera", helper.sandbox.clone());
        let (seen, _) = a_square_picture_whose_writes_signal(&helper.sandbox, "seen", SIDE);
        let reader = an_inverting_reader_into(&helper, "seen");
        let first = a_camera_frame_painted(&camera, painted_as_the_version(1));
        read_until_no_list_runs(&camera);
        let member = Self {
            first_frame_id: surface_id_of(&helper, &first),
            camera,
            helper,
            reader,
            held,
            project,
            _seen: seen,
            _worker: worker,
            _live_service: live_service,
        };
        for tick in 1..=2 {
            assert_it_ran(&member.tick_with_the_other(tick, &first));
        }
        member
    }

    /// Have the helper tick `tick` on a thread of its own, naming `frame` as
    /// one of a node on another rate.
    fn tick_on_its_thread(
        &self,
        tick: u64,
        frame: &EscalateResponseGpuPoolSlotFrame,
    ) -> TickOnItsThread {
        let channel = self
            .reader
            .channel
            .clone()
            .expect("a retained program's reply names its channel");
        send_on_a_thread(channel, naming_as_it_is_ready(&self.reader, tick, frame))
    }

    /// The answer to the tick `tick`, compiled with the other member's.
    fn tick_with_the_other(
        &self,
        tick: u64,
        frame: &EscalateResponseGpuPoolSlotFrame,
    ) -> FrameProgramTickAnswered {
        let both = [
            self.tick_on_its_thread(tick, frame),
            self.held.tick_on_its_thread(tick, RED),
        ];
        self.project.compile_until_each_is_answered(&both, true);
        let [answered, the_other_answered] =
            both.map(|ticking| ticking.join().expect("the tick is answered").1);
        assert_it_ran(&the_other_answered);
        answered
    }

    /// The tick `tick`, answered while the other member still prepares.
    fn tick_answered_before_its_submission(
        &self,
        tick: u64,
        frame: &EscalateResponseGpuPoolSlotFrame,
        before_the_submission: impl FnOnce(),
    ) -> AnsweredWithTheRestHeld {
        let ticked = tick_with_the_rest_held(
            &self.held,
            tick,
            || self.tick_on_its_thread(tick, frame),
            before_the_submission,
        );
        assert!(
            ticked.while_the_rest_was_held,
            "tick {tick} is answered early"
        );
        assert_it_ran(&ticked.answered);
        ticked
    }

    /// The claims on `surface_id` once no tick of the reader still runs.
    fn claims_once_its_ticks_are_over(&self, surface_id: &str) -> ClaimsOfOneFrame {
        wait_until_the_ticks_of_a_program_are_over(&self.helper.registry, self.reader.program_id);
        read_until_no_list_runs(&self.helper);
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(surface_id)
    }
}

/// The tick naming a frame the GPU still writes says it read the one before;
/// the next, that frame, finished. Each is claimed once, the one before let go.
///
/// Fail-without-fix: name no frame in an answer given before the submission,
/// and the node can't tell which one its picture shows.
#[test]
fn a_tick_answered_before_its_submission_names_the_frame_it_reads() {
    let member = ReaderAcrossRatesOnTheBeat::having_read_a_first_frame();
    let next = FrameTheGpuStillWrites::painted_as(&member.camera, 2);

    let ticked = member.tick_answered_before_its_submission(3, &next.frame, || ());
    assert_it_ran(&ticked.the_rest_answered);
    assert_eq!(
        surface_id_read(&member.helper, &ticked.answered),
        member.first_frame_id,
        "the frame named is still written"
    );

    next.finish();
    let ticked = member.tick_answered_before_its_submission(4, &next.frame, || ());
    assert_it_ran(&ticked.the_rest_answered);
    assert_eq!(
        surface_id_read(&member.helper, &ticked.answered),
        next.surface_id
    );
    assert_eq!(
        [&next.surface_id, &member.first_frame_id]
            .map(|frame| member.claims_once_its_ticks_are_over(frame)),
        [
            ClaimsOfOneFrame { taken: 1, held: 1 },
            ClaimsOfOneFrame { taken: 1, held: 0 },
        ]
    );
}

/// The answer stands, so the frame it names stays leased, and the first tick
/// to run after reads it under the same claim.
///
/// Fail-without-fix: let go of the frame as the tick fails, and its producer
/// may draw over what the node was told it read.
#[test]
fn a_frame_named_by_the_answer_to_a_tick_that_then_fails_stays_leased() {
    let member = ReaderAcrossRatesOnTheBeat::having_read_a_first_frame();
    let next = FrameTheGpuStillWrites::painted_as(&member.camera, 2);
    next.finish();

    let ticked = member.tick_answered_before_its_submission(3, &next.frame, || {
        member
            .project
            .gpu
            .refuse_the_next_submission_of_lists_together();
    });
    let run_refused = Some(FrameProgramTickRefusal::RunRefused);
    assert_eq!(refusal_of(&ticked.the_rest_answered), run_refused);
    assert_eq!(
        surface_id_read(&member.helper, &ticked.answered),
        next.surface_id
    );
    let leased_once = ClaimsOfOneFrame { taken: 1, held: 1 };
    assert_eq!(
        member.claims_once_its_ticks_are_over(&next.surface_id),
        leased_once
    );

    let told_of_it = member.tick_with_the_other(4, &next.frame);
    assert_eq!(refusal_of(&told_of_it), run_refused);
    let answered = member.tick_with_the_other(5, &next.frame);
    assert_it_ran(&answered);
    assert_eq!(surface_id_read(&member.helper, &answered), next.surface_id);
    assert_eq!(
        member.claims_once_its_ticks_are_over(&next.surface_id),
        leased_once
    );
}
