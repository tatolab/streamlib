// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How far the CPU runs ahead of the GPU in one project: each node may have
//! at most as many frames with graphics work submitted and not yet completed
//! as the project names in [`GraphicsFramesInFlight`].
//!
//! A frame is one call of a node's per-frame function: every batch of graphics
//! draws the call submits belongs to it, and it is in flight until the latest
//! of them completes or has its writes seen complete. A frame whose writes are
//! seen complete no longer counts against the budget and stays tracked until
//! its queue value lands, so every read of the budget still takes it for a
//! hung GPU twice the bound after its submit. The project's step coordinator
//! reads it whatever its clock, so a node that submits nothing more is failed
//! for a frame that hangs. A batch that names no frame,
//! drawn outside one, is not counted. A frame past the budget is dropped while
//! the project's clock runs on its own; while it runs behind the step barrier
//! none is, and the step coordinator holds the next step open while any node
//! is at its budget.
//!
//! A tick the project's compile point compiled is skipped whole instead: its
//! members submit together, so either every one of them runs or none does, and
//! no consumer reads one node's new frame beside another's old one. The same
//! budget holds: a tick is skipped while that many earlier ones still run.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::GpuContext;
use super::whether_a_batch_completed::BatchCompletionRead;
use crate::core::Result;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, a_value_signaled_is_reached,
};
use crate::core::context::{ProjectClock, TickOfTheBeatAtOneDepth, WhetherATickOfTheBeatRuns};
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use streamlib_runtime_client_contract::local_api_wire_contract::GraphicsFramesInFlight;

/// The most frames in flight any project may give each node, which what is
/// sized before a project names its own is sized for.
pub(crate) const MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT: usize =
    GraphicsFramesInFlight::MOST as usize;

/// How often a wait for room under the budget reads the frame it waits for
/// again: one not submitted yet has nothing to wait on, and one whose writes
/// are seen complete makes room before its queue value lands.
const A_FRAME_IS_READ_AGAIN_EVERY: Duration = Duration::from_millis(1);

/// One project's budget of graphics frames in flight, and every node's frames
/// counted against it.
pub(crate) struct GraphicsFramesInFlightBudgetOfOneProject {
    frames_each_node_may_have_in_flight: AtomicUsize,
    /// The clock the project runs on, once it has started: a frame past the
    /// budget is dropped only while it runs on its own.
    project_clock: OnceLock<Arc<ProjectClock>>,
    nodes: Mutex<Vec<Weak<GraphicsFramesInFlightOfOneNode>>>,
    /// The ticks of the beat the members at each depth run, counted as the
    /// frames of a node are, each by its number, unique among the project's
    /// ticks.
    ticks_of_the_beat_at_each_depth: Mutex<BTreeMap<u32, Arc<GraphicsFramesInFlightOfOneNode>>>,
    /// Held from reading the ticks still running until a tick that runs is
    /// counted among them, so two ticks deciding at once never both take the
    /// last place.
    a_tick_is_deciding: Mutex<()>,
    frames_dropped: AtomicUsize,
    ticks_skipped: AtomicUsize,
}

/// Whether the budget may drop a frame past it, or it goes with a tick of the
/// beat already admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AFramePastTheBudget {
    IsDropped,
    GoesWithItsTickOfTheBeat,
}

/// Whether a node's frame may submit its graphics work.
pub(crate) enum GraphicsFrameAdmission {
    /// It may: the frame is counted from now on, through `reservation`.
    Admitted(GraphicsFrameReservation),
    /// Dropped: the node, or for a tick of the beat its members at one depth,
    /// already had `frames_in_flight` frames on the GPU.
    DroppedAtTheFramesInFlightBudget { frames_in_flight: usize },
}

/// One frame of a node with graphics work admitted, and the latest of its
/// submissions once it has one.
struct GraphicsFrameInFlight {
    frame_number: u64,
    /// How many reservations of the frame are still held: batches of it, or
    /// for a tick of the beat members of it, that may yet submit.
    reservations_held: usize,
    latest_submission: Option<GraphicsFrameSubmission>,
    /// Whether the last read of its latest submission found its writes seen
    /// complete and its queue value landing: the frame no longer counts
    /// against the budget, and is read again until its queue value lands.
    its_writes_are_seen_complete: bool,
}

