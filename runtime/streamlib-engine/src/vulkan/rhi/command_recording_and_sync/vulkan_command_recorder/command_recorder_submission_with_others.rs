// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recordings each ended on a thread of its own, then handed to the queue
//! together in one `vkQueueSubmit2`, one batch each, in the order given.

use super::*;

/// One recording handed to the queue with others: its recorder, ended
/// through [`RhiCommandRecorder::end_to_submit_with_others`], the value of a
/// timeline its batch waits for before it runs, where it waits for one, and
/// each timeline its batch signals once it is done, with the value it
/// signals.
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
/// `vkQueueSubmit2`, one batch each and in their order, each batch waiting
/// and signaling as its recording says; the queue completion timeline is
/// signaled after the last. Answers the submission, which each recorder then
/// holds as its latest: it is waited out on the queue completion timeline,
/// since no fence is signaled, before the recorder records again.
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
    let (vulkan_device, queue) = (Arc::clone(&first.vulkan_device), first.queue);
    for recording in recordings.iter() {
        let inner = recording.recorder.host_inner();
        inner.expect_ended_to_submit_with_others()?;
        if !Arc::ptr_eq(&inner.vulkan_device, &vulkan_device) || inner.queue != queue {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}' records for another device or queue than the \
                 recordings it is submitted with",
                inner.label
            )));
        }
    }
    let command_buffers: Vec<[vk::CommandBufferSubmitInfo; 1]> = recordings
        .iter()
        .map(|recording| {
            [vk::CommandBufferSubmitInfo::builder()
                .command_buffer(recording.recorder.host_inner().command_buffer)
                .build()]
        })
        .collect();
    let semaphores: Vec<(Vec<vk::SemaphoreSubmitInfo>, Vec<vk::SemaphoreSubmitInfo>)> = recordings
        .iter()
        .map(|recording| {
            crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(
                recording.wait,
                &recording.signals,
            )
        })
        .collect();
    let batches: Vec<vk::SubmitInfo2> = command_buffers
        .iter()
        .zip(&semaphores)
        .map(|(command_buffer, (waits, signals))| {
            vk::SubmitInfo2::builder()
                .wait_semaphore_infos(waits)
                .command_buffer_infos(command_buffer)
                .signal_semaphore_infos(signals)
                .build()
        })
        .collect();
    let submitted = unsafe {
        vulkan_device.submit_to_queue_naming_its_completion(queue, &batches, vk::Fence::null())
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
