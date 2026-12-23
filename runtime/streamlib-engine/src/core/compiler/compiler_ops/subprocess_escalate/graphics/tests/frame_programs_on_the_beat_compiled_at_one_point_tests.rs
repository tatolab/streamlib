// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame programs of a project's GPU nodes on the beat, each ticked over
//! its own helper's channel, compiled at the project clock's one compile
//! point: ticks of members of one collection are submitted together, and a
//! member whose helper is gone holds no other member's tick past its cutoff.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_registered_texture, a_surface, taking_its_color_per_frame,
    with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    FrameProgramTickDispatch, FrameProgramTicksOfOneNode, FrameProgramWorkerUnderTest,
    LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER, the_engines_frame_program_tick, the_helpers_side_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::{
    HowACollectionCompiles, NodesOnTheBeatAndTheirLinks, ProjectBeat, ProjectClock,
    ProjectClockSpec,
};
use crate::iceoryx2::{
    FrameProgramChannelServiceNames, FrameProgramDelta, FrameProgramTickAnswered,
    FrameProgramTickOutcome,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 16;

/// A project as its GPU nodes on the beat share it: the clock whose compile
/// point collects their ticks, and the one GPU context all of them run on.
pub(super) struct ProjectWithNodesOnTheBeat {
    pub(super) clock: Arc<ProjectClock>,
    pub(super) gpu: GpuContext,
}

impl ProjectWithNodesOnTheBeat {
    /// A project run by `clock`, on a GPU context of its own.
    fn run_by(clock: Arc<ProjectClock>) -> Self {
        let gpu = a_gpu();
        gpu.graphics_frames_in_flight_budget()
            .follow_the_project_clock(Arc::clone(&clock));
        Self { clock, gpu }
    }

    /// A project whose clock runs free of the step barrier, with `depths`
    /// placed on its beat.
    pub(super) fn running_free(depths: &[(&str, u32)]) -> Self {
        Self::run_by(a_clock_with_on_its_beat(
            ProjectClockSpec::real(),
            depths,
            &[],
        ))
    }

    /// A project stepping behind the step barrier, with `depths` placed on its
    /// beat: a collection compiles once every member is in, or by the ledger.
    pub(super) fn stepping(depths: &[(&str, u32)]) -> Self {
        Self::stepping_with_links(depths, &[])
    }

    /// [`Self::stepping`], its nodes joined by `links`, each from a source to a
    /// destination.
    pub(super) fn stepping_with_links(depths: &[(&str, u32)], links: &[(&str, &str)]) -> Self {
        Self::run_by(a_clock_with_on_its_beat(a_stepped_clock(), depths, links))
    }

    /// [`Self::stepping`], its GPU told of no clock: an import not ready is
    /// read as on a free clock, by the frame before it.
    pub(super) fn stepping_on_a_gpu_that_waits_for_no_frame(depths: &[(&str, u32)]) -> Self {
        Self {
            clock: a_stepped_clock_with_on_its_beat(depths),
            gpu: a_gpu(),
        }
    }

    /// Have the compile point compile each collection the rest of whose
    /// members finished the step, all of them where `every_other_finished`
    /// and none where not, until each tick of `ticking` is answered.
    pub(super) fn compile_until_each_is_answered<Answered>(
        &self,
        ticking: &[std::thread::JoinHandle<Answered>],
        every_other_finished: bool,
    ) {
        while !ticking.iter().all(std::thread::JoinHandle::is_finished) {
            self.clock
                .frame_program_compile_point()
                .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| {
                    every_other_finished
                });
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A sandbox over the project's GPU context, for one node of it.
    fn gpu_sandbox_of_a_node(&self) -> GpuContextLimitedAccess {
        GpuContextLimitedAccess::new(self.gpu.clone())
    }
}

/// A member on the beat: its helper, the program it declared, drawing the
/// color each delta carries into `surface_id`, and its frame program worker.
pub(super) struct MemberOnTheBeat {
    pub(super) helper: HelperDeclaringPrograms,
    pub(super) retained: EscalateResponseFrameProgramRetained,
    pub(super) channel: FrameProgramChannelServiceNames,
    pub(super) surface_id: String,
    target: TargetOfAMember,
    worker: FrameProgramWorkerUnderTest,
}

/// What a member draws each tick.
pub(super) struct WhatAMemberDraws {
    /// The side of the square target it draws into, in pixels.
    pub(super) target_side: u32,
    /// How many times each tick draws into the target.
    pub(super) draws_each_tick: usize,
    /// How many slots the descriptor ring of the kernel it draws through
    /// holds.
    pub(super) slots_of_its_kernel_ring: u32,
    /// Whether the target's writes signal a completion timeline of its own,
    /// so each tick is answered at its submit rather than once it completes.
    pub(super) target_handed_off_at_its_submit: bool,
}

/// A member's target, held while the member draws into it, with the
/// completion timeline its writes signal, where they signal one.
struct TargetOfAMember {
    _texture: crate::core::context::PooledTextureHandle,
    completion_timeline: Option<Arc<HostVulkanTimelineSemaphore>>,
}

impl MemberOnTheBeat {
    /// The node `node`, drawing once into a small target, its ticks
    /// compiled at `project`'s compile point.
    pub(super) fn of(node: &str, project: &ProjectWithNodesOnTheBeat) -> Self {
        Self::of_ticking_through(node, project, |tick_dispatch| tick_dispatch)
    }

    /// [`Self::of`], its worker ticking through what `around` makes of the
    /// engine's tick dispatch.
    fn of_ticking_through(
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
        around: impl FnOnce(FrameProgramTickDispatch) -> FrameProgramTickDispatch,
    ) -> Self {
        Self::drawing_through(
            node,
            project,
            WhatAMemberDraws {
                target_side: SIDE,
                draws_each_tick: 1,
                slots_of_its_kernel_ring: 2,
                target_handed_off_at_its_submit: false,
            },
            around,
        )
    }

    /// The node `node`, drawing `what` each tick, its ticks compiled at
    /// `project`'s compile point.
    pub(super) fn drawing(
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
        what: WhatAMemberDraws,
    ) -> Self {
        Self::drawing_through(node, project, what, |tick_dispatch| tick_dispatch)
    }

    /// [`Self::drawing`], its worker ticking through what `around` makes of
    /// the engine's tick dispatch.
    fn drawing_through(
        node: &str,
        project: &ProjectWithNodesOnTheBeat,
        what: WhatAMemberDraws,
        around: impl FnOnce(FrameProgramTickDispatch) -> FrameProgramTickDispatch,
    ) -> Self {
        let (helper, worker) = a_helper_and_its_worker(node, project, around);
        let paint = helper.a_paint_kernel_whose_ring_holds(what.slots_of_its_kernel_ring);
        let surface_id = format!("{node}-target");
        let target = if what.target_handed_off_at_its_submit {
            let (target, completion_timeline) = a_square_picture_whose_writes_signal(
                &helper.sandbox,
                &surface_id,
                what.target_side,
            );
            TargetOfAMember {
                _texture: target,
                completion_timeline: Some(completion_timeline),
            }
        } else {
            TargetOfAMember {
                _texture: a_registered_texture(&helper.sandbox, &surface_id, what.target_side),
                completion_timeline: None,
            }
        };
        let draw_passes = (0..what.draws_each_tick)
            .map(|_| {
                a_draw_pass(taking_its_color_per_frame(a_draw(
                    &paint,
                    0,
                    None,
                    Some(RED),
                    a_fixed_square(what.target_side),
                )))
            })
            .collect();
        let retained = helper.declare_ok(a_program(
            "scene",
            vec![a_surface(&surface_id)],
            draw_passes,
            Vec::new(),
        ));
        let channel = retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel");
        Self {
            helper,
            retained,
            channel,
            surface_id,
            target,
            worker,
        }
    }

    /// Have the helper tick `tick` in `color` on a thread of its own; the
    /// thread answers how long it waited for the answer, and the answer.
    pub(super) fn tick_on_its_thread(
        &self,
        tick: u64,
        color: [f32; 4],
    ) -> std::thread::JoinHandle<(Duration, FrameProgramTickAnswered)> {
        let mut delta = a_delta_of(&self.retained, tick);
        with_the_color(&mut delta, &self.retained, 0, color);
        send_on_a_thread(self.channel.clone(), delta)
    }

    /// Wait until the worker is done with every tick of the member it
    /// answered, one answered ahead of its submission included.
    pub(super) fn wait_until_its_ticks_are_over(&self) {
        wait_until_the_ticks_of_a_program_are_over(&self.helper.registry, self.retained.program_id);
    }

    /// Tear its bridge down, as the node's stop does: whether that ended by
    /// itself, within [`LONGEST_A_TEARDOWN_TAKES`]. Every collection of
    /// `project` then compiles, so it ends either way.
    pub(super) fn its_teardown_ends_by_itself(&self, project: &ProjectWithNodesOnTheBeat) -> bool {
        std::thread::scope(|scope| {
            let tearing_down = scope.spawn(|| self.worker.tear_the_bridge_down());
            let ended_by_itself =
                comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || tearing_down.is_finished());
            project
                .clock
                .frame_program_compile_point()
                .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
            ended_by_itself
        })
    }

    /// The value the timeline of the member's target reached.
    pub(super) fn value_its_target_reached(&self) -> u64 {
        self.target
            .completion_timeline
            .as_ref()
            .expect("a target whose writes signal")
            .current_value()
            .expect("the timeline reads")
    }

    /// Wait until the GPU ran every tick of the member and the GPU times of
    /// each are read, so its next tick reads none: a software GPU reads them
    /// only once its whole queue is idle, which it never is while held back.
    fn wait_until_the_gpu_times_of_its_ticks_are_read(&self) {
        self.wait_until_its_ticks_are_over();
        let host = self.helper.sandbox.host_inner();
        assert!(
            comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || {
                self.helper
                    .registry
                    .read_the_completion_of_each_pass_list_handed_off(host)
                    .expect("the completion of each batch is read");
                self.helper
                    .registry
                    .pass_lists_of_the_helper()
                    .batches_still_running()
                    == 0
            }),
            "the GPU runs the member's ticks"
        );
    }

    /// Have the helper send the tick `tick` on a thread of its own, which
    /// waits for an answer that may never come.
    fn send_a_tick_on_its_thread(&self, tick: u64) -> std::thread::JoinHandle<()> {
        let channel = self.channel.clone();
        let delta = *a_delta_of(&self.retained, tick);
        std::thread::spawn(move || {
            let _answered_or_not = the_helpers_side_of(channel)
                .send_a_delta_and_wait_for_its_answer(
                    |sent| *sent = delta,
                    LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
                );
        })
    }
}