impl GraphicsFrameInFlight {
    /// Whether the frame counts against its node's budget: it is still
    /// running on the GPU, or a batch of it is admitted and not yet submitted.
    fn counts_against_the_budget(&self) -> bool {
        self.reservations_held > 0 || !self.its_writes_are_seen_complete
    }
}

/// A frame's latest queue submission, when it was submitted, and the value it
/// signals on the completion timeline of each surface it writes.
struct GraphicsFrameSubmission {
    submission: GpuQueueSubmissionsSnapshot,
    submitted_at: Instant,
    completions_signaled: Vec<SurfaceCompletionSignaled>,
}

impl GraphicsFrameSubmission {
    /// The later of the two, both of one frame, whichever was noted first.
    /// Members of one tick that went to the queue in one submission each note
    /// it, with the surfaces each writes.
    fn or_the_later(mut self, noted_before: Self) -> Self {
        let covering_both = self.submission.covering_both(&noted_before.submission);
        if self.submission == noted_before.submission {
            self.completions_signaled
                .extend(noted_before.completions_signaled);
            self
        } else if covering_both == noted_before.submission {
            noted_before
        } else {
            self.submission = covering_both;
            self
        }
    }
}

/// A frame that holds its node at its budget until it completes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameHoldingANodeAtItsBudget {
    /// Its latest submission; `None` for a frame admitted and not submitted yet.
    pub(crate) submission: Option<GpuQueueSubmissionsSnapshot>,
}

/// Fails a node for the reason named; the first reason a node is failed for is the one kept.
pub(crate) type TellTheNodeItFailed = Box<dyn Fn(String) + Send + Sync>;

/// One node's frames with graphics work admitted and whose queue value has
/// not been read reached.
pub(crate) struct GraphicsFramesInFlightOfOneNode {
    frames: Mutex<VecDeque<GraphicsFrameInFlight>>,
    whose_frames: WhoseGraphicsFrames,
    tell_the_node_it_failed: TellTheNodeItFailed,
}

/// Whose frames are counted, which a refusal names them by.
#[derive(Debug, Clone, Copy)]
enum WhoseGraphicsFrames {
    OneNodes,
    /// Every member's of a tick of the beat, at one depth, each numbered by
    /// its tick.
    TheMembersOfEachTick,
}

impl WhoseGraphicsFrames {
    fn name_of_the_graphics_work_of(self, frame_number: u64) -> String {
        match self {
            Self::OneNodes => format!("the graphics work of frame {frame_number} of a node"),
            Self::TheMembersOfEachTick => format!(
                "the graphics work of the project's tick {frame_number}, submitted by this node or \
                 another"
            ),
        }
    }
}

/// A frame admitted, counted until its submissions complete. A frame whose
/// last reservation is let go of with no submission noted is no longer
/// counted: nothing of it reached the GPU.
pub(crate) struct GraphicsFrameReservation {
    node: Arc<GraphicsFramesInFlightOfOneNode>,
    frame_number: u64,
}

impl GraphicsFrameReservation {
    /// Note `submission`, signaling `completions_signaled` on the surfaces it
    /// writes, as the latest of the frame's.
    pub(crate) fn note_the_submission(
        self,
        submission: GpuQueueSubmissionsSnapshot,
        completions_signaled: Vec<SurfaceCompletionSignaled>,
    ) {
        self.node.note_a_submission_of(
            self.frame_number,
            GraphicsFrameSubmission {
                submission,
                submitted_at: Instant::now(),
                completions_signaled,
            },
        );
    }
}

impl Drop for GraphicsFrameReservation {
    fn drop(&mut self) {
        self.node.frames.lock().retain_mut(|frame| {
            if frame.frame_number != self.frame_number {
                return true;
            }
            frame.reservations_held -= 1;
            frame.reservations_held > 0 || frame.latest_submission.is_some()
        });
    }
}

impl GraphicsFramesInFlightOfOneNode {
    /// How many of the node's frames are still running on the GPU, reading
    /// every frame the node has submitted as
    /// [`GpuContext::whether_a_batch_completed`] reads it; never blocks. A
    /// frame whose latest submission completed is let go of; one whose writes
    /// are seen complete is not counted and is kept until its queue value
    /// lands. A frame admitted and not yet submitted counts as running.
    /// Refused by name when a read fails, or when a frame is taken for a hung
    /// GPU; the frames are kept either way.
    pub(crate) fn frames_still_running(&self, gpu: &GpuContext) -> Result<usize> {
        let mut frames = self.frames.lock();
        self.let_go_of_the_completed(&mut frames, gpu)?;
        Ok(Self::frames_counted_against_the_budget(&frames))
    }

