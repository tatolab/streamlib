// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recordings each ended on a thread of its own, then handed to the queue
//! together in one batch of one `vkQueueSubmit2`, in the order given.

use std::ops::Range;

use super::*;
use crate::vulkan::rhi::device::vulkan_device::HowARecordingTimesASubmission;

/// One recording handed to the queue with others: its recorder, ended
/// through [`RhiCommandRecorder::end_to_submit_with_others`], the value of a
/// timeline it waits for before it runs, where it waits for one, and each
/// timeline signaled once it is done, with the value signaled.
pub(crate) struct ARecordingSubmittedWithOthers<'recording> {
    pub(crate) recorder: &'recording mut RhiCommandRecorder,
    pub(crate) wait: Option<(&'recording HostVulkanTimelineSemaphore, u64)>,
    pub(crate) signals: Vec<(&'recording HostVulkanTimelineSemaphore, u64)>,
}

impl RhiCommandRecorderInner {
    /// End the open recording, its GPU timestamps closed, to be submitted
    /// with others through [`submit_each_recording_with_the_others`]. Begun
    /// again before then, it is discarded and the recorder starts over.
    pub(crate) fn end_to_submit_with_others(&mut self) -> Result<()> {
        self.end_the_open_recording(
            "end_to_submit_with_others",
            RecorderState::EndedToSubmitWithOthers,
        )
    }

    /// Refused unless the recording is ended to be submitted with others.
    fn expect_ended_to_submit_with_others(&self) -> Result<()> {
        if *self.state.lock() != RecorderState::EndedToSubmitWithOthers {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': submitted with others without a recording ended \
                 through end_to_submit_with_others",
                self.label
            )));
        }
        Ok(())
    }

    /// Note the submission `submitted`, made with others and signaling no
    /// fence, as this recorder's latest: it is waited out on the queue
    /// completion timeline before the recorder records again.
    fn note_it_was_submitted_with_the_others(
        &mut self,
        submitted: HostVulkanQueueSubmissionsSnapshot,
    ) {
        *self.state.lock() = RecorderState::Idle;
        self.note_the_submission_in_flight(
            submitted,
            SubmissionInFlight::WaitedOutOnTheQueueCompletionTimeline,
        );
    }
}