/// Wait, at most [`LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER`], until no tick of the
/// program `program_id` holds it, one answered ahead of its submission included.
/// `registry` keeps the program.
#[track_caller]
pub(super) fn wait_until_the_ticks_of_a_program_are_over(
    registry: &Arc<EscalateHandleRegistry>,
    program_id: u64,
) {
    let registry = Arc::clone(registry);
    let once_let_go_of = std::thread::spawn(move || {
        registry
            .frame_programs_of_the_helper()
            .while_the_program_is_held(program_id, || ());
    });
    assert!(
        comes_to_hold(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER, || {
            once_let_go_of.is_finished()
        }),
        "a tick of the program {program_id} is still under way"
    );
    once_let_go_of.join().expect("the program is kept");
}

/// Have a helper send `delta` over `channel` on a thread of its own, which
/// answers how long it waited for the answer, and the answer.
pub(super) fn send_on_a_thread(
    channel: FrameProgramChannelServiceNames,
    delta: Box<FrameProgramDelta>,
) -> std::thread::JoinHandle<(Duration, FrameProgramTickAnswered)> {
    std::thread::spawn(move || {
        let channel = the_helpers_side_of(channel);
        let sent_at = Instant::now();
        let answered = channel
            .send_a_delta_and_wait_for_its_answer(
                |sent| *sent = *delta,
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the worker answers the tick");
        (sent_at.elapsed(), answered)
    })
}

/// The helper of the node `node`, with the worker its ticks run on, compiled
/// at `project`'s compile point through what `around` makes of the
/// engine's tick dispatch.
pub(super) fn a_helper_and_its_worker(
    node: &str,
    project: &ProjectWithNodesOnTheBeat,
    around: impl FnOnce(FrameProgramTickDispatch) -> FrameProgramTickDispatch,
) -> (HelperDeclaringPrograms, FrameProgramWorkerUnderTest) {
    let sandbox = project.gpu_sandbox_of_a_node();
    let registry = EscalateHandleRegistry::new();
    let ticks_of_the_node = FrameProgramTicksOfOneNode::of_a_new_worker(
        node.to_string(),
        Some(Arc::clone(&project.clock)),
    );
    let worker = FrameProgramWorkerUnderTest::of_the_registry_ticking_through_for(
        Arc::clone(&registry),
        around(the_engines_frame_program_tick(
            sandbox.clone(),
            Arc::downgrade(&registry),
            None,
            ticks_of_the_node.clone(),
        )),
        ticks_of_the_node,
    );
    let helper = HelperDeclaringPrograms::of_the_node_keeping_its_handles_in(
        node,
        sandbox,
        Arc::clone(&registry),
    );
    (helper, worker)
}

/// A clock stepping behind the step barrier.
fn a_stepped_clock() -> ProjectClockSpec {
    ProjectClockSpec::Stepped {
        step_ns: 16_666_667,
        pace: None,
        stop_after_steps: None,
    }
}

/// A clock stepping behind the step barrier, with `depths` placed on its
/// beat: a collection compiles once every member is in, or by the ledger.
pub(super) fn a_stepped_clock_with_on_its_beat(depths: &[(&str, u32)]) -> Arc<ProjectClock> {
    a_clock_with_on_its_beat(a_stepped_clock(), depths, &[])
}

/// A clock running as `spec` says, with `depths` placed on its beat, joined by
/// `links`.
fn a_clock_with_on_its_beat(
    spec: ProjectClockSpec,
    depths: &[(&str, u32)],
    links: &[(&str, &str)],
) -> Arc<ProjectClock> {
    let project_clock = Arc::new(ProjectClock::starting_now(spec));
    project_clock
        .frame_program_compile_point()
        .tell_the_nodes_on_the_beat(NodesOnTheBeatAndTheirLinks {
            depth_of_each_node: depths
                .iter()
                .map(|(node, depth)| ((*node).to_owned(), *depth))
                .collect(),
            links: links
                .iter()
                .map(|(source, destination)| ((*source).to_owned(), (*destination).to_owned()))
                .collect(),
        });
    project_clock
}

/// Wait, at most `within`, until `holds` is true: whether it came to be.
pub(super) fn comes_to_hold(within: Duration, holds: impl Fn() -> bool) -> bool {
    let until = Instant::now() + within;
    while !holds() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// Have each of `members`, every node of its project handing ticks in, tick
/// twice, together, so each is a member expected in the collections after.
pub(super) fn each_ticks_twice_together(members: &[&MemberOnTheBeat]) {
    for tick in 1..=2 {
        let ticking: Vec<_> = members
            .iter()
            .map(|member| member.tick_on_its_thread(tick, RED))
            .collect();
        for ticking in ticking {
            assert_it_ran(&ticking.join().unwrap().1);
        }
    }
}

const LONGEST_A_TEARDOWN_TAKES: Duration = Duration::from_secs(2);

pub(super) const LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN: Duration = Duration::from_secs(2);

fn assert_it_runs_free_of_the_barrier(project_clock: &ProjectClock) {
    assert!(
        matches!(
            project_clock.how_a_collection_of_frame_program_ticks_compiles(),
            HowACollectionCompiles::ByItsCutoff(_)
        ),
        "a real clock runs free of the barrier"
    );
}

pub(super) fn assert_it_ran(answered: &FrameProgramTickAnswered) {
    assert!(
        matches!(
            answered.outcome(),
            Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
        ),
        "the tick ran: {answered:?}"
    );
}

/// Two members at one depth tick together: once each is expected, a tick is
/// compiled with the other's, both draw what their deltas carry, and the
/// compile point counts every tick it compiled. Behind the barrier no cutoff
/// parts a pair whose second tick comes late.
///
/// Red with each worker ticking on its own: the compile point counts nothing.
#[test]
fn members_on_the_beat_are_compiled_at_the_clocks_compile_point() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_render", 0), ("b_grade", 0)]);
    let render = MemberOnTheBeat::of("a_render", &project);
    let grade = MemberOnTheBeat::of("b_grade", &project);

    each_ticks_twice_together(&[&render, &grade]);
    let compile_point = project.clock.frame_program_compile_point();
    let before = compile_point.counted();

    for (tick, color) in [(3, RED), (4, GREEN)] {
        let both = [
            render.tick_on_its_thread(tick, color),
            grade.tick_on_its_thread(tick, color),
        ];
        for ticking in both {
            let (_, answered) = ticking.join().unwrap();
            assert_it_ran(&answered);
            assert_eq!(answered.tick, tick);
        }
    }

    for member in [&render, &grade] {
        member.helper.assert_every_pixel_of_is(
            &member.surface_id,
            GREEN_RGBA,
            "each member draws the color of its latest delta",
        );
    }
    let after = compile_point.counted();
    assert_eq!(
        (
            after.compiles - before.compiles,
            after.ticks_compiled - before.ticks_compiled,
        ),
        (2, 4),
        "each pair of ticks is compiled together: {after:?}"
    );
}

/// A member whose helper stalls sends no tick: the live member's tick alone
/// is compiled at its cutoff rather than waiting on it. Once the member,
/// having ticked again, is killed and its bridge torn down, as it is when
/// its helper dies, the live member's ticks no longer wait on it at all.
/// Each tick is answered within the helper's own wait for an answer.
///
/// Red without the cutoff: the live member's tick waits for the killed one
/// until its own wait for an answer runs out. Red without the teardown
/// taking the member off the compile point: the live member's next tick,
/// still expecting it, compiles at its cutoff.
#[test]
fn a_killed_member_helper_delays_no_tick_past_its_cutoff() {
    let project = ProjectWithNodesOnTheBeat::running_free(&[("killed", 0), ("live", 0)]);
    assert_it_runs_free_of_the_barrier(&project.clock);
    let compile_point = project.clock.frame_program_compile_point();
    let killed = MemberOnTheBeat::of("killed", &project);
    let live = MemberOnTheBeat::of("live", &project);
    each_ticks_twice_together(&[&killed, &live]);

    // The killed member's helper stalls for a tick.
    let before_the_first_tick_alone = compile_point.counted();
    assert_it_ran(&live.tick_on_its_thread(3, GREEN).join().unwrap().1);
    let after_the_first_tick_alone = compile_point.counted();
    // It ticks twice more, so it is expected again as it is killed.
    for tick in 4..=5 {
        for ticking in [
            killed.tick_on_its_thread(tick, GREEN),
            live.tick_on_its_thread(tick, GREEN),
        ] {
            assert_it_ran(&ticking.join().unwrap().1);
        }
    }
    killed.worker.tear_the_bridge_down();
    let before_once_it_left = compile_point.counted();
    assert_it_ran(&live.tick_on_its_thread(6, GREEN).join().unwrap().1);
    let once_it_left = compile_point.counted();

    assert_eq!(
        after_the_first_tick_alone.compiles_at_their_cutoff
            - before_the_first_tick_alone.compiles_at_their_cutoff,
        1,
        "the first tick alone compiles at its cutoff: {after_the_first_tick_alone:?}"
    );
    assert_eq!(
        (
            once_it_left.compiles - before_once_it_left.compiles,
            once_it_left.compiles_at_their_cutoff - before_once_it_left.compiles_at_their_cutoff,
        ),
        (1, 0),
        "a member that left is expected no more: {once_it_left:?}"
    );
    live.helper.assert_every_pixel_of_is(
        &live.surface_id,
        GREEN_RGBA,
        "the live member draws every tick",
    );
}

/// A member submits only with the rest of its compile: behind the barrier
/// both ticks are collected in one compile, and the earlier member, held
/// before it prepares, keeps the later one waiting with its work handed in,
/// unanswered; once let go both are answered.
///
/// Red without a tick waiting for the rest of its compile: the later member
/// never waits, and is answered while the earlier one is still held.
#[test]
fn a_member_submits_only_with_the_rest_of_its_compile() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_held", 0), ("b_free", 0)]);
    let compile_point = project.clock.frame_program_compile_point();
    let held = MemberOnTheBeat::of("a_held", &project);
    let free = MemberOnTheBeat::of("b_free", &project);
    each_ticks_twice_together(&[&held, &free]);
    let compiled_before = compile_point.counted();
    let waited_before = compile_point.ticks_that_waited_for_the_rest_of_their_compile();

    let (held_tick, free_tick, free_waited_for_the_rest, free_answered_while_held) = held
        .helper
        .registry
        .frame_programs_of_the_helper()
        .while_the_program_is_held(held.retained.program_id, || {
            let held_tick = held.tick_on_its_thread(3, GREEN);
            let free_tick = free.tick_on_its_thread(3, GREEN);
            let free_waited_for_the_rest =
                comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
                    compile_point.ticks_that_waited_for_the_rest_of_their_compile() > waited_before
                });
            let free_answered_while_held = free_tick.is_finished();
            (
                held_tick,
                free_tick,
                free_waited_for_the_rest,
                free_answered_while_held,
            )
        });

    assert!(
        free_waited_for_the_rest,
        "the later member hands its work in and waits for the rest of its compile"
    );
    assert!(
        !free_answered_while_held,
        "the later member submits only with the earlier one"
    );
    for ticking in [held_tick, free_tick] {
        let (_, answered) = ticking.join().unwrap();
        assert_it_ran(&answered);
        assert_eq!(answered.tick, 3);
    }
    let compiled_after = compile_point.counted();
    assert_eq!(
        (
            compiled_after.compiles - compiled_before.compiles,
            compiled_after.ticks_compiled - compiled_before.ticks_compiled,
        ),
        (1, 2),
        "both ticks are collected in one compile: {compiled_after:?}"
    );
}