    /// [`Self::frames_still_running`], the frame `frame_number` left out.
    fn frames_still_running_beside(&self, frame_number: u64, gpu: &GpuContext) -> Result<usize> {
        let mut frames = self.frames.lock();
        self.let_go_of_the_completed(&mut frames, gpu)?;
        Ok(frames
            .iter()
            .filter(|frame| frame.frame_number != frame_number && frame.counts_against_the_budget())
            .count())
    }

    /// The oldest of the node's frames still running, where `budget` of them
    /// or more are; `None` while the node is under it. Read as
    /// [`Self::frames_still_running`] reads them, counted and picked at once.
    fn its_oldest_frame_holding_it_at(
        &self,
        budget: usize,
        gpu: &GpuContext,
    ) -> Result<Option<FrameHoldingANodeAtItsBudget>> {
        let mut frames = self.frames.lock();
        self.let_go_of_the_completed(&mut frames, gpu)?;
        if Self::frames_counted_against_the_budget(&frames) < budget {
            return Ok(None);
        }
        Ok(frames
            .iter()
            .find(|frame| frame.counts_against_the_budget())
            .map(|frame| FrameHoldingANodeAtItsBudget {
                submission: frame
                    .latest_submission
                    .as_ref()
                    .map(|submitted| submitted.submission),
            }))
    }

    /// How many of the node's frames are tracked, those whose writes are seen
    /// complete and whose queue value is landing among them, as last read.
    #[cfg(test)]
    pub(crate) fn frames_tracked(&self) -> usize {
        self.frames.lock().len()
    }

    fn frames_counted_against_the_budget(frames: &VecDeque<GraphicsFrameInFlight>) -> usize {
        frames
            .iter()
            .filter(|frame| frame.counts_against_the_budget())
            .count()
    }

    fn let_go_of_the_completed(
        &self,
        frames: &mut VecDeque<GraphicsFrameInFlight>,
        gpu: &GpuContext,
    ) -> Result<()> {
        let mut refusal = None;
        frames.retain_mut(|frame| {
            let Some(submitted) = &frame.latest_submission else {
                return true;
            };
            if refusal.is_some() {
                return true;
            }
            match gpu.whether_a_batch_completed(
                &submitted.submission,
                submitted.submitted_at,
                || a_value_signaled_is_reached(&submitted.completions_signaled),
                || {
                    self.whose_frames
                        .name_of_the_graphics_work_of(frame.frame_number)
                },
            ) {
                Ok(BatchCompletionRead::Completed) => {
                    frame.latest_submission = None;
                    frame.reservations_held > 0
                }
                // A frame holds nothing the GPU reads, so one whose writes are
                // seen complete frees its place in the budget while its queue
                // value lands, and is read again until it does.
                Ok(BatchCompletionRead::WritesSeenItsQueueValueLanding) => {
                    frame.its_writes_are_seen_complete = true;
                    true
                }
                Ok(BatchCompletionRead::StillRunning) => {
                    frame.its_writes_are_seen_complete = false;
                    true
                }
                Err(refused) => {
                    refusal = Some(refused);
                    true
                }
            }
        });
        refusal.map_or(Ok(()), Err)
    }

    fn note_a_submission_of(&self, frame_number: u64, submitted: GraphicsFrameSubmission) {
        let mut frames = self.frames.lock();
        // Tracked for as long as the reservation noting it is held.
        if let Some(frame) = frames
            .iter_mut()
            .find(|frame| frame.frame_number == frame_number)
        {
            frame.latest_submission = Some(match frame.latest_submission.take() {
                Some(noted_before) => submitted.or_the_later(noted_before),
                None => submitted,
            });
            frame.its_writes_are_seen_complete = false;
        }
    }
}

