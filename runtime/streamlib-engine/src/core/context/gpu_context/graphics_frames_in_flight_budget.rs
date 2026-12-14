// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How far the CPU runs ahead of the GPU in one project: each node may have
//! at most [`GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT`] frames with
//! graphics work submitted and not yet completed.
//!
//! A frame is one call of a node's per-frame function: every batch of graphics
//! draws the call submits belongs to it, and it is in flight until the latest
//! of them completes. A batch that names no frame, drawn outside one, is not
//! counted. A frame past the budget is dropped while the project's clock runs
//! on its own; while it runs behind the step barrier none is, and the step
//! coordinator holds the next step open while any node is at its budget.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::core::context::ProjectClock;
use crate::core::rhi::{GpuDevice, GpuQueueSubmissionsSnapshot};
use crate::core::{Error, Result};

/// The frames each node of a project may have in flight on the GPU.
pub(crate) const GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT: usize = 2;

/// One project's budget of graphics frames in flight, and every node's frames
/// counted against it.
pub(crate) struct GraphicsFramesInFlightBudgetOfOneProject {
    frames_each_node_may_have_in_flight: usize,
    /// The clock the project runs on, once it has started: a frame past the
    /// budget is dropped only while it runs on its own.
    project_clock: OnceLock<Arc<ProjectClock>>,
    nodes: Mutex<Vec<Weak<GraphicsFramesInFlightOfOneNode>>>,
    frames_dropped: AtomicUsize,
}

/// Whether a node's frame may submit its graphics work.
pub(crate) enum GraphicsFrameAdmission {
    /// It may: the frame is counted from now on, through `reservation`.
    Admitted(GraphicsFrameReservation),
    /// Dropped: the node already had `frames_in_flight` frames on the GPU.
    DroppedAtTheFramesInFlightBudget { frames_in_flight: usize },
}

/// One frame of a node with graphics work admitted, the latest of its
/// submissions once it has one, and when that was submitted.
struct GraphicsFrameInFlight {
    frame_number: u64,
    latest_submission: Option<(GpuQueueSubmissionsSnapshot, Instant)>,
}

/// One node's frames with graphics work admitted and not known to have
/// completed.
#[derive(Default)]
pub(crate) struct GraphicsFramesInFlightOfOneNode {
    frames: Mutex<VecDeque<GraphicsFrameInFlight>>,
}

/// A frame admitted, counted until its submissions complete. Let go of
/// without a submission noted, a frame it was the first to admit is no longer
/// counted: nothing of it reached the GPU.
pub(crate) struct GraphicsFrameReservation {
    node: Arc<GraphicsFramesInFlightOfOneNode>,
    frame_number: u64,
    admitted_the_frame: bool,
    submitted: bool,
}

impl GraphicsFrameReservation {
    /// Note `submission` as the latest of the frame's.
    pub(crate) fn note_the_submission(mut self, submission: GpuQueueSubmissionsSnapshot) {
        self.node
            .note_a_submission_of(self.frame_number, submission);
        self.submitted = true;
    }
}

impl Drop for GraphicsFrameReservation {
    fn drop(&mut self) {
        if self.admitted_the_frame && !self.submitted {
            self.node.frames.lock().retain(|frame| {
                frame.frame_number != self.frame_number || frame.latest_submission.is_some()
            });
        }
    }
}

impl GraphicsFramesInFlightOfOneNode {
    /// How many of the node's frames are still running on the GPU, letting go
    /// of those that completed; read without blocking. A frame admitted and
    /// not yet submitted counts as running. Refused by name when a read
    /// fails, or when a submission still runs `longest_a_wait` after its
    /// submit, which is taken for a hung GPU; the frames are kept either way.
    pub(crate) fn frames_still_running(
        &self,
        device: &GpuDevice,
        longest_a_wait: Duration,
    ) -> Result<usize> {
        let mut frames = self.frames.lock();
        Self::let_go_of_the_completed(&mut frames, device, longest_a_wait)?;
        Ok(frames.len())
    }

    fn let_go_of_the_completed(
        frames: &mut VecDeque<GraphicsFrameInFlight>,
        device: &GpuDevice,
        longest_a_wait: Duration,
    ) -> Result<()> {
        let mut refusal = None;
        frames.retain(|frame| {
            let Some((submission, submitted_at)) = &frame.latest_submission else {
                return true;
            };
            if refusal.is_some() {
                return true;
            }
            match device.every_queue_submission_in_snapshot_has_completed(submission) {
                Ok(true) => false,
                Ok(false) if submitted_at.elapsed() >= longest_a_wait => {
                    refusal = Some(Error::GpuError(format!(
                        "frame {} of a node had graphics work not completed {longest_a_wait:?} \
                         after its submit; the GPU is taken for hung",
                        frame.frame_number
                    )));
                    true
                }
                Ok(false) => true,
                Err(read_failure) => {
                    refusal = Some(Error::GpuError(format!(
                        "reading whether frame {} of a node completed on the GPU failed: \
                         {read_failure}",
                        frame.frame_number
                    )));
                    true
                }
            }
        });
        refusal.map_or(Ok(()), Err)
    }

