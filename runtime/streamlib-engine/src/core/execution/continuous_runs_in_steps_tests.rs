// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node on a clock that runs in steps for a while, as a project sped up past real
//! time does, its clock and host played by a world whose time moves only as the loop waits.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::node_scheduling_loop::*;
use crate::core::context::{BeatTickPublishedAfter, ProjectBeat};
use crate::core::execution::continuous_schedule::{TickOfARun, tick_of_the_run_in_progress};
use crate::iceoryx2::{InputMailboxesInner, OutputWriterInner};

/// A clock free of the step barrier for the node's first runs, then behind it for some steps,
/// then free of it again, and the node's runs on it.
struct World {
    pace_now_ns: i64,
    step_ns: i64,
    runs_before_the_steps: usize,
    steps_to_open: u64,
    runs_before_it_stops: usize,
    behind_the_barrier: bool,
    steps_opened: u64,
    runs: Vec<TickOfARun>,
    /// Each run by the pace time it began at, and whether it ran in a step.
    began: Vec<(i64, bool)>,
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
            steps_opened: 0,
            runs: Vec::new(),
            began: Vec::new(),
        }))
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
        let began = (world.pace_now_ns, counted_on_the_step_ledger);
        world.began.push(began);
        world
            .runs
            .push(tick_of_the_run_in_progress().expect("a continuous run is on a tick"));
        if world.runs.len() == world.runs_before_the_steps {
            world.behind_the_barrier = true;
        }
    }

    fn note_step_finished(&mut self, _step_index: u64) {}

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>> {
        None
    }

    fn output_writer(&self) -> Option<Arc<OutputWriterInner>> {
        None
    }

    #[cfg(unix)]
    fn control_arrival_fd(&self) -> Option<std::os::fd::RawFd> {
        None
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        let world = self.0.borrow();
        if world.runs.len() >= world.runs_before_it_stops {
            NodeSchedulingLoopControl::Stop
        } else {
            NodeSchedulingLoopControl::KeepRunning
        }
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
        world.steps_opened += 1;
        Some(world.steps_opened - 1)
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