impl GraphicsFramesInFlightBudgetOfOneProject {
    /// [`GraphicsFramesInFlight::DEFAULT`] for each node until
    /// [`Self::let_each_node_have_in_flight`], dropping frames past it until
    /// [`Self::follow_the_project_clock`].
    pub(crate) fn with_the_default_budget() -> Self {
        Self {
            frames_each_node_may_have_in_flight: AtomicUsize::new(
                GraphicsFramesInFlight::DEFAULT.frames() as usize,
            ),
            project_clock: OnceLock::new(),
            nodes: Mutex::default(),
            ticks_of_the_beat_at_each_depth: Mutex::default(),
            a_tick_is_deciding: Mutex::default(),
            frames_dropped: AtomicUsize::new(0),
            ticks_skipped: AtomicUsize::new(0),
        }
    }

    /// Drop a frame past the budget only while `project_clock` runs on its
    /// own, not behind the step barrier; the first clock followed is kept.
    pub(crate) fn follow_the_project_clock(&self, project_clock: Arc<ProjectClock>) {
        let _ = self.project_clock.set(project_clock);
    }

    /// Hold each node of the project to `frames` in flight from now on.
    pub(crate) fn let_each_node_have_in_flight(&self, frames: GraphicsFramesInFlight) {
        self.frames_each_node_may_have_in_flight
            .store(frames.frames() as usize, Ordering::Relaxed);
    }

    /// The frames each node may have in flight.
    pub(crate) fn frames_each_node_may_have_in_flight(&self) -> usize {
        self.frames_each_node_may_have_in_flight
            .load(Ordering::Relaxed)
    }

    /// Wait until `node` may have another frame admitted, up to `longest_wait`:
    /// until fewer of its frames than the budget still run, `None` where none
    /// was admitted yet, and where its
    /// latest was a member of a tick of the beat at `depth_in_its_tick`, fewer
    /// ticks at that depth and deeper. A node that waits here before it
    /// prepares a frame prepares none to have it dropped. Returns at once while
    /// the project runs behind the step barrier, which drops none, and in a
    /// project naming one frame in flight, where a frame has to be prepared
    /// while the one before runs for the GPU to go from one to the next.
    /// Refused as [`GraphicsFramesInFlightOfOneNode::frames_still_running`]
    /// refuses.
    pub(crate) fn wait_until_another_frame_may_run(
        &self,
        gpu: &GpuContext,
        node: Option<&Arc<GraphicsFramesInFlightOfOneNode>>,
        depth_in_its_tick: Option<u32>,
        longest_wait: Duration,
    ) -> Result<()> {
        let waiting_since = Instant::now();
        let counted: Vec<_> = node
            .cloned()
            .into_iter()
            .chain(depth_in_its_tick.into_iter().flat_map(|depth| {
                self.ticks_of_the_beat_at_each_depth
                    .lock()
                    .range(depth..)
                    .map(|(_, ticks)| Arc::clone(ticks))
                    .collect::<Vec<_>>()
            }))
            .collect();
        loop {
            let budget = self.frames_each_node_may_have_in_flight();
            if budget < 2 || self.holds_the_next_step_rather_than_drop() {
                return Ok(());
            }
            let mut holding = None;
            for frames in &counted {
                holding = frames.its_oldest_frame_holding_it_at(budget, gpu)?;
                if holding.is_some() {
                    break;
                }
            }
            let left = longest_wait.saturating_sub(waiting_since.elapsed());
            let Some(frame) = holding.filter(|_| !left.is_zero()) else {
                return Ok(());
            };
            let wait = left.min(A_FRAME_IS_READ_AGAIN_EVERY);
            match frame.submission {
                Some(submission) => {
                    gpu.device()
                        .wait_for_every_queue_submission_in_snapshot(&submission, wait)?;
                }
                // Its tick goes to the queue once the others of it are in.
                None => std::thread::sleep(wait),
            }
        }
    }

    /// A node's frames, counted against this budget from now on; the node is
    /// failed through `tell_the_node_it_failed` for one that hangs.
    pub(crate) fn count_the_frames_of_a_new_node(
        &self,
        tell_the_node_it_failed: TellTheNodeItFailed,
    ) -> Arc<GraphicsFramesInFlightOfOneNode> {
        let node = Arc::new(GraphicsFramesInFlightOfOneNode {
            frames: Mutex::default(),
            whose_frames: WhoseGraphicsFrames::OneNodes,
            tell_the_node_it_failed,
        });
        let mut nodes = self.nodes.lock();
        nodes.retain(|counted| counted.strong_count() > 0);
        nodes.push(Arc::downgrade(&node));
        node
    }