    fn note_a_submission_of(&self, frame_number: u64, submission: GpuQueueSubmissionsSnapshot) {
        let mut frames = self.frames.lock();
        let submitted = Some((submission, Instant::now()));
        match frames
            .iter_mut()
            .find(|frame| frame.frame_number == frame_number)
        {
            Some(frame) => frame.latest_submission = submitted,
            None => frames.push_back(GraphicsFrameInFlight {
                frame_number,
                latest_submission: submitted,
            }),
        }
    }
}

impl GraphicsFramesInFlightBudgetOfOneProject {
    /// [`GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT`] for each node,
    /// dropping frames past it until [`Self::follow_the_project_clock`].
    pub(crate) fn with_the_default_budget() -> Self {
        Self {
            frames_each_node_may_have_in_flight: GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT,
            project_clock: OnceLock::new(),
            nodes: Mutex::default(),
            frames_dropped: AtomicUsize::new(0),
        }
    }

    /// Drop a frame past the budget only while `project_clock` runs on its
    /// own, not behind the step barrier; the first clock followed is kept.
    pub(crate) fn follow_the_project_clock(&self, project_clock: Arc<ProjectClock>) {
        let _ = self.project_clock.set(project_clock);
    }

    /// The frames each node may have in flight.
    #[cfg(test)]
    pub(crate) fn frames_each_node_may_have_in_flight(&self) -> usize {
        self.frames_each_node_may_have_in_flight
    }

    /// A node's frames, counted against this budget from now on.
    pub(crate) fn count_the_frames_of_a_new_node(&self) -> Arc<GraphicsFramesInFlightOfOneNode> {
        let node = Arc::new(GraphicsFramesInFlightOfOneNode::default());
        let mut nodes = self.nodes.lock();
        nodes.retain(|counted| counted.strong_count() > 0);
        nodes.push(Arc::downgrade(&node));
        node
    }

    /// Whether `node`'s frame `frame_number` may submit its graphics work,
    /// decided and reserved under the node's one lock: a frame already counted
    /// always may, and a new one may while the node has fewer frames than the
    /// budget still running, or while the project's clock runs behind the
    /// step barrier. Read without blocking. A dropped frame is counted;
    /// refused as [`GraphicsFramesInFlightOfOneNode::frames_still_running`]
    /// refuses.
    pub(crate) fn admit(
        &self,
        device: &GpuDevice,
        node: &Arc<GraphicsFramesInFlightOfOneNode>,
        frame_number: u64,
        longest_a_wait: Duration,
    ) -> Result<GraphicsFrameAdmission> {
        let mut frames = node.frames.lock();
        GraphicsFramesInFlightOfOneNode::let_go_of_the_completed(
            &mut frames,
            device,
            longest_a_wait,
        )?;
        let already_counted = frames
            .iter()
            .any(|frame| frame.frame_number == frame_number);
        let frames_in_flight = frames.len();
        if !already_counted
            && frames_in_flight >= self.frames_each_node_may_have_in_flight
            && !self.holds_the_next_step_rather_than_drop()
        {
            self.frames_dropped.fetch_add(1, Ordering::Relaxed);
            return Ok(GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget {
                frames_in_flight,
            });
        }
        if !already_counted {
            frames.push_back(GraphicsFrameInFlight {
                frame_number,
                latest_submission: None,
            });
        }
        Ok(GraphicsFrameAdmission::Admitted(GraphicsFrameReservation {
            node: Arc::clone(node),
            frame_number,
            admitted_the_frame: !already_counted,
            submitted: false,
        }))
    }

    /// Whether the project's clock runs behind the step barrier now, so a
    /// frame past the budget is submitted and the next step held instead.
    fn holds_the_next_step_rather_than_drop(&self) -> bool {
        self.project_clock
            .get()
            .is_some_and(|project_clock| project_clock.runs_behind_the_step_barrier())
    }

    /// Whether any node of the project has its budget of frames still
    /// running; read without blocking, refused as
    /// [`GraphicsFramesInFlightOfOneNode::frames_still_running`] refuses.
    pub(crate) fn a_node_is_at_its_budget(
        &self,
        device: &GpuDevice,
        longest_a_wait: Duration,
    ) -> Result<bool> {
        let nodes: Vec<_> = self.nodes.lock().iter().filter_map(Weak::upgrade).collect();
        for node in nodes {
            if node.frames_still_running(device, longest_a_wait)?
                >= self.frames_each_node_may_have_in_flight
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// How many frames past the budget the project has dropped.
    pub(crate) fn frames_dropped(&self) -> usize {
        self.frames_dropped.load(Ordering::Relaxed)
    }
}
