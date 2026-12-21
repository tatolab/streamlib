// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use streamlib_ipc_types::HelperProcessStepProgressBoardEntry;

use crate::core::execution::ProcessExecution;

/// What one node has done in its project's steps: its entry on the step ledger
/// the step coordinator reads before it closes a step.
#[derive(Debug, Default)]
pub struct StepProgressOfOneNode {
    finishes_every_step: AtomicBool,
    stands_outside_the_step_barrier: AtomicBool,
    paces_its_own_callbacks: AtomicBool,
    panicked_mid_callback: AtomicBool,
    steps_finished: AtomicU64,
    callbacks_in_flight: AtomicU32,
    depth_in_each_step: AtomicU32,
    how_it_runs_on_the_beat: AtomicU8,
    follows_the_steps: AtomicBool,
    beat_inbound_link_ids: parking_lot::Mutex<Option<Arc<[String]>>>,
}

/// One node's step-ledger entry as it stood when read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepProgressReadingOfOneNode {
    /// Whether the node paces itself on project time, or as a reactive node
    /// follows the steps of the continuous nodes feeding it, and so must
    /// finish every step before it closes.
    pub finishes_every_step: bool,
    /// Whether the node paces itself on real time, so no step waits for it
    /// or for what it writes or reads.
    pub stands_outside_the_step_barrier: bool,
    /// How many steps the node finished; step `k` is finished once this
    /// exceeds `k`.
    pub steps_finished: u64,
    /// Callbacks of the node's started and not yet returned.
    pub callbacks_in_flight: u32,
    /// Whether a callback of the node's panicked, so it will never finish one
    /// again.
    pub panicked_mid_callback: bool,
    /// The depth the node waits at in each step among the project's nodes
    /// that run in each step, the continuous nodes and the reactive nodes
    /// following them, as the node itself last noted it.
    pub waits_at_depth: u32,
    /// How the node runs with respect to the project's beat.
    pub how_it_runs_on_the_beat: HowItRunsOnTheBeat,
}

/// How a node runs with respect to its project's beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum HowItRunsOnTheBeat {
    /// Off it: a manual node, a continuous node on an interval of its own, or
    /// one outside the step barrier.
    #[default]
    OffIt = 0,
    /// A continuous node that declares no interval: once on each tick.
    OnEachTick = 1,
    /// A reactive node: when an input arrives, or on the ticks its beat
    /// inbound links bring while it follows the beat.
    WhenAnInputArrives = 2,
}

impl HowItRunsOnTheBeat {
    fn from_its_byte(byte: u8) -> Self {
        match byte {
            1 => Self::OnEachTick,
            2 => Self::WhenAnInputArrives,
            _ => Self::OffIt,
        }
    }
}

impl StepProgressReadingOfOneNode {
    /// Whether the node is continuous and declares no interval, so it runs
    /// once on each tick of the project's beat.
    pub fn runs_on_the_projects_beat(&self) -> bool {
        self.how_it_runs_on_the_beat == HowItRunsOnTheBeat::OnEachTick
    }

    /// Whether the node is reactive, so it runs when an input arrives.
    pub fn runs_when_an_input_arrives(&self) -> bool {
        self.how_it_runs_on_the_beat == HowItRunsOnTheBeat::WhenAnInputArrives
    }

    /// Whether this node lets step `step_index` close: idle, and finished with
    /// the step when it must finish every one.
    pub fn lets_the_step_close(&self, step_index: u64) -> bool {
        self.stands_outside_the_step_barrier
            || (self.callbacks_in_flight == 0
                && (!self.finishes_every_step || self.steps_finished > step_index))
    }

    /// This reading with what the node's helper process wrote of its callbacks
    /// added: the node runs there, and its host here.
    pub fn with_what_its_helper_process_wrote(
        self,
        written_by_its_helper_process: HelperProcessStepProgressBoardEntry,
    ) -> Self {
        Self {
            finishes_every_step: self.finishes_every_step
                || written_by_its_helper_process.follows_the_steps != 0,
            steps_finished: self
                .steps_finished
                .max(written_by_its_helper_process.steps_finished),
            callbacks_in_flight: self
                .callbacks_in_flight
                .saturating_add(written_by_its_helper_process.callbacks_in_flight),
            waits_at_depth: written_by_its_helper_process.waits_at_depth,
            ..self
        }
    }
}

