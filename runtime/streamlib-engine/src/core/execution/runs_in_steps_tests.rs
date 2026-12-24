// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node, and a reactive one following it, on a clock that runs in steps for a while,
//! as a project sped up past real time does, its clock and host played by a world whose time moves only as the loop waits.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use streamlib_ipc_types::BeatTickAMessageWasWrittenOn;

use super::node_scheduling_loop::*;
use super::reactive_runs_on_the_beat::{ReactiveRunsOnTheBeat, WhatThisLookFound};
use crate::core::context::{BeatTickPublishedAfter, ProjectBeat, ProjectBeatTick};
use crate::core::execution::continuous_schedule::{TickOfARun, tick_of_the_run_in_progress};
use crate::iceoryx2::channel_sample_test_support::{TestChannelSample, TestLinkIntoAnInputPort};
use crate::iceoryx2::{InputMailboxesInner, OutputWriterInner, ReadMode};

/// What the loop had its host do, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhatTheHostDid {
    /// It looked for a control and did what must not run inside a frame, as a
    /// helper's host collects Python's garbage there.
    WhatRunsBetweenTwoFrames,
    /// It only looked for a control, a run being due.
    LookedWithARunOwed,
    Ran,
    FinishedAStep,
}

/// A clock free of the step barrier for the node's first runs, then behind it for some steps,
/// then free of it again, and the node's runs on it.
struct World {
    pace_now_ns: i64,
    step_ns: i64,
    runs_before_the_steps: usize,
    steps_to_open: u64,
    runs_before_it_stops: usize,
    behind_the_barrier: bool,
    /// The index of the first step the clock opens.
    first_step: u64,
    steps_opened: u64,
    /// What a reactive node reads: an upstream node's output, written in each step.
    upstream: Option<AnUpstreamNodesOutput>,
    runs: Vec<TickOfARun>,
    /// Each run by the pace time it began at, and whether it ran in a step.
    began: Vec<(i64, bool)>,
    host_did: Vec<WhatTheHostDid>,
}

impl World {
    fn stepping_after(
        runs_before_the_steps: usize,
        steps_to_open: u64,
        step_ns: i64,
        runs_before_it_stops: usize,
    ) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            pace_now_ns: 0,
            step_ns,
            runs_before_the_steps,
            steps_to_open,
            runs_before_it_stops,
            behind_the_barrier: runs_before_the_steps == 0,
            first_step: 0,
            steps_opened: 0,
            upstream: None,
            runs: Vec::new(),
            began: Vec::new(),
            host_did: Vec::new(),
        }))
    }
}

impl World {
    fn control_that_arrived(&self) -> NodeSchedulingLoopControl {
        if self.runs.len() >= self.runs_before_it_stops {
            NodeSchedulingLoopControl::Stop
        } else {
            NodeSchedulingLoopControl::KeepRunning
        }
    }
}

/// The output of a node on the beat, linked into a reactive node's input.
struct AnUpstreamNodesOutput {
    link: TestLinkIntoAnInputPort,
    mailboxes: Arc<InputMailboxesInner>,
}

impl AnUpstreamNodesOutput {
    fn read(as_it_is_read: ReadMode) -> Self {
        let mailboxes = Arc::new(InputMailboxesInner::new());
        mailboxes.add_port("beat", 16, as_it_is_read);
        Self {
            link: TestLinkIntoAnInputPort::bound_into(&mailboxes, "beat", 16),
            mailboxes,
        }
    }

    fn writes_on(&self, index: i64, pace_ns: i64) {
        self.link.send_written_on_the_timed_beat_tick(
            &TestChannelSample::carrying(0, &[0; 4]),
            Some(BeatTickAMessageWasWrittenOn { index, pace_ns }),
        );
    }
}

struct WorldsClock(Rc<RefCell<World>>);

impl ClockANodeSchedulingLoopPacesOn for WorldsClock {
    fn pace_now_ns(&self) -> i64 {
        self.0.borrow().pace_now_ns
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        deadline_ns.saturating_sub(self.0.borrow().pace_now_ns)
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        self.0.borrow().behind_the_barrier
    }

    fn beat(&self) -> ProjectBeat {
        ProjectBeat::DEFAULT
    }
}

struct WorldsHost(Rc<RefCell<World>>);

impl NodeSchedulingLoopHost for WorldsHost {
    fn process(&mut self, counted_on_the_step_ledger: bool) {
        let mut world = self.0.borrow_mut();
        world.host_did.push(WhatTheHostDid::Ran);
        let began = (world.pace_now_ns, counted_on_the_step_ledger);
        world.began.push(began);
        world
            .runs
            .push(tick_of_the_run_in_progress().expect("a continuous run is on a tick"));
        if world.runs.len() == world.runs_before_the_steps {
            world.behind_the_barrier = true;
        }
        if let Some(upstream) = &world.upstream {
            upstream
                .mailboxes
                .read_raw("beat")
                .expect("the port is there");
        }
    }