/// Hand every recording of `recordings`, each ended through
/// [`RhiCommandRecorder::end_to_submit_with_others`], to the queue in one
/// `vkQueueSubmit2`, in their order and in one batch, which signals each
/// timeline any of them does once all are done; one that waits for a timeline
/// has a batch of its own. The queue completion timeline is signaled after
/// the last. Answers the submission, which each recorder then
/// holds as its latest: it is waited out on the queue completion timeline,
/// since no fence is signaled, before the recorder records again.
///
/// Every recording is of a pass list, which its caller notes on each resource
/// it uses once this answers.
///
/// Refused, with nothing submitted, for no recordings, for one not ended to
/// be submitted with others, or for recorders of different devices or
/// queues. A submission the queue refuses leaves every recorder free to
/// begin again.
pub(crate) fn submit_each_recording_with_the_others(
    recordings: &mut [ARecordingSubmittedWithOthers<'_>],
) -> Result<HostVulkanQueueSubmissionsSnapshot> {
    let Some((first, _)) = recordings.split_first() else {
        return Err(Error::GpuError(
            "a submission of recordings together was handed none".into(),
        ));
    };
    let first = first.recorder.host_inner();
    let (vulkan_device, queue) = (Arc::clone(&first.vulkan_device), first.submission_queue);
    let first_submits_to_the_compute_queue = first.submits_to_the_compute_queue();
    for recording in recordings.iter() {
        let inner = recording.recorder.host_inner();
        inner.expect_ended_to_submit_with_others()?;
        if !Arc::ptr_eq(&inner.vulkan_device, &vulkan_device) || inner.submission_queue != queue {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}' records for another device or queue than the \
                 recordings it is submitted with",
                inner.label
            )));
        }
    }
    let command_buffers: Vec<vk::CommandBufferSubmitInfo> = recordings
        .iter()
        .map(|recording| {
            vk::CommandBufferSubmitInfo::builder()
                .command_buffer(recording.recorder.host_inner().command_buffer)
                .build()
        })
        .collect();
    let waits: Vec<bool> = recordings.iter().map(|one| one.wait.is_some()).collect();
    let recordings_of_each_batch = recordings_of_each_batch(&waits);
    let semaphores: Vec<(Vec<vk::SemaphoreSubmitInfo>, Vec<vk::SemaphoreSubmitInfo>)> =
        recordings_of_each_batch
            .iter()
            .map(|batch| {
                let batch = &recordings[batch.clone()];
                crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(
                    batch[0].wait,
                    &each_timeline_once_at_its_highest_value(
                        batch
                            .iter()
                            .flat_map(|recording| &recording.signals)
                            .copied(),
                        |one, other| one.semaphore() == other.semaphore(),
                    ),
                )
            })
            .collect();
    let batches: Vec<vk::SubmitInfo2> = recordings_of_each_batch
        .iter()
        .zip(&semaphores)
        .map(|(batch, (waits, signals))| {
            vk::SubmitInfo2::builder()
                .wait_semaphore_infos(waits)
                .command_buffer_infos(&command_buffers[batch.clone()])
                .signal_semaphore_infos(signals)
                .build()
        })
        .collect();
    if first_submits_to_the_compute_queue {
        return Err(Error::GpuError(
            "recordings submitted together go to the graphics queue, and these record for the \
             compute queue"
                .into(),
        ));
    }
    let any_wrote_marks = recordings
        .iter()
        .any(|recording| recording.recorder.host_inner().wrote_marks_of_its_own());
    let how_a_recording_times_them = if any_wrote_marks {
        HowARecordingTimesASubmission::ByTimestampsOfItsOwn {
            named: &first.label,
        }
    } else {
        HowARecordingTimesASubmission::AsOneSlice {
            named: &first.label,
            work_known: recordings
                .iter()
                .map(|recording| {
                    recording
                        .recorder
                        .host_inner()
                        .work_known
                        .of_the_recording()
                })
                .sum(),
        }
    };
    let submitted = unsafe {
        vulkan_device.submit_to_queue_beside_the_other_queues(
            queue,
            &batches,
            vk::Fence::null(),
            WhatASubmissionUses::NotedOnEachResource {
                used_before_by: &HostVulkanQueueSubmissionsSnapshot::default(),
            },
            how_a_recording_times_them,
        )
    };
    match submitted {
        Ok(submitted) => {
            for recording in recordings.iter_mut() {
                recording
                    .recorder
                    .host_inner_mut()
                    .note_it_was_submitted_with_the_others(submitted);
            }
            Ok(submitted)
        }
        Err(refusal) => {
            for recording in recordings.iter_mut() {
                recording.recorder.host_inner_mut().abort_recording();
            }
            Err(Error::GpuError(format!(
                "{} recordings submitted together: {refusal}",
                recordings.len()
            )))
        }
    }
}

/// The recordings of each batch of a submission, `waits` saying of each
/// recording whether it waits for a timeline first: every one that does has a
/// batch of its own, so it holds no other back, and those between share one.
pub(super) fn recordings_of_each_batch(waits: &[bool]) -> Vec<Range<usize>> {
    waits
        .chunk_by(|one, next| !one && !next)
        .scan(0, |start, batch| {
            let from = *start;
            *start += batch.len();
            Some(from..*start)
        })
        .collect()
}

/// Each timeline of `signals`, once, with the highest value signaled on it,
/// `is_the_same` telling whether two are one: a batch signals a timeline once.
fn each_timeline_once_at_its_highest_value<Timeline>(
    signals: impl IntoIterator<Item = (Timeline, u64)>,
    is_the_same: impl Fn(&Timeline, &Timeline) -> bool,
) -> Vec<(Timeline, u64)> {
    let mut once: Vec<(Timeline, u64)> = Vec::new();
    for (timeline, value) in signals {
        match once
            .iter_mut()
            .find(|(signaled, _)| is_the_same(signaled, &timeline))
        {
            Some((_, highest)) => *highest = value.max(*highest),
            None => once.push((timeline, value)),
        }
    }
    once
}