impl StepProgressOfOneNode {
    /// Note that this node paces itself on project time, so a step closes only
    /// once it finished it.
    pub fn note_it_finishes_every_step(&self) {
        self.finishes_every_step.store(true, Ordering::Release);
    }

    /// Note how this node runs, per `execution`: a continuous node that
    /// declares no interval runs once on each tick of the project's beat
    /// unless it stands outside the step barrier, and one on an interval of
    /// its own keeps its own timing on any clock; a reactive node runs when an
    /// input arrives.
    pub fn note_how_it_runs(&self, execution: &ProcessExecution) {
        let how_it_runs_on_the_beat = match execution {
            ProcessExecution::Continuous { interval_ms: 0 }
                if !self.stands_outside_the_step_barrier() =>
            {
                HowItRunsOnTheBeat::OnEachTick
            }
            ProcessExecution::Reactive => HowItRunsOnTheBeat::WhenAnInputArrives,
            ProcessExecution::Continuous { .. } | ProcessExecution::Manual => {
                HowItRunsOnTheBeat::OffIt
            }
        };
        self.how_it_runs_on_the_beat
            .store(how_it_runs_on_the_beat as u8, Ordering::Release);
    }

    /// Note that this node will never run, its thread having ended before it
    /// set up, so it holds no step and runs on no tick of the beat.
    pub fn note_it_never_runs(&self) {
        self.finishes_every_step.store(false, Ordering::Release);
        self.how_it_runs_on_the_beat
            .store(HowItRunsOnTheBeat::OffIt as u8, Ordering::Release);
    }

    /// Note whether this reactive node follows the steps of the continuous
    /// nodes feeding it, so each step waits for it to finish, as it does for
    /// a continuous node.
    pub fn note_whether_it_follows_the_steps(&self, follows_the_steps: bool) {
        self.follows_the_steps
            .store(follows_the_steps, Ordering::Release);
    }

    /// Set the inbound links of this reactive node that come from nodes on
    /// the project's beat, which it follows; empty when none does, so it runs
    /// whenever an input arrives.
    pub fn set_beat_inbound_link_ids(&self, beat_inbound_link_ids: Arc<[String]>) {
        *self.beat_inbound_link_ids.lock() = Some(beat_inbound_link_ids);
    }

    /// The inbound links of this reactive node from nodes on the project's
    /// beat, as last set; `None` until set.
    pub fn beat_inbound_link_ids(&self) -> Option<Arc<[String]>> {
        self.beat_inbound_link_ids.lock().clone()
    }

    /// Note that this node paces itself on real time, so no step waits for it.
    pub fn note_it_stands_outside_the_step_barrier(&self) {
        self.stands_outside_the_step_barrier
            .store(true, Ordering::Release);
    }

    /// Whether this node paces itself on real time, outside the step barrier.
    pub fn stands_outside_the_step_barrier(&self) -> bool {
        self.stands_outside_the_step_barrier.load(Ordering::Acquire)
    }

    /// Note that this node runs its own callbacks (execution = manual) and
    /// stands inside the step barrier, so its project's clock never steps.
    pub fn note_it_paces_its_own_callbacks(&self) {
        self.paces_its_own_callbacks.store(true, Ordering::Release);
    }

    /// Whether this node runs its own callbacks inside the step barrier, so
    /// its project's clock never steps.
    pub fn paces_its_own_callbacks(&self) -> bool {
        self.paces_its_own_callbacks.load(Ordering::Acquire)
    }

