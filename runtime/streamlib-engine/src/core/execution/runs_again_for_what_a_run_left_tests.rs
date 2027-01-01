// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reactive node whose last run left a picture undrawn, its inputs silent
//! since: it runs again a tick later, and no more once nothing is left.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::node_scheduling_loop::{
    NodeSchedulingLoopControl, NodeSchedulingLoopHost, RawWaitedDescriptor,
    run_reactive_scheduling_loop,
};
use super::readable_wake_descriptor::{ReadableWakeDescriptor, raw_waited_descriptor_of};
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::iceoryx2::{InputMailboxesInner, OutputWriterInner, ReadMode};

/// How long the node goes without a run before the test ends its loop: more
/// than the ticks of a 60 Hz beat a loaded machine may hold it up for.
const NO_MORE_RUNS_ONCE_NONE_CAME_FOR: Duration = Duration::from_secs(1);

/// A node no input reaches, whose first `runs_leaving_a_picture` runs each
/// leave one undrawn, the run a message once called for counted as made.
struct ANodeWithAPictureLeft {
    runs_leaving_a_picture: usize,
    runs: usize,
    last_ran: Instant,
    input_mailboxes: Arc<InputMailboxesInner>,
    /// Never made readable: the loop waits on it as on a control's.
    control: ReadableWakeDescriptor,
}

impl ANodeWithAPictureLeft {
    /// How many times such a node runs, the first run included.
    fn runs_until_it_rests(runs_leaving_a_picture: usize) -> usize {
        let input_mailboxes = Arc::new(InputMailboxesInner::new());
        input_mailboxes.add_port("picture", 1, ReadMode::SkipToLatest);
        let mut node = Self {
            runs_leaving_a_picture,
            runs: 1,
            last_ran: Instant::now(),
            input_mailboxes,
            control: ReadableWakeDescriptor::create().expect("a wake"),
        };
        run_reactive_scheduling_loop(
            "a node with a picture left",
            &mut node,
            &ProjectClock::starting_now(ProjectClockSpec::real()),
        );
        node.runs
    }
}

impl NodeSchedulingLoopHost for ANodeWithAPictureLeft {
    fn process(&mut self, _counted_on_the_step_ledger: bool) {
        self.runs += 1;
        self.last_ran = Instant::now();
    }

    fn its_last_run_left_something_to_draw(&self) -> bool {
        self.runs <= self.runs_leaving_a_picture
    }

    fn note_step_finished(&mut self, _step_index: u64) {}

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>> {
        Some(Arc::clone(&self.input_mailboxes))
    }

    fn output_writer(&self) -> Option<Arc<OutputWriterInner>> {
        None
    }

    fn control_arrival_fd(&self) -> Option<RawWaitedDescriptor> {
        Some(raw_waited_descriptor_of(&self.control.readable_end()))
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        if self.last_ran.elapsed() > NO_MORE_RUNS_ONCE_NONE_CAME_FOR {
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
        std::thread::sleep(machine_wait);
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        _after: Option<u64>,
        _longest_wait: Duration,
    ) -> Option<u64> {
        None
    }
}

/// The picture is drawn by the run after the last that left it, though no
/// input arrives.
///
/// Fail-without-fix: wait for an input alone, and the node never runs again.
#[test]
fn a_node_runs_again_until_the_picture_its_run_left_is_drawn() {
    assert_eq!(ANodeWithAPictureLeft::runs_until_it_rests(0), 1);
    assert_eq!(ANodeWithAPictureLeft::runs_until_it_rests(3), 4);
}

/// A picture no run ever draws, as of a producer gone since, does not run its
/// node for good.
#[test]
fn a_picture_that_never_can_be_drawn_leaves_its_node_at_rest() {
    assert_eq!(
        ANodeWithAPictureLeft::runs_until_it_rests(usize::MAX),
        1 + super::reactive_runs_on_the_beat::RUNS_AGAIN_WITHOUT_AN_INPUT as usize
    );
}
