// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Compute dispatch, submission with timeline semaphores, and waiting for completion.

use super::command_recorder_work_counts::WhatAPassWasGiven;
use super::*;

/// One offscreen pass checked against its kernel, for the recording that
/// checked it to record.
pub(crate) struct OffscreenPassOfARecording<'draw> {
    kernel: &'draw crate::vulkan::rhi::VulkanGraphicsKernelInner,
    checked: crate::vulkan::rhi::OffscreenPassChecked,
}

impl RhiCommandRecorderInner {
    /// Record a compute dispatch via [`VulkanComputeKernel::record`]
    /// into the recorder's command buffer.
    ///
    /// Bindings + push constants must have been staged on `kernel` via
    /// its `set_*` methods before this call. The kernel's descriptor
    /// set is shared across calls; per the kernel's contract no
    /// concurrent dispatch/record against the same kernel may be in
    /// flight.
    #[tracing::instrument(level = "trace", skip(self, kernel), fields(label = %self.label, group_x, group_y, group_z))]
    pub(crate) fn record_dispatch(
        &mut self,
        kernel: &VulkanComputeKernel,
        group_x: u32,
        group_y: u32,
        group_z: u32,
    ) -> Result<()> {
        self.expect_recording("record_dispatch")?;
        self.keep_a_kernel_recorded(AKernelBeingRecorded::Compute(kernel));
        let counting_its_rays = self.count_the_rays_of_the_pass_being_counted(kernel);
        kernel.record(
            self.command_buffer,
            counting_its_rays,
            group_x,
            group_y,
            group_z,
        )
    }

    /// Record one staged dispatch into the recorder's command buffer, through
    /// the kernel's batch descriptor set `batch_descriptor_set`, which the
    /// caller keeps to this recording until its submission retires.
    pub(crate) fn record_staged_dispatch(
        &mut self,
        dispatch: crate::vulkan::rhi::ComputeKernelDispatch<'_>,
        batch_descriptor_set: usize,
        group_x: u32,
        group_y: u32,
        group_z: u32,
    ) -> Result<()> {
        self.expect_recording("record_staged_dispatch")?;
        self.keep_a_kernel_recorded(AKernelBeingRecorded::Compute(dispatch.kernel()));
        let counting_its_rays = self.count_the_rays_of_the_pass_being_counted(dispatch.kernel());
        dispatch.record_into_batch_descriptor_set(
            self.command_buffer,
            batch_descriptor_set,
            counting_its_rays,
            group_x,
            group_y,
            group_z,
        )
    }

