// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The batches of graphics draws one helper's node handed off at their submit,
//! each numbered, until their submissions are found complete; the GPU times
//! read off them, until a reply or the answer to a later tick of a retained
//! program carries them; and the node's frames counted against its project's
//! budget of frames in flight.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use super::super::milliseconds_of;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseGpuTimeOfOnePass, EscalateResponseGpuTimesOfACompletedBatch,
};
use crate::core::context::{
    AFramePastTheBudget, GpuContext, GraphicsFrameAdmission, GraphicsFrameReservation,
    GraphicsFramesInFlightOfOneNode, PassListCompletionRead, PassListGpuTimes, PassListInFlight,
};
use crate::core::error::{Error, Result};
use crate::core::graph::GraphicsTimeMeasuredOfANode;

/// One batch handed off at its submit, under its number, and whose its GPU
/// times are once it completes.
struct GraphicsBatchHandedOffAtItsSubmit {
    numbered: PassListNumbered,
    in_flight: PassListInFlight,
    kept_for: GpuTimesKeptFor,
}

/// Whose a batch's GPU times are: the next reply's, the answer's to a later
/// tick of the retained frame program the batch ran a tick of, or no one's,
/// for a tick its program stopped waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpuTimesKeptFor {
    TheNextReply,
    ItsProgram,
    NoOne,
}

/// What one helper's batches of graphics draws keep between its requests.
#[derive(Default)]
pub(crate) struct PassListsOfOneHelper {
    next_batch_number: u64,
    handed_off_at_their_submit: VecDeque<GraphicsBatchHandedOffAtItsSubmit>,
    gpu_times_no_reply_carried_yet: Vec<EscalateResponseGpuTimesOfACompletedBatch>,
    /// The GPU times of completed batches ticks of retained frame programs
    /// ran, by batch, until the answer to a later tick of their program takes
    /// them.
    gpu_times_kept_for_their_programs: HashMap<u64, PassListGpuTimes>,
    frames_in_flight: Option<Arc<GraphicsFramesInFlightOfOneNode>>,
    /// The frame of the node a batch was last admitted for.
    latest_frame_admitted: Option<u64>,
    /// The depth the node's latest frame on a tick of the beat ran at, `None`
    /// once a frame of it runs on none.
    depth_in_its_latest_tick: Option<u32>,
    graphics_time_of_the_node: Arc<GraphicsTimeMeasuredOfANode>,
}

/// Whether a batch may submit: admitted, with its frame's reservation where it
/// names a frame, or dropped with its frame.
pub(crate) enum PassListAdmission {
    Admitted(Option<GraphicsFrameReservation>),
    DroppedAtTheFramesInFlightBudget { frames_in_flight: usize },
}

/// A batch number taken for one request, and the frame of its node it is
/// counted in; `None` for a batch that names no frame, which is not counted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PassListNumbered {
    pub(crate) batch_number: u64,
    pub(crate) frame_number: Option<u64>,
}

impl PassListsOfOneHelper {
    /// What a helper keeps before its first batch, the GPU times of each noted
    /// on `graphics_time_of_the_node`.
    pub(crate) fn of_the_node_measured_on(
        graphics_time_of_the_node: Arc<GraphicsTimeMeasuredOfANode>,
    ) -> Self {
        graphics_time_of_the_node.note_that_the_node_starts_over();
        Self {
            graphics_time_of_the_node,
            ..Self::default()
        }
    }

    /// Read, without blocking, whether each batch handed off at its submit
    /// has completed, as [`GpuContext::read_the_completion_of_a_pass_list`]
    /// reads it, keeping the GPU times of each that has for the next reply. A
    /// read that fails, as on a lost device, or a batch taken for a hung GPU,
    /// is refused naming the batch it was about; that batch and the ones after
    /// it stay to be read again.
    pub(crate) fn read_the_completion_of_each_batch_handed_off(
        &mut self,
        gpu: &GpuContext,
    ) -> Result<()> {
        let mut still_running = VecDeque::with_capacity(self.handed_off_at_their_submit.len());
        while let Some(GraphicsBatchHandedOffAtItsSubmit {
            numbered,
            in_flight,
            kept_for,
        }) = self.handed_off_at_their_submit.pop_front()
        {
            match gpu.read_the_completion_of_a_pass_list(in_flight) {
                Ok(PassListCompletionRead::Completed(gpu_times)) => {
                    self.keep_the_gpu_times(numbered, gpu_times, kept_for);
                }
                Ok(PassListCompletionRead::StillRunning(in_flight)) => {
                    still_running.push_back(GraphicsBatchHandedOffAtItsSubmit {
                        numbered,
                        in_flight,
                        kept_for,
                    });
                }
                Err(read_failure) => {
                    still_running.extend(self.handed_off_at_their_submit.drain(..));
                    self.handed_off_at_their_submit = still_running;
                    return Err(Error::GpuError(format!(
                        "batch {} of this node's graphics draws, answered once the GPU had it, \
                         did not complete: {read_failure}",
                        numbered.batch_number
                    )));
                }
            }
        }
        self.handed_off_at_their_submit = still_running;
        Ok(())
    }