    /// Note a callback started, until the returned guard drops; a step cannot
    /// close while it runs, and a panic out of it is noted as the node's end.
    pub fn callback_in_flight(&self) -> StepProgressCallbackInFlight<'_> {
        self.note_a_callback_started();
        StepProgressCallbackInFlight {
            step_progress: self,
        }
    }

    fn note_a_callback_started(&self) {
        self.callbacks_in_flight.fetch_add(1, Ordering::AcqRel);
    }

    fn note_a_callback_returned(&self) {
        let _ = self.callbacks_in_flight.try_update(
            Ordering::AcqRel,
            Ordering::Acquire,
            |callbacks_in_flight| Some(callbacks_in_flight.saturating_sub(1)),
        );
    }

    /// Set the depth this node waits at in each step among the project's nodes
    /// that run in each step, the continuous nodes and the reactive nodes
    /// following them: it runs in a step once the step's open wave reaches it.
    pub fn set_depth_in_each_step(&self, depth: u32) {
        self.depth_in_each_step.store(depth, Ordering::Release);
    }

    /// The depth this node waits at in each step; zero until one is set.
    pub fn depth_in_each_step(&self) -> u32 {
        self.depth_in_each_step.load(Ordering::Acquire)
    }

    /// Note this node finished step `step_index`.
    pub fn note_step_finished(&self, step_index: u64) {
        self.steps_finished
            .fetch_max(step_index.saturating_add(1), Ordering::AcqRel);
    }

    /// This node's entry as it stands now.
    pub fn reading(&self) -> StepProgressReadingOfOneNode {
        StepProgressReadingOfOneNode {
            finishes_every_step: self.finishes_every_step.load(Ordering::Acquire)
                || self.follows_the_steps.load(Ordering::Acquire),
            stands_outside_the_step_barrier: self.stands_outside_the_step_barrier(),
            steps_finished: self.steps_finished.load(Ordering::Acquire),
            callbacks_in_flight: self.callbacks_in_flight.load(Ordering::Acquire),
            panicked_mid_callback: self.panicked_mid_callback.load(Ordering::Acquire),
            waits_at_depth: self.depth_in_each_step(),
            how_it_runs_on_the_beat: HowItRunsOnTheBeat::from_its_byte(
                self.how_it_runs_on_the_beat.load(Ordering::Acquire),
            ),
        }
    }
}

/// One callback of a node's, counted in flight on its step-ledger entry for as
/// long as this lives.
#[must_use = "the callback counts in flight only while this guard lives"]
pub struct StepProgressCallbackInFlight<'a> {
    step_progress: &'a StepProgressOfOneNode,
}

impl Drop for StepProgressCallbackInFlight<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.step_progress
                .panicked_mid_callback
                .store(true, Ordering::Release);
        }
        self.step_progress.note_a_callback_returned();
    }
}