/// Two members of one compile, each expected in the collections after its
/// first ticks, tick together, tick after tick: each pair of ticks is
/// collected in one compile, and its pass lists go to the queue in one
/// submission.
///
/// Red with each member's list submitted on its own: each tick of the pair
/// makes two submissions.
#[test]
fn the_lists_of_the_members_of_one_compile_go_to_the_queue_in_one_submission() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_first", 0), ("b_second", 0)]);
    let first = MemberOnTheBeat::of("a_first", &project);
    let second = MemberOnTheBeat::of("b_second", &project);
    each_ticks_twice_together(&[&first, &second]);
    let host = first.helper.sandbox.host_inner();
    let compile_point = project.clock.frame_program_compile_point();

    for tick in 3..=5 {
        let compiled_before = compile_point.counted();
        let submissions_before = host.queue_submission_count();
        let ticking = [
            first.tick_on_its_thread(tick, GREEN),
            second.tick_on_its_thread(tick, GREEN),
        ];
        for ticking in ticking {
            assert_it_ran(&ticking.join().unwrap().1);
        }
        assert_eq!(
            host.queue_submission_count() - submissions_before,
            1,
            "tick {tick} of the pair makes one queue submission"
        );
        let compiled_after = compile_point.counted();
        assert_eq!(
            (
                compiled_after.compiles - compiled_before.compiles,
                compiled_after.ticks_compiled - compiled_before.ticks_compiled,
            ),
            (1, 2),
            "tick {tick} of the pair is collected in one compile"
        );
    }
}