    fn note_step_finished(&mut self, _step_index: u64) {
        let mut world = self.0.borrow_mut();
        world.host_did.push(WhatTheHostDid::FinishedAStep);
    }

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>> {
        let world = self.0.borrow();
        world
            .upstream
            .as_ref()
            .map(|upstream| Arc::clone(&upstream.mailboxes))
    }

    fn beat_inbound_link_ids(&self) -> Option<Arc<[String]>> {
        let world = self.0.borrow();
        world
            .upstream
            .as_ref()
            .map(|_| Arc::from(["L-test-beat".to_string()]))
    }

    fn output_writer(&self) -> Option<Arc<OutputWriterInner>> {
        None
    }

    fn control_arrival_fd(
        &self,
    ) -> Option<crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor> {
        None
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        let mut world = self.0.borrow_mut();
        world
            .host_did
            .push(WhatTheHostDid::WhatRunsBetweenTwoFrames);
        world.control_that_arrived()
    }

    fn take_arrived_control_with_a_run_owed(&mut self) -> NodeSchedulingLoopControl {
        let mut world = self.0.borrow_mut();
        world.host_did.push(WhatTheHostDid::LookedWithARunOwed);
        world.control_that_arrived()
    }

    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        machine_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        self.0.borrow_mut().pace_now_ns += machine_wait.as_nanos() as i64;
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        _after: Option<u64>,
        _longest_wait: Duration,
    ) -> Option<u64> {
        let mut world = self.0.borrow_mut();
        if world.steps_opened == world.steps_to_open {
            world.behind_the_barrier = false;
            return None;
        }
        let step_ns = world.step_ns;
        world.pace_now_ns += step_ns;
        let step_index = world.first_step + world.steps_opened;
        world.steps_opened += 1;
        if let Some(upstream) = &world.upstream {
            upstream.writes_on(step_index as i64, world.pace_now_ns);
        }
        Some(step_index)
    }

    fn wait_for_a_beat_tick_published_after(
        &mut self,
        _after: Option<i64>,
        _longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat
    }
}

/// A clock stepped a 60 Hz picture at a time runs a node on an interval of 66 ms about every
/// fourth step, as a real clock would.
///
/// Fail-without-fix: run the node in every step, and all 240 steps run it.
#[test]
fn a_node_on_an_interval_of_its_own_runs_in_the_steps_its_interval_passed_by() {
    const STEP_NS: i64 = 16_666_667;
    let world = World::stepping_after(0, 240, STEP_NS, 61);

    run_continuous_scheduling_loop_on_its_project_clock(
        &mut WorldsHost(Rc::clone(&world)),
        &WorldsClock(Rc::clone(&world)),
        66,
    );

    let world = world.borrow();
    let in_steps: Vec<i64> = world
        .began
        .iter()
        .filter(|(_, in_a_step)| *in_a_step)
        .map(|(began_ns, _)| began_ns / STEP_NS)
        .collect();
    assert_eq!(in_steps.len(), 61, "four seconds at one run each 66 ms");
    assert!(
        in_steps
            .windows(2)
            .all(|pair| (3..=4).contains(&(pair[1] - pair[0]))),
        "ran in steps {in_steps:?}"
    );
}

/// A node on the beat runs on its timer, then in steps as the project is sped up, then on its
/// timer again: every run's `dt` is the time since the run before it, and no run skipped a tick
/// it ran a step in.
///
/// Fail-without-fix: count the steps' runs apart from the timer's, and the first run in a step
/// spans one period whatever passed, and the first on the timer after them spans, and skips, the
/// whole time the project was sped up.
#[test]
fn a_node_on_the_beat_counts_its_dt_on_as_the_clock_goes_into_steps_and_out_of_them() {
    const STEP_NS: i64 = 40_000_000;
    let world = World::stepping_after(5, 10, STEP_NS, 25);

    run_continuous_scheduling_loop_on_its_project_clock(
        &mut WorldsHost(Rc::clone(&world)),
        &WorldsClock(Rc::clone(&world)),
        0,
    );

    let world = world.borrow();
    assert_eq!(world.runs.len(), 25);
    assert_eq!(
        world
            .began
            .iter()
            .filter(|(_, in_a_step)| *in_a_step)
            .count(),
        10,
        "one run in each step"
    );
    for pair in world.runs.windows(2) {
        assert!(pair[1].pace_ns > pair[0].pace_ns);
        assert_eq!(
            pair[1].dt_ns,
            pair[1].pace_ns - pair[0].pace_ns,
            "the run on tick {} after the one on {}",
            pair[1].index,
            pair[0].index
        );
        assert_eq!(pair[1].ticks_skipped, 0);
    }
}

