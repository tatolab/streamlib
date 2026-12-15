// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The batches of graphics draws one helper's node handed off at their submit,
//! each numbered, until their submissions are found complete; the GPU times
//! read off them, until a reply carries them; and the node's frames counted
//! against its project's budget of frames in flight.

use std::collections::VecDeque;
use std::sync::Arc;

use super::super::milliseconds_of;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseGpuTimeOfOnePass, EscalateResponseGpuTimesOfACompletedBatch,
};
use crate::core::context::{
    GpuContext, GraphicsFrameAdmission, GraphicsFrameReservation, GraphicsFramesInFlightOfOneNode,
    PassListCompletionRead, PassListGpuTimes, PassListInFlight,
};
use crate::core::error::{Error, Result};

/// One batch handed off at its submit, under its number.
struct GraphicsBatchHandedOffAtItsSubmit {
    batch_number: u64,
    in_flight: PassListInFlight,
}

/// What one helper's batches of graphics draws keep between its requests.
#[derive(Default)]
pub(crate) struct PassListsOfOneHelper {
    next_batch_number: u64,
    handed_off_at_their_submit: VecDeque<GraphicsBatchHandedOffAtItsSubmit>,
    gpu_times_no_reply_carried_yet: Vec<EscalateResponseGpuTimesOfACompletedBatch>,
    frames_in_flight: Option<Arc<GraphicsFramesInFlightOfOneNode>>,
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
            batch_number,
            in_flight,
        }) = self.handed_off_at_their_submit.pop_front()
        {
            match gpu.read_the_completion_of_a_pass_list(in_flight) {
                Ok(PassListCompletionRead::Completed(gpu_times)) => {
                    self.keep_for_the_next_reply(batch_number, gpu_times);
                }
                Ok(PassListCompletionRead::StillRunning(in_flight)) => {
                    still_running.push_back(GraphicsBatchHandedOffAtItsSubmit {
                        batch_number,
                        in_flight,
                    });
                }
                Err(read_failure) => {
                    still_running.extend(self.handed_off_at_their_submit.drain(..));
                    self.handed_off_at_their_submit = still_running;
                    return Err(Error::GpuError(format!(
                        "batch {batch_number} of this node's graphics draws, answered once the \
                         GPU had it, did not complete: {read_failure}"
                    )));
                }
            }
        }
        self.handed_off_at_their_submit = still_running;
        Ok(())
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
    /// frame always may, and reserves nothing.
    pub(crate) fn admit(
        &mut self,
        gpu: &GpuContext,
        numbered: PassListNumbered,
    ) -> Result<PassListAdmission> {
        let Some(frame_number) = numbered.frame_number else {
            return Ok(PassListAdmission::Admitted(None));
        };
        let frames_of_this_node = Arc::clone(self.frames_of_this_node(gpu));
        Ok(
            match gpu.graphics_frames_in_flight_budget().admit(
                gpu,
                &frames_of_this_node,
                frame_number,
            )? {
                GraphicsFrameAdmission::Admitted(reservation) => {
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
    fn frames_of_this_node(&mut self, gpu: &GpuContext) -> &Arc<GraphicsFramesInFlightOfOneNode> {
        self.frames_in_flight.get_or_insert_with(|| {
            gpu.graphics_frames_in_flight_budget()
                .count_the_frames_of_a_new_node()
        })
    }

    /// Keep `in_flight`, handed off at its submit, until it is found complete.
    pub(crate) fn keep_until_it_completes(
        &mut self,
        batch_number: u64,
        in_flight: PassListInFlight,
    ) {
        self.handed_off_at_their_submit
            .push_back(GraphicsBatchHandedOffAtItsSubmit {
                batch_number,
                in_flight,
            });
    }

    /// Keep the GPU times of batch `batch_number` for the next reply.
    pub(crate) fn keep_for_the_next_reply(
        &mut self,
        batch_number: u64,
        gpu_times: PassListGpuTimes,
    ) {
        self.gpu_times_no_reply_carried_yet
            .push(EscalateResponseGpuTimesOfACompletedBatch {
                batch_number,
                gpu_time_of_each_pass: gpu_times.gpu_time_of_each_pass.map(|pass_times| {
                    pass_times
                        .into_iter()
                        .map(|(name, time)| EscalateResponseGpuTimeOfOnePass {
                            name,
                            ms: milliseconds_of(time),
                        })
                        .collect()
                }),
                gpu_execution_ms: gpu_times.gpu_execution.map(milliseconds_of),
            });
    }

    /// The GPU times no reply carried yet, for this one to, in the order the
    /// batches were numbered.
    pub(crate) fn take_the_gpu_times_for_a_reply(
        &mut self,
    ) -> Vec<EscalateResponseGpuTimesOfACompletedBatch> {
        let mut gpu_times = std::mem::take(&mut self.gpu_times_no_reply_carried_yet);
        gpu_times.sort_by_key(|completed| completed.batch_number);
        gpu_times
    }

    /// How many of the node's frames are still running on the GPU.
    #[cfg(test)]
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