/// A clock running free whose beat's cutoff, half a second, falls long after
/// every member of a test is in.
fn one_tick_a_second() -> ProjectClockSpec {
    ProjectClockSpec::Real {
        beat: ProjectBeat::new(1, 1).expect("a beat"),
        beat_source: None,
    }
}

/// One draw each tick into a target handed off at its submit, through a kernel
/// whose descriptor ring holds `slots`.
pub(super) fn a_draw_handed_off_at_its_submit_through_a_ring_of(slots: u32) -> WhatAMemberDraws {
    WhatAMemberDraws {
        target_side: SIDE,
        draws_each_tick: 1,
        slots_of_its_kernel_ring: slots,
        target_handed_off_at_its_submit: true,
    }
}

/// Two members, their GPU held back from the first tick they run together,
/// tick on. The ticks running on the GPU never pass the budget, every tick
/// past it is skipped for both members alike and counted once, and once the
/// GPU catches up the next tick runs.
///
/// Fail-without-fix: count each member's frames alone, and no tick is skipped
/// though frames are dropped.
#[test]
fn a_tick_is_skipped_whole_while_the_budget_of_earlier_ticks_runs() {
    const TICKS: u64 = 8;
    let project = ProjectWithNodesOnTheBeat::run_by(a_clock_with_on_its_beat(
        one_tick_a_second(),
        &[("near", 0), ("far", 0)],
        &[],
    ));
    let [near, far] = ["near", "far"].map(|node| {
        MemberOnTheBeat::drawing(
            node,
            &project,
            a_draw_handed_off_at_its_submit_through_a_ring_of(TICKS as u32),
        )
    });
    each_ticks_twice_together(&[&near, &far]);
    // Read before the GPU is held: a member late for the other's collection
    // would read them after, and on a software GPU wait for it.
    for member in [&near, &far] {
        member.wait_until_the_gpu_times_of_its_ticks_are_read();
    }
    let host = near.helper.sandbox.host_inner();
    let budget = host.graphics_frames_in_flight_budget();
    let may_be_running = budget.frames_each_node_may_have_in_flight();
    let ticks_running = || {
        budget
            .most_ticks_of_the_beat_running(host)
            .expect("the ticks running are read")
    };
    assert!(comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || ticks_running() == 0));

    let host_device = Arc::clone(&host.device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let (skipped_before, dropped_before) = (budget.ticks_skipped(), budget.frames_dropped());
    let tick_together = |tick: u64| {
        [&near, &far]
            .map(|member| member.tick_on_its_thread(tick, GREEN))
            .map(|ticking| ticking.join().unwrap().1.outcome())
    };
    let mut skipped = 0;
    let mut deepest = 0;
    for tick in 3..3 + TICKS {
        let outcomes = tick_together(tick);
        assert_eq!(
            outcomes[0], outcomes[1],
            "tick {tick} runs for both or neither"
        );
        if outcomes[0] == Some(FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget) {
            skipped += 1;
        }
        deepest = deepest.max(ticks_running());
    }
    assert_eq!(deepest, may_be_running, "the most ticks running at once");
    assert_eq!(skipped, TICKS as usize - may_be_running);
    assert_eq!(budget.ticks_skipped() - skipped_before, skipped);
    assert_eq!(budget.frames_dropped() - dropped_before, 2 * skipped);

    gpu.let_go();
    assert!(comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || ticks_running() == 0));
    assert_eq!(
        tick_together(3 + TICKS),
        [Some(FrameProgramTickOutcome::Submitted); 2],
        "the next tick runs once the GPU caught up"
    );
}