#[derive(Debug, Default, Clone)]
pub struct StepProgressOfOneNodeComponent(pub Arc<StepProgressOfOneNode>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_in_a_callback_holds_the_step_open() {
        let progress = StepProgressOfOneNode::default();
        let callback = progress.callback_in_flight();
        assert!(!progress.reading().lets_the_step_close(0));
        drop(callback);
        assert!(progress.reading().lets_the_step_close(0));
        assert!(!progress.reading().panicked_mid_callback);
    }

    #[test]
    fn a_callback_that_panics_is_noted_as_the_nodes_end() {
        let progress = StepProgressOfOneNode::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _callback = progress.callback_in_flight();
            panic!("a callback panicked");
        }));
        assert!(panicked.is_err());
        assert!(progress.reading().panicked_mid_callback);
        assert_eq!(progress.reading().callbacks_in_flight, 0);
    }

    #[test]
    fn a_helper_placed_node_holds_the_step_open_while_its_helper_is_in_a_callback() {
        let progress = StepProgressOfOneNode::default();
        progress.note_it_finishes_every_step();
        let in_a_callback = progress.reading().with_what_its_helper_process_wrote(
            HelperProcessStepProgressBoardEntry {
                steps_finished: 3,
                callbacks_in_flight: 1,
                waits_at_depth: 0,
                follows_the_steps: 0,
            },
        );
        assert!(!in_a_callback.lets_the_step_close(2));
        let returned = progress.reading().with_what_its_helper_process_wrote(
            HelperProcessStepProgressBoardEntry {
                steps_finished: 3,
                callbacks_in_flight: 0,
                waits_at_depth: 0,
                follows_the_steps: 0,
            },
        );
        assert!(returned.lets_the_step_close(2));
        assert!(!returned.lets_the_step_close(3));
    }

    #[test]
    fn a_node_that_will_never_run_holds_no_step_and_runs_on_no_tick() {
        let progress = StepProgressOfOneNode::default();
        progress.note_it_finishes_every_step();
        progress.note_how_it_runs(&ProcessExecution::Continuous { interval_ms: 0 });
        assert!(!progress.reading().lets_the_step_close(0));
        assert!(progress.reading().runs_on_the_projects_beat());

        progress.note_it_never_runs();
        assert!(progress.reading().lets_the_step_close(0));
        assert_eq!(
            progress.reading().how_it_runs_on_the_beat,
            HowItRunsOnTheBeat::OffIt
        );
    }

    #[test]
    fn a_node_paced_by_real_time_never_holds_a_step_open() {
        let progress = StepProgressOfOneNode::default();
        progress.note_it_stands_outside_the_step_barrier();
        let _callback = progress.callback_in_flight();
        assert!(progress.reading().lets_the_step_close(0));
    }

    #[test]
    fn a_node_that_finishes_every_step_holds_each_open_until_it_finished_it() {
        let progress = StepProgressOfOneNode::default();
        progress.note_it_finishes_every_step();
        assert!(!progress.reading().lets_the_step_close(0));
        progress.note_step_finished(0);
        assert!(progress.reading().lets_the_step_close(0));
        assert!(!progress.reading().lets_the_step_close(1));
        progress.note_step_finished(1);
        progress.note_step_finished(0);
        assert_eq!(progress.reading().steps_finished, 2);
    }

    /// A reactive node run in a helper process finishes no step on its host;
    /// while its helper writes that it follows the steps, each step waits for
    /// the helper to finish it.
    ///
    /// Fail-without-fix: a reading that takes only the host's word lets every
    /// step close while the helper's follower has not run in it.
    #[test]
    fn a_helper_whose_node_follows_the_steps_holds_each_step_until_it_finished_it() {
        let progress = StepProgressOfOneNode::default();
        progress.note_how_it_runs(&ProcessExecution::Reactive);
        let written_by_its_helper = |follows_the_steps: u32| {
            progress.reading().with_what_its_helper_process_wrote(
                HelperProcessStepProgressBoardEntry {
                    steps_finished: 3,
                    callbacks_in_flight: 0,
                    waits_at_depth: 1,
                    follows_the_steps,
                },
            )
        };

        let following = written_by_its_helper(1);
        assert!(following.finishes_every_step);
        assert!(following.lets_the_step_close(2));
        assert!(!following.lets_the_step_close(3));
        assert!(written_by_its_helper(0).lets_the_step_close(3));
    }

    /// On any clock, a continuous node on an interval of its own keeps its own
    /// timing, so it is no node on the beat a reactive node follows; one that
    /// declares no interval is, unless it stands outside the barrier.
    #[test]
    fn only_a_continuous_node_with_no_interval_inside_the_barrier_runs_on_the_beat() {
        let how_it_runs = |execution: ProcessExecution, stands_outside: bool| {
            let progress = StepProgressOfOneNode::default();
            if stands_outside {
                progress.note_it_stands_outside_the_step_barrier();
            }
            progress.note_how_it_runs(&execution);
            let reading = progress.reading();
            (
                reading.runs_on_the_projects_beat(),
                reading.runs_when_an_input_arrives(),
            )
        };

        assert_eq!(
            how_it_runs(ProcessExecution::Continuous { interval_ms: 0 }, false),
            (true, false)
        );
        assert_eq!(
            how_it_runs(ProcessExecution::Continuous { interval_ms: 33 }, false),
            (false, false)
        );
        assert_eq!(
            how_it_runs(ProcessExecution::Continuous { interval_ms: 0 }, true),
            (false, false)
        );
        assert_eq!(
            how_it_runs(ProcessExecution::Reactive, false),
            (false, true)
        );
        assert_eq!(how_it_runs(ProcessExecution::Manual, false), (false, false));
    }
}