    /// Take each batch handed off at its submit whose completion is still to
    /// be read, with its number, in the order they were handed off.
    pub(crate) fn take_each_batch_handed_off_still_to_be_read(
        &mut self,
    ) -> impl Iterator<Item = (u64, PassListInFlight)> + use<> {
        std::mem::take(&mut self.handed_off_at_their_submit)
            .into_iter()
            .map(|handed_off| (handed_off.numbered.batch_number, handed_off.in_flight))
    }

    /// Note the depth the node's frame runs at in its tick of the beat, `None`
    /// for a frame on none.
    pub(crate) fn note_the_depth_in_its_tick(&mut self, depth: Option<u32>) {
        self.depth_in_its_latest_tick = depth;
    }

    /// The node's frames counted against its project's budget, and the depth
    /// its latest ran at in its tick of the beat; `None` before its first.
    pub(crate) fn frames_counted_and_the_depth_of_the_latest(
        &self,
    ) -> Option<(Arc<GraphicsFramesInFlightOfOneNode>, Option<u32>)> {
        let frames = self.frames_in_flight.as_ref()?;
        Some((Arc::clone(frames), self.depth_in_its_latest_tick))
    }

    /// Whether a batch of the node's frame `frame_number` was admitted already;
    /// never for one that names no frame.
    pub(crate) fn the_frame_was_begun(&self, frame_number: Option<u64>) -> bool {
        frame_number.is_some() && frame_number == self.latest_frame_admitted
    }

    /// Number the next batch, counted in `frame_number`.
    pub(crate) fn number_the_next_batch(&mut self, frame_number: Option<u64>) -> PassListNumbered {
        let batch_number = self.next_batch_number;
        self.next_batch_number += 1;
        PassListNumbered {
            batch_number,
            frame_number,
        }
    }

    /// Whether `numbered`'s frame may submit, by the budget of the project
    /// `gpu` serves, reserving the frame where it may; a batch that names no
    /// frame always may, and reserves nothing. The node is failed through what
    /// `tells_the_node_it_failed` makes should a frame of it hang. A frame
    /// past the budget goes as `past_the_budget` says.
    pub(crate) fn admit(
        &mut self,
        gpu: &GpuContext,
        numbered: PassListNumbered,
        past_the_budget: AFramePastTheBudget,
        tells_the_node_it_failed: impl FnOnce() -> crate::core::context::TellTheNodeItFailed,
    ) -> Result<PassListAdmission> {
        let Some(frame_number) = numbered.frame_number else {
            return Ok(PassListAdmission::Admitted(None));
        };
        let frames_of_this_node =
            Arc::clone(self.frames_of_this_node(gpu, tells_the_node_it_failed));
        Ok(
            match gpu.graphics_frames_in_flight_budget().admit(
                gpu,
                &frames_of_this_node,
                frame_number,
                past_the_budget,
            )? {
                GraphicsFrameAdmission::Admitted(reservation) => {
                    self.latest_frame_admitted = Some(frame_number);
                    PassListAdmission::Admitted(Some(reservation))
                }
                GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { frames_in_flight } => {
                    PassListAdmission::DroppedAtTheFramesInFlightBudget { frames_in_flight }
                }
            },
        )
    }

    /// The node's frames counted against the budget of the project `gpu`
    /// serves, counted from the helper's first batch that names a frame.
    fn frames_of_this_node(
        &mut self,
        gpu: &GpuContext,
        tells_the_node_it_failed: impl FnOnce() -> crate::core::context::TellTheNodeItFailed,
    ) -> &Arc<GraphicsFramesInFlightOfOneNode> {
        self.frames_in_flight.get_or_insert_with(|| {
            gpu.graphics_frames_in_flight_budget()
                .count_the_frames_of_a_new_node(tells_the_node_it_failed())
        })
    }

    /// Keep `in_flight`, handed off at its submit, until it is found
    /// complete, its GPU times then kept for whom `kept_for` names.
    pub(crate) fn keep_until_it_completes(
        &mut self,
        numbered: PassListNumbered,
        in_flight: PassListInFlight,
        kept_for: GpuTimesKeptFor,
    ) {
        self.handed_off_at_their_submit
            .push_back(GraphicsBatchHandedOffAtItsSubmit {
                numbered,
                in_flight,
                kept_for,
            });
    }