    /// Check one offscreen pass of a graphics kernel for this recording,
    /// which keeps the kernel. See
    /// [`crate::vulkan::rhi::VulkanGraphicsKernelInner::check_an_offscreen_pass`].
    pub(crate) fn check_an_offscreen_graphics_pass<'draw>(
        &mut self,
        draw_bindings: &'draw crate::vulkan::rhi::StagedGraphicsDrawBindings,
        slot: u32,
        color_targets: &[crate::vulkan::rhi::OffscreenColorTarget<'_>],
        depth_target: Option<crate::vulkan::rhi::OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: crate::vulkan::rhi::OffscreenDraw,
    ) -> Result<OffscreenPassOfARecording<'draw>> {
        self.expect_recording("check_an_offscreen_graphics_pass")?;
        let staged = draw_bindings.staged_through_slot(slot)?;
        let kernel = draw_bindings.kernel().host_inner();
        let checked = kernel.check_an_offscreen_pass(
            slot,
            staged,
            color_targets,
            depth_target,
            extent,
            draw,
        )?;
        self.keep_a_kernel_recorded(AKernelBeingRecorded::Graphics(draw_bindings.kernel()));
        Ok(OffscreenPassOfARecording { kernel, checked })
    }

    /// Record `passes`, which draw into the same targets, in one rendering
    /// scope behind `barriers`, which leave each target in its attachment
    /// layout: the targets start as the first pass says, are stored as
    /// `stores` says, and a GPU timestamp mark follows each draw.
    pub(crate) fn record_a_rendering_scope(
        &mut self,
        passes: &[OffscreenPassOfARecording<'_>],
        stores: &[crate::vulkan::rhi::AttachmentStore],
        barriers: &crate::vulkan::rhi::BarrierBatch,
    ) -> Result<()> {
        let Some(first) = passes.first() else {
            return Ok(());
        };
        if let Some(pass) = passes
            .iter()
            .find(|pass| pass.checked.attachment_count() != stores.len())
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': a rendering scope stores {} targets, and a pass of it \
                 draws into {}",
                self.label,
                stores.len(),
                pass.checked.attachment_count()
            )));
        }
        self.record_barrier_batch(barriers)?;
        first
            .kernel
            .begin_the_rendering_scope_of(self.command_buffer, &first.checked, stores);
        for pass in passes {
            let counted_by_its_meshes = pass
                .checked
                .meshes()
                .and_then(|meshes| self.count_a_draw_by_its_meshes(pass.checked.draws(), meshes));
            let counted = if counted_by_its_meshes.is_some() {
                None
            } else {
                self.begin_counting_a_pass(|| WhatAPassWasGiven::Draws(pass.checked.draws()))
            };
            let counting_in_its_shader = (counted_by_its_meshes.is_some() || counted.is_some())
                .then(|| self.add_up_what_the_pass_counted_last_tells(pass.kernel))
                .flatten();
            pass.kernel.record_the_draw_of(
                self.command_buffer,
                &pass.checked,
                counted_by_its_meshes.as_ref(),
                counting_in_its_shader,
            );
            self.end_counting_a_pass(counted);
            self.record_a_gpu_timestamp_mark();
        }
        first.kernel.end_the_rendering_scope(self.command_buffer);
        Ok(())
    }

    /// Submit with the given semaphore waits and signals. Mirrors
    /// [`Self::submit_inner`]'s recorder-state and fence bookkeeping so the
    /// next [`Self::begin`] waits correctly.
    pub(crate) fn submit_with_semaphores(
        &mut self,
        waits: &[vk::SemaphoreSubmitInfo],
        signals: &[vk::SemaphoreSubmitInfo],
    ) -> Result<()> {
        self.submit_with_semaphores_saying(waits, signals, WhatASubmissionUses::Unsaid)
    }

    /// End recording and submit the pass list recorded, optionally
    /// GPU-waiting `wait` first and signaling each `(timeline, signal_value)`
    /// of `signals` once it has completed. Submitted to the compute queue, it
    /// waits for the submissions `used_before_by` names; the caller notes the
    /// list on every resource it uses once this answers.
    #[tracing::instrument(level = "trace", skip_all, fields(label = %self.label, signals = signals.len()))]
    pub(crate) fn submit_a_pass_list(
        &mut self,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
        used_before_by: &HostVulkanQueueSubmissionsSnapshot,
    ) -> Result<()> {
        let (waits, signals) =
            crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(wait, signals);
        self.submit_with_semaphores_saying(
            &waits,
            &signals,
            WhatASubmissionUses::NotedOnEachResource { used_before_by },
        )
    }

    fn submit_with_semaphores_saying(
        &mut self,
        waits: &[vk::SemaphoreSubmitInfo],
        signals: &[vk::SemaphoreSubmitInfo],
        what_it_uses: WhatASubmissionUses<'_>,
    ) -> Result<()> {
        self.end_the_open_recording("submit_with_semaphores", RecorderState::Idle)?;

        let cmd_info = vk::CommandBufferSubmitInfo::builder()
            .command_buffer(self.command_buffer)
            .build();
        let cmd_infos = [cmd_info];

        let submit = vk::SubmitInfo2::builder()
            .wait_semaphore_infos(waits)
            .command_buffer_infos(&cmd_infos)
            .signal_semaphore_infos(signals)
            .build();

        let submitted = unsafe {
            self.vulkan_device
                .submit_to_queue_beside_the_other_queues(
                    self.submission_queue,
                    &[submit],
                    self.completion_fence,
                    what_it_uses,
                    self.how_a_recording_times_its_submission(),
                )
                .map_err(|e| {
                    Error::GpuError(format!(
                        "RhiCommandRecorder '{}': submit_to_queue: {e}",
                        self.label
                    ))
                })?
        };
        self.note_the_submission_in_flight(submitted, SubmissionInFlight::SignalingTheFence);

        Ok(())
    }

    /// End recording and submit, signaling `timeline` at `signal_value`
    /// on completion. The recorder's internal completion fence is also
    /// signaled so the next `begin()` waits the right amount.
    ///
    /// `signal_value` MUST be strictly greater than the timeline's
    /// current counter — Vulkan disallows monotonic regressions.
    #[tracing::instrument(level = "trace", skip(self, timeline), fields(label = %self.label, signal_value))]
    pub(crate) fn submit_signaling_timeline(
        &mut self,
        timeline: &HostVulkanTimelineSemaphore,
        signal_value: u64,
    ) -> Result<()> {
        self.submit_inner(Some((timeline.semaphore(), signal_value)))
    }

    /// End recording and submit in one queue submission, optionally
    /// GPU-waiting `wait` (`(timeline, wait_value)`) before the recorded
    /// work runs and optionally signaling `signal`
    /// (`(timeline, signal_value)`) on completion. `None` for either side
    /// omits that half. A test holds a submission back on a timeline it
    /// signals by hand; the engine itself never waits device-side on a value
    /// another process signals, since a submission's wait has no timeout.
    /// Each signal/wait value MUST be strictly greater than its timeline's
    /// current counter (Vulkan disallows monotonic regressions).
    #[cfg(all(any(target_os = "linux", target_os = "windows"), test))]
    #[tracing::instrument(level = "trace", skip(self, wait, signal), fields(label = %self.label))]
    pub(crate) fn submit_waiting_and_signaling_timeline(
        &mut self,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signal: Option<(&HostVulkanTimelineSemaphore, u64)>,
    ) -> Result<()> {
        self.submit_waiting_and_signaling_timelines(wait, signal.as_slice())
    }

    /// End recording and submit in one queue submission, optionally
    /// GPU-waiting `wait` (`(timeline, wait_value)`) before the recorded work
    /// runs, and signaling each `(timeline, signal_value)` of `signals` once
    /// it has completed. Each signal value MUST be strictly greater than its
    /// timeline's current counter and every value already submitted to it.
    #[tracing::instrument(level = "trace", skip(self, wait, signals), fields(label = %self.label, signals = signals.len()))]
    pub(crate) fn submit_waiting_and_signaling_timelines(
        &mut self,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> Result<()> {
        let (waits, signals) =
            crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(wait, signals);
        self.submit_with_semaphores(&waits, &signals)
    }

    /// End recording and submit without semaphore signaling. The
    /// recorder's internal completion fence is signaled so the next
    /// `begin()` blocks on completion.
    #[tracing::instrument(level = "trace", skip(self), fields(label = %self.label))]
    pub(crate) fn submit(&mut self) -> Result<()> {
        self.submit_inner(None)
    }

    /// End recording, submit, and block until the GPU completes.
    /// Convenience for one-shot setup paths and tests; per-frame paths
    /// should prefer [`Self::submit_signaling_timeline`] and have the
    /// caller wait on the timeline at frame boundaries.
    #[tracing::instrument(level = "trace", skip(self), fields(label = %self.label))]
    pub(crate) fn submit_and_wait(&mut self) -> Result<()> {
        self.submit_inner(None)?;
        self.drain_completion_fence("submit_and_wait")
    }

    /// Host-block until this recorder's most recent submission drains,
    /// via its internal completion fence. Use after a submission that
    /// signals nothing: with no GPU-side signal to order a downstream
    /// consumer, a host-side drain is the only completion guarantee the
    /// caller has.
    /// No-op when nothing is in flight (the fence is already signaled).
    #[tracing::instrument(level = "trace", skip(self), fields(label = %self.label))]
    pub(crate) fn wait_for_completion(&mut self) -> Result<()> {
        self.drain_completion_fence("wait_for_completion")
    }

    /// Whether the latest accepted submission has completed, read without
    /// blocking: its fence was already waited out, reads signaled, or its
    /// queue completion timeline value is reached. A host may see the fence
    /// signal before the timeline value or the timeline value first, so
    /// neither alone answers it.
    pub(super) fn the_latest_submission_has_completed(&self) -> bool {
        if self.submission_in_flight == SubmissionInFlight::None {
            return true;
        }
        let fence_signaled = unsafe { self.device.fence_status_unless_lost(self.completion_fence) }
            .is_ok_and(|status| status == vk::SuccessCode::SUCCESS);
        fence_signaled
            || self
                .vulkan_device
                .every_queue_submission_in_snapshot_has_completed(&self.latest_submission)
                .unwrap_or(false)
    }

    /// Wait out the in-flight submission, then reset the fence and clear the
    /// in-flight flag so the next `begin()` has nothing left to wait for.
    ///
    /// Reclaiming here rather than leaving it to `begin()` is what makes a
    /// caller that waits explicitly pay one stall per submission instead of
    /// two: without it the fence stays marked in flight, and the next
    /// `begin()` blocks a second time on a fence that is already signaled.
    fn drain_completion_fence(&mut self, waited_in: &'static str) -> Result<()> {
        match self.submission_in_flight {
            SubmissionInFlight::None => {
                self.kernels_kept_until_the_submission_in_flight_completes
                    .clear();
                return Ok(());
            }
            SubmissionInFlight::WaitedOutOnTheQueueCompletionTimeline => {
                self.wait_out_a_submission_made_with_others(format_args!("in {waited_in}"))?;
                self.kernels_kept_until_the_submission_in_flight_completes
                    .clear();
                return Ok(());
            }
            SubmissionInFlight::SignalingTheFence => {}
        }
        self.vulkan_device.wait_for_fences_blocking_counted(
            &[self.completion_fence],
            format_args!("RhiCommandRecorder '{}' in {waited_in}", self.label),
        )?;
        unsafe {
            self.device
                .reset_fences(&[self.completion_fence])
                .map_err(|e| {
                    Error::GpuError(format!(
                        "RhiCommandRecorder '{}': reset_fences in {waited_in}: {e}",
                        self.label
                    ))
                })?;
        }
        self.submission_in_flight = SubmissionInFlight::None;
        self.kernels_kept_until_the_submission_in_flight_completes
            .clear();
        Ok(())
    }

    /// Let go of the kernels the latest submission recorded once it has
    /// completed, read without blocking; kept while it runs, since one let go
    /// of meanwhile would be destroyed only after waiting for it.
    pub(crate) fn let_go_of_the_kernels_its_submission_recorded_once_it_completed(&mut self) {
        if self.the_latest_submission_has_completed() {
            self.kernels_kept_until_the_submission_in_flight_completes
                .clear();
        }
    }

    fn submit_inner(&mut self, timeline_signal: Option<(vk::Semaphore, u64)>) -> Result<()> {
        self.end_the_open_recording("submit", RecorderState::Idle)?;

        let cmd_info = vk::CommandBufferSubmitInfo::builder()
            .command_buffer(self.command_buffer)
            .build();
        let cmd_infos = [cmd_info];

        let signal_infos;
        let submit = match timeline_signal {
            Some((semaphore, value)) => {
                let info = vk::SemaphoreSubmitInfo::builder()
                    .semaphore(semaphore)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .build();
                signal_infos = [info];
                vk::SubmitInfo2::builder()
                    .command_buffer_infos(&cmd_infos)
                    .signal_semaphore_infos(&signal_infos)
                    .build()
            }
            None => vk::SubmitInfo2::builder()
                .command_buffer_infos(&cmd_infos)
                .build(),
        };

        let submitted = unsafe {
            self.vulkan_device
                .submit_to_queue_beside_the_other_queues(
                    self.submission_queue,
                    &[submit],
                    self.completion_fence,
                    WhatASubmissionUses::Unsaid,
                    self.how_a_recording_times_its_submission(),
                )
                .map_err(|e| {
                    Error::GpuError(format!(
                        "RhiCommandRecorder '{}': submit_to_queue: {e}",
                        self.label
                    ))
                })?
        };

        // Only mark in-flight AFTER the queue accepted the submission.
        // If submit failed (or any earlier step did), nothing is in flight
        // and the next `begin()` skips the fence wait — which would
        // otherwise deadlock on an unsignaled fence.
        self.note_the_submission_in_flight(submitted, SubmissionInFlight::SignalingTheFence);

        Ok(())
    }

    /// End the open recording, its GPU timestamps closed, leaving the
    /// recorder `ended_as`; refused, naming `called_as`, without one.
    pub(super) fn end_the_open_recording(
        &mut self,
        called_as: &str,
        ended_as: RecorderState,
    ) -> Result<()> {
        {
            let mut state = self.state.lock();
            if *state != RecorderState::Recording {
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{}': {called_as} called without an active recording",
                    self.label
                )));
            }
            // Whatever ending the command buffer answers, the recording is over.
            *state = ended_as;
        }
        self.record_the_closing_gpu_timestamp();
        self.close_the_work_counts();
        unsafe { self.device.end_command_buffer(self.command_buffer) }.map_err(|e| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': end_command_buffer: {e}",
                self.label
            ))
        })
    }

    /// Note `submitted`, made as `how` says, as the recorder's latest
    /// submission in flight, once the queue took it.
    pub(super) fn note_the_submission_in_flight(
        &mut self,
        submitted: HostVulkanQueueSubmissionsSnapshot,
        how: SubmissionInFlight,
    ) {
        self.latest_submission = submitted;
        self.submission_in_flight = how;
        self.note_the_submission_on_the_kernels_it_recorded();
        self.note_the_submission_wrote_its_gpu_timestamps();
        self.note_the_submission_counts_its_passes();
        self.work_known.note_the_submission();
    }

    /// Wait out the latest submission, made with others' and signaling no
    /// fence, on the queue completion timeline; a stall is counted only
    /// where it has not completed yet. Noted as waited out once it has.
    pub(super) fn wait_out_a_submission_made_with_others(
        &mut self,
        waited_in: std::fmt::Arguments<'_>,
    ) -> Result<()> {
        let completed = self
            .vulkan_device
            .every_queue_submission_in_snapshot_has_completed(&self.latest_submission)?
            || self
                .vulkan_device
                .wait_for_queue_submissions_blocking_counted_at_most(
                    &self.latest_submission,
                    std::time::Duration::MAX,
                    format_args!("RhiCommandRecorder '{}' {waited_in}", self.label),
                )?;
        if !completed {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}' {waited_in}: its submission made with others never \
                 completed",
                self.label
            )));
        }
        self.submission_in_flight = SubmissionInFlight::None;
        Ok(())
    }

    /// Keep `kernel` with the open recording, once however many times the
    /// recording records it in a row.
    fn keep_a_kernel_recorded(&mut self, kernel: AKernelBeingRecorded<'_>) {
        let kept_already = self
            .kernels_recorded_since_begin
            .last()
            .is_some_and(|last| {
                std::ptr::eq(last.submissions_using_it(), kernel.submissions_using_it())
            });
        if !kept_already {
            self.kernels_recorded_since_begin.push(kernel.kept());
        }
    }

    /// Refuse `kernel` when the open recording recorded it already.
    pub(super) fn refuse_a_graphics_kernel_already_recorded(
        &self,
        kernel: &VulkanGraphicsKernel,
    ) -> Result<()> {
        let using_it = kernel.host_inner().submissions_using_it();
        if self
            .kernels_recorded_since_begin
            .iter()
            .any(|recorded| std::ptr::eq(recorded.submissions_using_it(), using_it))
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': a kernel drawn on its own is recorded once in a \
                 recording, and this one was recorded already",
                self.label
            )));
        }
        Ok(())
    }

    /// Note the latest submission on every kernel it recorded, so each one's
    /// drop waits for it, and keep the kernels until it has completed: the
    /// last handle to one, dropped on the submitting thread, would make the
    /// submit wait for the very work it just submitted. Called once the queue
    /// took the submission.
    fn note_the_submission_on_the_kernels_it_recorded(&mut self) {
        for kernel in self.kernels_recorded_since_begin.drain(..) {
            kernel
                .submissions_using_it()
                .note_a_submission_using_it(&self.latest_submission);
            self.kernels_kept_until_the_submission_in_flight_completes
                .push(kernel);
        }
    }
}
