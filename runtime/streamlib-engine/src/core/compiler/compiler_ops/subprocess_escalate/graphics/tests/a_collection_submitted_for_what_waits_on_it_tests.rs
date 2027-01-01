// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member's tick, answered and held back for a deeper member, is submitted
//! as soon as something needs it to be: a reader outside its collection, or
//! another request of its own helper. Nothing here tells the compile point a
//! member finished the step, so a tick nothing has submitted waits on.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::a_tick_answered_before_its_submission_tests::completion_timeline_of;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, ProjectWithNodesOnTheBeat, a_draw_handed_off_at_its_submit_through_a_ring_of,
    a_helper_and_its_worker, assert_it_ran, comes_to_hold, each_ticks_twice_together,
    send_on_a_thread, wait_until_the_ticks_of_a_program_are_over,
};
use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_surface, taking_its_color_per_frame, with_the_color,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDeclareFrameProgram;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::iceoryx2::FrameProgramTickAnswered;

const SIDE: u32 = 16;

/// The longest what a test does may take before the tick it waits for is
/// submitted for it.
const NOTHING_HERE_TAKES_AS_LONG_AS: Duration = Duration::from_secs(5);

/// Long enough for a tick free of the step barrier to pass its cutoff, were one
/// taken here.
pub(super) const LONGER_THAN_A_CUTOFF: Duration = Duration::from_millis(100);

pub(super) fn a_root_and_a_deeper_member() -> ProjectWithNodesOnTheBeat {
    ProjectWithNodesOnTheBeat::stepping_with_links(
        &[("a_root", 0), ("b_deeper", 1)],
        &[("a_root", "b_deeper")],
    )
}

/// Run `what_waits`, submitting every tick of `project` should it last past
/// [`NOTHING_HERE_TAKES_AS_LONG_AS`], so a test it hangs in ends: whether it
/// returned without that.
pub(super) fn returns_by_itself(
    project: &ProjectWithNodesOnTheBeat,
    what_waits: impl FnOnce(),
) -> bool {
    let returned = Arc::new(AtomicBool::new(false));
    let submits_it_late = {
        let returned = Arc::clone(&returned);
        let project_clock = Arc::clone(&project.clock);
        std::thread::spawn(move || {
            let returned_in_time = comes_to_hold(NOTHING_HERE_TAKES_AS_LONG_AS, || {
                returned.load(Ordering::SeqCst)
            });
            while !returned.load(Ordering::SeqCst) {
                project_clock
                    .frame_program_compile_point()
                    .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
                std::thread::sleep(Duration::from_millis(1));
            }
            returned_in_time
        })
    };
    what_waits();
    returned.store(true, Ordering::SeqCst);
    submits_it_late.join().expect("nothing panicked")
}

/// A root with two programs, each drawing into a target of its own whose writes
/// signal, so its ticks are answered before they are submitted, and a deeper
/// member its ticks wait for.
struct RootWithTwoPrograms {
    helper: HelperDeclaringPrograms,
    programs: [EscalateResponseFrameProgramRetained; 2],
    _targets: [crate::core::context::PooledTextureHandle; 2],
    _worker: crate::core::compiler::compiler_ops::subprocess_bridge::FrameProgramWorkerUnderTest,
}

const TARGETS: [&str; 2] = ["drawn-first", "drawn-second"];

impl RootWithTwoPrograms {
    /// The node `a_root` of `project`, which ticked its first program twice
    /// with `deeper`.
    fn ticked_with(project: &ProjectWithNodesOnTheBeat, deeper: &MemberOnTheBeat) -> Self {
        let (helper, worker) = a_helper_and_its_worker("a_root", project, |tick| tick);
        let targets = TARGETS
            .map(|target| a_square_picture_whose_writes_signal(&helper.sandbox, target, SIDE).0);
        let programs = TARGETS.map(|target| helper.declare_ok(Self::drawing_into(&helper, target)));
        let root = Self {
            helper,
            programs,
            _targets: targets,
            _worker: worker,
        };
        for tick in 1..=2 {
            for ticking in [root.tick(0, tick), deeper.tick_on_its_thread(tick, RED)] {
                assert_it_ran(&ticking.join().expect("the tick is answered").1);
            }
        }
        root.wait_until_its_ticks_are_over();
        root
    }

    fn drawing_into(
        helper: &HelperDeclaringPrograms,
        target: &str,
    ) -> EscalateRequestDeclareFrameProgram {
        a_program(
            target,
            vec![a_surface(target)],
            vec![a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                a_fixed_square(SIDE),
            )))],
            Vec::new(),
        )
    }

    /// Send the tick `tick` of the program at `program`, in green.
    fn tick(&self, program: usize, tick: u64) -> JoinHandle<(Duration, FrameProgramTickAnswered)> {
        let retained = &self.programs[program];
        let mut delta = a_delta_of(retained, tick);
        with_the_color(&mut delta, retained, 0, GREEN);
        let channel = retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel");
        send_on_a_thread(channel, delta)
    }

    /// Run the tick `tick` of its first program until it is answered, which
    /// leaves it waiting for the deeper member.
    fn tick_left_waiting(&self, tick: u64) {
        let (_, answered) = self.tick(0, tick).join().expect("the tick is answered");
        assert_it_ran(&answered);
        std::thread::sleep(LONGER_THAN_A_CUTOFF);
        assert!(
            completion_timeline_of(self.helper.sandbox.host_inner(), TARGETS[0])
                .a_write_is_reserved(),
            "the tick waits for the deeper member"
        );
    }

    fn wait_until_its_ticks_are_over(&self) {
        for program in &self.programs {
            wait_until_the_ticks_of_a_program_are_over(&self.helper.registry, program.program_id);
        }
    }
}

