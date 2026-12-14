// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::pass_lowering::{LoweredPass, LoweredPassNamed};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::pass_recording::{GpuTimestampMarksOfAPassList, PassRecorder};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, hold_readers_back_while_submitting,
};

/// How long one batch of draws took on the CPU up to its submit, and how long
/// its reply then waited on the GPU. The GPU's own times on the batch are
/// [`GraphicsBatchGpuTimes`](super::GraphicsBatchGpuTimes), read once its
/// submission completes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsBatchTimes {
    /// The CPU's time from the start of the batch's recording until it hands
    /// the recording to the queue, which the wire carries as
    /// `cpu_ms_through_the_submit`.
    pub cpu_time_until_the_submit: std::time::Duration,
    /// The CPU's time from just before the submit call until the batch is
    /// answered, on both paths: the submit itself, the layouts published and,
    /// for a batch handed off at its submit, nothing more; for one waited on,
    /// the GPU's own execution too, whatever the queue held ahead of it and
    /// waking this thread.
    pub gpu_wait: std::time::Duration,
}

impl GpuContext {
    /// Refuse a raster pass of `passes` whose kernel the passes before it
    /// already draw through every slot of its ring, naming the pass.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn refuse_a_kernel_drawn_past_its_ring(passes: &[LoweredPassNamed]) -> Result<()> {
        let mut passes_of_each_kernel: HashMap<usize, u32> = HashMap::new();
        for named in passes {
            let LoweredPass::Raster(raster) = &named.pass else {
                continue;
            };
            let kernel = raster.draw_bindings.kernel();
            let passes_of_the_kernel = passes_of_each_kernel
                .entry(kernel.handle as usize)
                .or_insert(0);
            *passes_of_the_kernel += 1;
            let slots = kernel.descriptor_sets_in_flight();
            if *passes_of_the_kernel > slots {
                return Err(named.refusal_in_this_pass(Error::GpuError(format!(
                    "its kernel is drawn in {passes_of_the_kernel} passes of this batch, and \
                     holds {slots} slots; a kernel is drawn in at most {slots} passes of one \
                     batch, each through a slot of its own"
                ))));
            }
        }
        Ok(())
    }

    /// Begin `recorder`, then record `passes` into it and submit it while
    /// holding `latest_submission_per_graphics_descriptor_set`, once every
    /// descriptor set its raster passes draw through is free; the lock is let
    /// go before the caller waits on the submission.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn record_and_submit_the_passes(
        &self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
    ) -> Result<GraphicsBatchSubmitted> {
        let marks = GpuTimestampMarksOfAPassList::of(passes);
        // Begun outside the shared lock. A pooled recorder's submission has
        // completed, so the fence begin() retires is already signaled: one
        // whose wait failed is held until its submission completes, never
        // pooled. From here on every early return closes the recording, or the
        // next begin() refuses.
        recorder.begin()?;
        let (mut latest_submissions, slots, recorded) = self
            .lock_once_the_batchs_descriptor_sets_are_free(
                &self.latest_submission_per_graphics_descriptor_set,
                "a graphics batch waiting for a free slot of a kernel it draws",
                |latest_submissions| {
                    self.free_slot_for_each_raster_pass(latest_submissions, passes)
                },
            )
            .and_then(|(locked, slots)| {
                let recorded = PassRecorder::record(recorder, passes, &slots, &marks)?;
                Ok((locked, slots, recorded))
            })
            .inspect_err(|_| recorder.abort_recording())?;
        // Taken under the lock every batch submits under, so each surface's
        // values rise in the queue's submission order.
        let writes =
            super::graphics_batches_in_flight::SurfacesAGraphicsBatchWrites::of_the_passes(passes)
                .inspect_err(|_| recorder.abort_recording())?;
        // One boundary before the submit: the GPU may start on the recording
        // before the submit returns, so all of its execution falls after it.
        let submitting = std::time::Instant::now();
        // A reader of a written surface's latest write is held back from here
        // until the batch's values and layouts are recorded, so it never pairs
        // a write the queue has taken with the value or layout before it.
        let completions_being_submitted =
            hold_readers_back_while_submitting(&writes.completions_signaled);
        self.submit_the_graphics_batch(recorder, &writes.completions_signaled)?;
        #[cfg(all(test, target_os = "linux"))]
        if let Some(run_once_submitted) = self.graphics_batch_submitted_hook.lock().take() {
            run_once_submitted();
        }
        let this_submission = recorder.latest_submission();
        for (named, slot) in passes.iter().zip(&slots) {
            if let (LoweredPass::Raster(raster), Some(slot)) = (&named.pass, slot) {
                latest_submissions.insert(
                    (
                        raster.draw_bindings.kernel().handle as usize,
                        *slot as usize,
                    ),
                    this_submission,
                );
            }
        }
        // Published between the submit and the wait: once the queue has taken
        // the recording the transitions are the GPU's, so a wait that fails
        // must not leave the tracked layouts describing a state the hardware
        // has already left. Per registration, so every layout cell naming one
        // image learns where it landed.
        completions_being_submitted.note_they_were_submitted_once(|| {
            for settled in &recorded.copied_layouts {
                settled.registration.update_layout(settled.settled_layout);
            }
            for registration in passes
                .iter()
                .flat_map(|named| named.pass.texture_registrations())
            {
                let Some(image) = registration.texture().vulkan_inner().image() else {
                    continue;
                };
                if let Some(layout_landed_in) = recorded.layout_each_image_landed_in.get(&image) {
                    registration.update_layout(*layout_landed_in);
                }
            }
        });
        Ok(GraphicsBatchSubmitted {
            submitting,
            copies_before_are_timed_apart: marks.after_the_leading_copies,
            writes,
        })
    }

    /// A slot of each raster pass's kernel's ring for each raster pass of
    /// `passes`, in its order, `None` for every other pass: one no running
    /// submission draws through and no earlier pass took. When a pass finds
    /// none, the running submission of a slot it looked at, to wait for.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn free_slot_for_each_raster_pass(
        &self,
        latest_submissions: &super::batch_descriptor_sets::LatestSubmissionPerBatchDescriptorSet,
        passes: &[LoweredPassNamed],
    ) -> Result<
        std::result::Result<
            Vec<Option<u32>>,
            crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot,
        >,
    > {
        use super::batch_descriptor_sets::DescriptorSetsLookedOver;
        let mut slots: Vec<Option<u32>> = Vec::with_capacity(passes.len());
        let mut taken: Vec<(usize, u32)> = Vec::new();
        for named in passes {
            let LoweredPass::Raster(raster) = &named.pass else {
                slots.push(None);
                continue;
            };
            let kernel = raster.draw_bindings.kernel();
            let kernel_key = kernel.handle as usize;
            let slots_of_the_kernel = kernel.descriptor_sets_in_flight();
            let not_taken_by_an_earlier_pass = (0..slots_of_the_kernel)
                .filter(|slot| !taken.contains(&(kernel_key, *slot)))
                .map(|slot| slot as usize);
            match self.first_free_descriptor_set(
                latest_submissions,
                kernel_key,
                not_taken_by_an_earlier_pass,
            )? {
                DescriptorSetsLookedOver::Free(slot) => {
                    let slot = slot as u32;
                    taken.push((kernel_key, slot));
                    slots.push(Some(slot));
                }
                DescriptorSetsLookedOver::EveryOneRunning(running) => {
                    #[cfg(all(test, target_os = "linux"))]
                    self.graphics_batches_waiting_for_a_free_slot
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return Ok(Err(running));
                }
                DescriptorSetsLookedOver::NoneLookedAt => {
                    return Err(named.refusal_in_this_pass(Error::GpuError(format!(
                        "every slot of its kernel is taken by earlier passes of this batch; a \
                         kernel is drawn in at most {slots_of_the_kernel} passes of one batch"
                    ))));
                }
            }
        }
        Ok(Ok(slots))
    }

    /// Submit a recorded batch of graphics draws, signaling each of
    /// `completions_signaled` once it has completed, and held back behind the
    /// timeline a test set where it set one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn submit_the_graphics_batch(
        &self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        completions_signaled: &[SurfaceCompletionSignaled],
    ) -> Result<()> {
        let signals: Vec<_> = completions_signaled
            .iter()
            .map(|signaled| {
                (
                    signaled.completion_timeline.timeline().as_ref(),
                    signaled.value,
                )
            })
            .collect();
        #[cfg(all(test, target_os = "linux"))]
        let held_back = self.graphics_batch_held_back_until.lock().take();
        #[cfg(all(test, target_os = "linux"))]
        let wait = held_back
            .as_ref()
            .map(|held_back| (held_back.timeline.as_ref(), held_back.value));
        #[cfg(not(all(test, target_os = "linux")))]
        let wait: Option<(&crate::vulkan::rhi::HostVulkanTimelineSemaphore, u64)> = None;
        let submitted = if wait.is_none() && signals.is_empty() {
            recorder.submit()
        } else {
            recorder
                .host_inner_mut()
                .submit_waiting_and_signaling_timelines(wait, &signals)
        };
        #[cfg(all(test, target_os = "linux"))]
        if submitted.is_ok() {
            self.graphics_batches_submitted
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        submitted
    }

    /// How many batches of graphics draws this context has submitted.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn graphics_batches_submitted(&self) -> usize {
        self.graphics_batches_submitted
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times a batch of graphics draws of this context went to wait
    /// for a free slot of a kernel it draws.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn graphics_batches_waiting_for_a_free_slot(&self) -> usize {
        self.graphics_batches_waiting_for_a_free_slot
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold the next batch of graphics draws back on the GPU until `timeline`
    /// reaches `value`: it is submitted as any batch is, and runs once the
    /// test signals the timeline.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn hold_the_next_graphics_batch_back_until(
        &self,
        timeline: Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.graphics_batch_held_back_until.lock() =
            Some(super::BatchHeldBackUntil { timeline, value });
    }

    /// The lock every batch of graphics draws stages, records and submits
    /// under, held: no batch stages a binding or records while the caller
    /// keeps it.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn hold_every_graphics_draw(
        &self,
    ) -> parking_lot::MutexGuard<
        '_,
        super::batch_descriptor_sets::LatestSubmissionPerBatchDescriptorSet,
    > {
        self.latest_submission_per_graphics_descriptor_set.lock()
    }
}

/// When a batch of graphics draws was handed to the queue, and whether its
/// copies before the draws hold a GPU timing of their own.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) struct GraphicsBatchSubmitted {
    pub(super) submitting: std::time::Instant,
    pub(super) copies_before_are_timed_apart: bool,
    /// The surfaces the batch writes, and the completion each signals.
    pub(super) writes: super::graphics_batches_in_flight::SurfacesAGraphicsBatchWrites,
}