/// Two projects, each with one member: while the GPU runs the first's whole
/// budget of ticks, and its next tick is skipped, the second's tick runs.
///
/// Fail-without-fix: have every project of the process share one GPU context,
/// and the second project's tick is skipped for the first's ticks.
#[test]
fn a_project_at_its_budget_skips_no_tick_of_another_project() {
    const TICKS: u64 = 8;
    let [busy, idle] = ["busy", "idle"].map(|node| {
        let project = ProjectWithNodesOnTheBeat::run_by(a_clock_with_on_its_beat(
            one_tick_a_second(),
            &[(node, 0)],
            &[],
        ));
        let member = MemberOnTheBeat::drawing(
            node,
            &project,
            a_draw_handed_off_at_its_submit_through_a_ring_of(TICKS as u32),
        );
        each_ticks_twice_together(&[&member]);
        (project, member)
    });
    let busy_host = busy.1.helper.sandbox.host_inner();
    let budget = busy_host.graphics_frames_in_flight_budget();
    for (_, member) in [&busy, &idle] {
        member.wait_until_the_gpu_times_of_its_ticks_are_read();
    }

    let host_device = Arc::clone(&busy_host.device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    busy_host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let outcome_of = |member: &MemberOnTheBeat, tick: u64| {
        member
            .tick_on_its_thread(tick, GREEN)
            .join()
            .unwrap()
            .1
            .outcome()
    };
    let past_the_budget = 3 + budget.frames_each_node_may_have_in_flight() as u64;
    for tick in 3..past_the_budget {
        assert_eq!(
            outcome_of(&busy.1, tick),
            Some(FrameProgramTickOutcome::Submitted)
        );
    }
    assert_eq!(
        outcome_of(&busy.1, past_the_budget),
        Some(FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget),
        "the busy project is at its budget"
    );
    assert_eq!(
        outcome_of(&idle.1, 3),
        Some(FrameProgramTickOutcome::Submitted),
        "the other project's tick runs"
    );
    drop(gpu);
}

/// A worker past its look at whether its helper was given up on, as its
/// bridge's teardown gives the helper up and takes its node off the compile
/// point, hands its tick in only after: the tick is withdrawn, so the
/// teardown, waiting out the worker's tick, never waits on the other member.
///
/// Red without the compile point refusing a worker that left: the tick waits
/// behind the barrier for the staying member, and the teardown with it.
#[test]
fn a_worker_whose_helper_was_given_up_on_as_it_ticked_holds_no_teardown() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("leaving", 0), ("staying", 0)]);
    let paused_past_its_look = Arc::new(AtomicBool::new(false));
    let the_next_tick_pauses = Arc::new(AtomicBool::new(false));
    let the_paused_tick_saw_its_worker_leave = Arc::new(OnceLock::new());
    let leaving = MemberOnTheBeat::of_ticking_through("leaving", &project, |tick_dispatch| {
        let project_clock = Arc::clone(&project.clock);
        let paused_past_its_look = Arc::clone(&paused_past_its_look);
        let the_next_tick_pauses = Arc::clone(&the_next_tick_pauses);
        let the_paused_tick_saw_its_worker_leave =
            Arc::clone(&the_paused_tick_saw_its_worker_leave);
        Arc::new(move |delta, answer_at_its_collection| {
            if the_next_tick_pauses.swap(false, Ordering::AcqRel) {
                paused_past_its_look.store(true, Ordering::Release);
                let saw_its_worker_leave = comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || {
                    project_clock
                        .frame_program_compile_point()
                        .counted()
                        .workers_left
                        > 0
                });
                the_paused_tick_saw_its_worker_leave
                    .set(saw_its_worker_leave)
                    .expect("one tick pauses");
            }
            tick_dispatch(delta, answer_at_its_collection)
        })
    });
    let staying = MemberOnTheBeat::of("staying", &project);
    each_ticks_twice_together(&[&leaving, &staying]);
    let compiled_before = project.clock.frame_program_compile_point().counted();

    the_next_tick_pauses.store(true, Ordering::Release);
    let _left_unanswered = leaving.send_a_tick_on_its_thread(3);
    assert!(comes_to_hold(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER, || {
        paused_past_its_look.load(Ordering::Acquire)
    }));
    let torn_down_in_time = leaving.its_teardown_ends_by_itself(&project);

    // The teardown waits out the worker's tick, so the paused tick has looked.
    assert_eq!(
        the_paused_tick_saw_its_worker_leave.get(),
        Some(&true),
        "the paused tick looked, and saw its worker leave before it was handed in"
    );
    assert!(
        torn_down_in_time,
        "the teardown waits on a tick handed in after its worker left"
    );
    let compiled_after = project.clock.frame_program_compile_point().counted();
    assert_eq!(
        compiled_after.ticks_compiled,
        compiled_before.ticks_compiled
    );
}