/// A reader on the CPU beside a deeper member has the picture submitted as it
/// asks for it, which is in the same collection as that member's. A tick no
/// such reader runs in is one submission.
///
/// Fail-without-fix: take the ask for no reason to submit, and the reader waits
/// for a member that may wait for the reader.
#[test]
fn a_reader_on_the_cpu_beside_a_deeper_member_has_its_picture_submitted_at_once() {
    let project = a_root_and_a_deeper_member();
    let [root, deeper] = ["a_root", "b_deeper"].map(|node| {
        MemberOnTheBeat::drawing(
            node,
            &project,
            a_draw_handed_off_at_its_submit_through_a_ring_of(4),
        )
    });
    each_ticks_twice_together(&[&root, &deeper]);
    let members = [&root, &deeper];
    for member in members {
        member.wait_until_its_ticks_are_over();
    }
    let host = root.helper.sandbox.host_inner();
    let submissions_of_a_tick = |tick: u64, a_reader_runs: bool| {
        let submissions_before = host.queue_submission_count();
        for member in members {
            let ticking = member.tick_on_its_thread(tick, GREEN);
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
            if a_reader_runs && std::ptr::eq(member, &root) {
                let read = completion_timeline_of(host, &root.surface_id);
                assert!(
                    returns_by_itself(&project, || {
                        read.have_the_reserved_writes_submitted_within(
                            NOTHING_HERE_TAKES_AS_LONG_AS * 2,
                        )
                        .expect("the picture is submitted");
                    }),
                    "the reader waits for the deeper member"
                );
            }
        }
        for member in members {
            member.wait_until_its_ticks_are_over();
        }
        host.queue_submission_count() - submissions_before
    };

    assert_eq!(submissions_of_a_tick(3, false), 1);
    assert_eq!(submissions_of_a_tick(4, true), 2);
    assert_eq!(submissions_of_a_tick(5, false), 1);
    root.helper.assert_every_pixel_of_is(
        &root.surface_id,
        GREEN_RGBA,
        "the picture the reader has submitted is drawn",
    );
}

/// The helper's worker takes its next delta only once the tick before is
/// submitted: the delta waiting has it submitted.
///
/// Fail-without-fix: look for no delta waiting, and the second program's tick
/// is never answered.
#[test]
fn a_second_program_s_tick_of_a_member_waits_for_no_other_member() {
    let project = a_root_and_a_deeper_member();
    let deeper = MemberOnTheBeat::of("b_deeper", &project);
    let root = RootWithTwoPrograms::ticked_with(&project, &deeper);
    root.tick_left_waiting(3);
    let sent_at = Instant::now();
    assert!(
        returns_by_itself(&project, || {
            let second = root.tick(1, 3);
            assert_it_ran(&second.join().expect("the tick is answered").1);
        }),
        "the second program's tick waited {:?} for the deeper member",
        sent_at.elapsed()
    );
    assert_it_ran(&deeper.tick_on_its_thread(3, GREEN).join().expect("ticks").1);
    root.wait_until_its_ticks_are_over();
    for target in TARGETS {
        root.helper
            .assert_every_pixel_of_is(target, GREEN_RGBA, "both programs draw");
    }
}

/// The helper declares its program again, or takes hold of its buffers, while a
/// tick holding both waits for a deeper member: the tick is submitted.
///
/// Fail-without-fix: only lock what the tick holds, and the helper's request
/// waits for another node.
#[test]
fn a_request_of_a_helper_for_what_its_tick_holds_waits_for_no_other_member() {
    let project = a_root_and_a_deeper_member();
    let deeper = MemberOnTheBeat::of("b_deeper", &project);
    let root = RootWithTwoPrograms::ticked_with(&project, &deeper);
    let requests: [(&str, &dyn Fn()); 2] = [
        ("declares its program again", &|| {
            root.helper
                .declare_ok(RootWithTwoPrograms::drawing_into(&root.helper, TARGETS[0]));
        }),
        ("takes hold of its buffers", &|| {
            drop(root.helper.registry.hold_the_helper_buffers());
        }),
    ];
    for (tick, (request, make_it)) in (3..).zip(requests) {
        root.tick_left_waiting(tick);
        assert!(
            returns_by_itself(&project, make_it),
            "a helper that {request} waits for the deeper member"
        );
        assert_it_ran(
            &deeper
                .tick_on_its_thread(tick, GREEN)
                .join()
                .expect("ticks")
                .1,
        );
        root.wait_until_its_ticks_are_over();
    }
}