    /// Whether `node`'s frame `frame_number` may submit its graphics work,
    /// decided and reserved under the node's one lock: a frame already tracked
    /// always may, and a new one may while the node has fewer frames than the
    /// budget still running, while the project's clock runs behind the step
    /// barrier, or where `past_the_budget` has it go with its tick. Read
    /// without blocking. A dropped frame is counted;
    /// refused as [`GraphicsFramesInFlightOfOneNode::frames_still_running`]
    /// refuses.
    pub(crate) fn admit(
        &self,
        gpu: &GpuContext,
        node: &Arc<GraphicsFramesInFlightOfOneNode>,
        frame_number: u64,
        past_the_budget: AFramePastTheBudget,
    ) -> Result<GraphicsFrameAdmission> {
        let mut frames = node.frames.lock();
        node.let_go_of_the_completed(&mut frames, gpu)?;
        let already_counted = frames
            .iter()
            .position(|frame| frame.frame_number == frame_number);
        let frames_in_flight =
            GraphicsFramesInFlightOfOneNode::frames_counted_against_the_budget(&frames);
        if already_counted.is_none()
            && past_the_budget == AFramePastTheBudget::IsDropped
            && frames_in_flight >= self.frames_each_node_may_have_in_flight()
            && !self.holds_the_next_step_rather_than_drop()
        {
            self.frames_dropped.fetch_add(1, Ordering::Relaxed);
            return Ok(GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget {
                frames_in_flight,
            });
        }
        match already_counted {
            Some(place) => frames[place].reservations_held += 1,
            None => frames.push_back(GraphicsFrameInFlight {
                frame_number,
                reservations_held: 1,
                latest_submission: None,
                its_writes_are_seen_complete: false,
            }),
        }
        Ok(GraphicsFrameAdmission::Admitted(GraphicsFrameReservation {
            node: Arc::clone(node),
            frame_number,
        }))
    }

    /// Whether a member's frame of `tick` may submit, which every member of
    /// the tick is answered alike: the tick is skipped where the members at its
    /// depth, or any deeper, still have the budget's count of earlier ticks
    /// running. Deeper ones are read too, so a tick is skipped from its roots
    /// on rather than half way down; what they run of `tick` itself holds
    /// nothing back, whichever depth asks first. None is skipped behind the
    /// step barrier.
    /// A member whose frame `was_begun`, an earlier batch of it submitted, goes
    /// on with it whatever the tick is answered, and has the tick answered as
    /// any other member would, so it never draws a part of a frame and brings
    /// no other member past the budget.
    /// A tick that runs is counted among those running as it is decided.
    /// A tick is counted skipped once, with the first member's frame of it
    /// dropped, and each such frame as one dropped. Read without blocking, refused as
    /// [`GraphicsFramesInFlightOfOneNode::frames_still_running`] refuses.
    pub(crate) fn admit_a_member_of(
        &self,
        gpu: &GpuContext,
        tick: &TickOfTheBeatAtOneDepth,
        was_begun: bool,
    ) -> Result<GraphicsFrameAdmission> {
        let ticks_from_its_depth_down: Vec<_> = {
            let mut at_each_depth = self.ticks_of_the_beat_at_each_depth.lock();
            at_each_depth.entry(tick.depth).or_insert_with(|| {
                Arc::new(GraphicsFramesInFlightOfOneNode {
                    frames: Mutex::default(),
                    whose_frames: WhoseGraphicsFrames::TheMembersOfEachTick,
                    // Each member's own frames fail it.
                    tell_the_node_it_failed: Box::new(|_| {}),
                })
            });
            at_each_depth
                .range(tick.depth..)
                .map(|(_, ticks)| Arc::clone(ticks))
                .collect()
        };
        let most_still_running = || {
            ticks_from_its_depth_down.iter().try_fold(0, |most, ticks| {
                Ok::<_, crate::core::Error>(
                    ticks
                        .frames_still_running_beside(tick.number, gpu)?
                        .max(most),
                )
            })
        };
        let admitted_with_its_tick = || {
            self.admit(
                gpu,
                &ticks_from_its_depth_down[0],
                tick.number,
                AFramePastTheBudget::GoesWithItsTickOfTheBeat,
            )
        };
        let mut admitted_as_the_tick_was_decided = None;
        let whether_it_runs = tick.whether_it_runs(|| {
            let _deciding = self.a_tick_is_deciding.lock();
            let earlier_ticks_running = if self.holds_the_next_step_rather_than_drop() {
                0
            } else {
                most_still_running()?
            };
            if earlier_ticks_running < self.frames_each_node_may_have_in_flight() {
                admitted_as_the_tick_was_decided = Some(admitted_with_its_tick()?);
                return Ok(WhetherATickOfTheBeatRuns::Runs);
            }
            Ok::<_, crate::core::Error>(WhetherATickOfTheBeatRuns::IsSkipped {
                earlier_ticks_running,
            })
        })?;
        if let Some(admitted) = admitted_as_the_tick_was_decided {
            return Ok(admitted);
        }
        if let WhetherATickOfTheBeatRuns::IsSkipped {
            earlier_ticks_running,
        } = whether_it_runs
            && !was_begun
        {
            if tick.note_a_frame_of_it_dropped() {
                self.ticks_skipped.fetch_add(1, Ordering::Relaxed);
            }
            self.frames_dropped.fetch_add(1, Ordering::Relaxed);
            return Ok(GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget {
                frames_in_flight: earlier_ticks_running,
            });
        }
        admitted_with_its_tick()
    }