    /// Note the GPU times of the completed batch `numbered` as its node's
    /// graphics time, and keep them for whom `kept_for` names.
    pub(crate) fn keep_the_gpu_times(
        &mut self,
        PassListNumbered {
            batch_number,
            frame_number,
        }: PassListNumbered,
        gpu_times: PassListGpuTimes,
        kept_for: GpuTimesKeptFor,
    ) {
        self.graphics_time_of_the_node
            .note_a_completed_list(frame_number, &gpu_times);
        match kept_for {
            GpuTimesKeptFor::TheNextReply => {
                self.gpu_times_no_reply_carried_yet.push(
                    EscalateResponseGpuTimesOfACompletedBatch {
                        batch_number,
                        gpu_time_of_each_pass: gpu_times.gpu_time_of_each_pass.map(|pass_times| {
                            pass_times
                                .into_iter()
                                .map(|timed| EscalateResponseGpuTimeOfOnePass {
                                    name: timed.name,
                                    ms: milliseconds_of(timed.time),
                                })
                                .collect()
                        }),
                        gpu_execution_ms: gpu_times.gpu_execution.map(milliseconds_of),
                    },
                );
            }
            GpuTimesKeptFor::ItsProgram => {
                self.gpu_times_kept_for_their_programs
                    .insert(batch_number, gpu_times);
            }
            GpuTimesKeptFor::NoOne => {}
        }
    }

    /// The GPU times no reply has carried, for this one to, in the order the
    /// batches were numbered.
    pub(crate) fn take_the_gpu_times_for_a_reply(
        &mut self,
    ) -> Vec<EscalateResponseGpuTimesOfACompletedBatch> {
        let mut gpu_times = std::mem::take(&mut self.gpu_times_no_reply_carried_yet);
        gpu_times.sort_by_key(|completed| completed.batch_number);
        gpu_times
    }

    /// The GPU times of the batch `batch_number`, which ran a tick of a
    /// retained frame program, where it has completed since; taken, so no
    /// later answer carries them again.
    pub(crate) fn take_the_gpu_times_kept_for_its_program(
        &mut self,
        batch_number: u64,
    ) -> Option<PassListGpuTimes> {
        self.gpu_times_kept_for_their_programs.remove(&batch_number)
    }

    /// Forget the batches `batch_numbers`, ticks a retained frame program no
    /// longer waits for the GPU times of: the times of each that completed
    /// are let go of, and those of each still running will be.
    pub(crate) fn forget_the_batches(&mut self, batch_numbers: impl IntoIterator<Item = u64>) {
        for batch_number in batch_numbers {
            if self
                .gpu_times_kept_for_their_programs
                .remove(&batch_number)
                .is_some()
            {
                continue;
            }
            if let Some(running) = self
                .handed_off_at_their_submit
                .iter_mut()
                .find(|running| running.numbered.batch_number == batch_number)
            {
                running.kept_for = GpuTimesKeptFor::NoOne;
            }
        }
    }

    /// The node's graphics time, as `graph` shows it.
    #[cfg(test)]
    pub(crate) fn graphics_time_of_the_node(
        &self,
    ) -> Option<crate::core::graph::GraphicsTimeOfANode> {
        self.graphics_time_of_the_node.graphics_time()
    }

    /// How many batches the helper handed off at their submit are still
    /// running, as last read.
    #[cfg(test)]
    pub(crate) fn batches_still_running(&self) -> usize {
        self.handed_off_at_their_submit.len()
    }

    /// How many batches the helper keeps GPU times for a retained program
    /// for: those completed whose times no answer took, and those running
    /// whose times will be kept.
    #[cfg(test)]
    pub(crate) fn batches_kept_for_their_programs(&self) -> usize {
        self.gpu_times_kept_for_their_programs.len()
            + self
                .handed_off_at_their_submit
                .iter()
                .filter(|running| running.kept_for == GpuTimesKeptFor::ItsProgram)
                .count()
    }

    /// How many of the node's frames are still running on the GPU.
    pub(crate) fn frames_in_flight(&self, gpu: &GpuContext) -> Result<usize> {
        self.frames_in_flight
            .as_ref()
            .map_or(Ok(0), |frames| frames.frames_still_running(gpu))
    }

    /// How many of the node's frames its budget tracks, as last read.
    #[cfg(test)]
    pub(crate) fn frames_tracked(&self) -> usize {
        self.frames_in_flight
            .as_ref()
            .map_or(0, |frames| frames.frames_tracked())
    }
}