/// A reactive node follows the beat to its tick 10, then a clock's 5 ms steps, their index far
/// past the beat's, then the beat again: it runs on the first tick its upstream writes on after
/// the steps, its `dt` the time since its last step.
///
/// Fail-without-fix: keep the steps its link brought, and the node takes the last step for a tick
/// of the beat hundreds of ticks ahead, running on none until the beat gets there; count the
/// steps' runs apart, and its run spans the time since tick 10.
#[test]
fn a_node_following_the_beat_follows_it_again_once_the_clock_leaves_its_steps() {
    const STEP_NS: i64 = 5_000_000;
    const FIRST_STEP: u64 = 1_000;
    let beat = ProjectBeat::DEFAULT;
    let world = World::stepping_after(0, 8, STEP_NS, usize::MAX);
    {
        let mut world = world.borrow_mut();
        world.pace_now_ns = beat.pace_ns_of_tick(10);
        world.first_step = FIRST_STEP;
        world.upstream = Some(AnUpstreamNodesOutput::read(ReadMode::SkipToLatest));
        world.behind_the_barrier = false;
    }
    let clock = WorldsClock(Rc::clone(&world));
    let mut host = WorldsHost(Rc::clone(&world));
    let mut runs = ReactiveRunsOnTheBeat::default();
    let the_upstream_writes_on_tick = |index: i64| {
        let pace_ns = beat.pace_ns_of_tick(index);
        {
            let mut world = world.borrow_mut();
            world.pace_now_ns = pace_ns;
            let upstream = world.upstream.as_ref().expect("the upstream node");
            upstream.writes_on(index, pace_ns);
        }
        ProjectBeatTick { index, pace_ns }
    };

    the_upstream_writes_on_tick(10);
    let found = runs.look(&host, &clock);
    runs.run(found, &mut host);
    clock.0.borrow_mut().behind_the_barrier = true;
    runs.run_the_steps_while_it_follows_them(&mut host, &clock);
    let after_the_steps = the_upstream_writes_on_tick(13);
    let found = runs.look(&host, &clock);

    assert!(
        matches!(found, Some(WhatThisLookFound::RunOnTheTick(tick, _)) if tick == after_the_steps),
        "{found:?}"
    );
    runs.run(found, &mut host);
    let runs = &clock.0.borrow().runs;
    let ticks: Vec<i64> = runs.iter().map(|run| run.index).collect();
    assert_eq!(
        ticks,
        [10, 1000, 1001, 1002, 1003, 1004, 1005, 1006, 1007, 13]
    );
    for pair in runs.windows(2) {
        assert_eq!(pair[1].dt_ns, pair[1].pace_ns - pair[0].pace_ns);
        assert_eq!(pair[1].ticks_skipped, 0);
    }
}

/// What must not run inside a frame, as Python's garbage collections, runs once each run is done
/// and its step noted finished, and not again once the timer makes the next run due: there it
/// would hold that run up.
///
/// Fail-without-fix: look for a control as between two frames when the deadline has passed, and
/// it runs just before each run on the timer; note a step finished after that look, and it holds
/// the step open for every other node.
#[test]
fn what_runs_between_two_frames_runs_after_a_run_and_never_as_the_next_is_due() {
    use WhatTheHostDid::*;
    let world = World::stepping_after(3, 2, 40_000_000, 5);

    run_continuous_scheduling_loop_on_its_project_clock(
        &mut WorldsHost(Rc::clone(&world)),
        &WorldsClock(Rc::clone(&world)),
        0,
    );

    assert_eq!(
        world.borrow().host_did,
        [
            WhatRunsBetweenTwoFrames,
            Ran,
            WhatRunsBetweenTwoFrames,
            LookedWithARunOwed,
            Ran,
            WhatRunsBetweenTwoFrames,
            LookedWithARunOwed,
            Ran,
            // The clock went into steps, which the loop sees as it waits.
            WhatRunsBetweenTwoFrames,
            WhatRunsBetweenTwoFrames,
            Ran,
            FinishedAStep,
            WhatRunsBetweenTwoFrames,
            Ran,
            FinishedAStep,
            WhatRunsBetweenTwoFrames,
        ]
    );
}

/// A reactive node that takes two messages in one step, one a run, is only asked for a control
/// between those runs: what must not run inside a frame waits until the step is noted finished.
///
/// Fail-without-fix: look for a control as between two frames before the second run, and every
/// other node waits that long for the step.
#[test]
fn a_run_again_in_a_step_waits_for_nothing_that_runs_between_two_frames() {
    use WhatTheHostDid::*;
    let world = World::stepping_after(0, 1, 40_000_000, usize::MAX);
    let upstream = AnUpstreamNodesOutput::read(ReadMode::ReadNextInOrder);
    upstream.writes_on(0, 0);
    world.borrow_mut().upstream = Some(upstream);

    ReactiveRunsOnTheBeat::default().run_the_steps_while_it_follows_them(
        &mut WorldsHost(Rc::clone(&world)),
        &WorldsClock(Rc::clone(&world)),
    );

    assert_eq!(
        world.borrow().host_did[..6],
        [
            WhatRunsBetweenTwoFrames,
            Ran,
            LookedWithARunOwed,
            Ran,
            FinishedAStep,
            WhatRunsBetweenTwoFrames,
        ]
    );
}