    /// Whether the project's clock runs behind the step barrier now, so a
    /// frame past the budget is submitted and the next step held instead.
    pub(crate) fn holds_the_next_step_rather_than_drop(&self) -> bool {
        self.project_clock
            .get()
            .is_some_and(|project_clock| project_clock.runs_behind_the_step_barrier())
    }

    /// A frame of a node that has its budget of frames still running, which has
    /// to complete before the node is under it; `None` while no node of the
    /// project is at its budget. Read without blocking, refused as
    /// [`GraphicsFramesInFlightOfOneNode::frames_still_running`] refuses.
    /// Every node's frames are read, so a frame whose writes are seen complete
    /// is taken for a hung GPU here, twice the bound after its submit, with no
    /// further batch of its node.
    pub(crate) fn a_frame_holding_a_node_at_its_budget(
        &self,
        gpu: &GpuContext,
    ) -> Result<Option<FrameHoldingANodeAtItsBudget>> {
        let mut holding_a_node_at_its_budget = None;
        for node in self.nodes_counted() {
            let holding_this_node = node
                .its_oldest_frame_holding_it_at(self.frames_each_node_may_have_in_flight(), gpu)?;
            holding_a_node_at_its_budget = holding_a_node_at_its_budget.or(holding_this_node);
        }
        Ok(holding_a_node_at_its_budget)
    }

    /// Read every node's frames without blocking, and fail each node with one
    /// taken for a hung GPU, or whose read fails, naming the frame, with no
    /// further batch of the node.
    pub(crate) fn fail_each_node_with_a_frame_taken_for_hung(&self, gpu: &GpuContext) {
        for node in self.nodes_counted() {
            if let Err(gpu_failure) = node.frames_still_running(gpu) {
                (node.tell_the_node_it_failed)(gpu_failure.to_string());
            }
        }
    }

    fn nodes_counted(&self) -> Vec<Arc<GraphicsFramesInFlightOfOneNode>> {
        self.nodes.lock().iter().filter_map(Weak::upgrade).collect()
    }

    /// How many ticks of the beat the project has skipped.
    pub(crate) fn ticks_skipped(&self) -> usize {
        self.ticks_skipped.load(Ordering::Relaxed)
    }

    /// The most ticks of the beat the members at any one depth have running.
    #[cfg(test)]
    pub(crate) fn most_ticks_of_the_beat_running(&self, gpu: &GpuContext) -> Result<usize> {
        let at_each_depth: Vec<_> = self
            .ticks_of_the_beat_at_each_depth
            .lock()
            .values()
            .map(Arc::clone)
            .collect();
        at_each_depth.iter().try_fold(0, |most, ticks| {
            Ok(ticks.frames_still_running(gpu)?.max(most))
        })
    }

    /// How many frames past the budget the project has dropped, those of the
    /// ticks it skipped among them.
    pub(crate) fn frames_dropped(&self) -> usize {
        self.frames_dropped.load(Ordering::Relaxed)
    }
}
