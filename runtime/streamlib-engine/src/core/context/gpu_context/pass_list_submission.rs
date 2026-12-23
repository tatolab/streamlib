// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::batch_descriptor_sets::writes_reserved_besides_on_one_of;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::pass_lists_on_the_compute_queue::submissions_that_used_what_these_use;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::pass_lowering::LoweredPassNamed;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::render_graph_compile::RenderGraphCompilesKept;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::values_reserved_by_a_pass_list::ReservedAheadOfALoneSubmission;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, SurfaceCompletionTimeline, hold_readers_back_while_submitting,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::vulkan::rhi::{
    RewritesHeldBackWhileSubmitting, RewritesUnderWayAtASubmission,
    hold_rewrites_back_while_submitting,
};

/// The completion timeline of each surface `passes` read or write, once for
/// each access.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn completion_timelines_touched_by(
    passes: &[LoweredPassNamed],
) -> impl Iterator<Item = &Arc<SurfaceCompletionTimeline>> {
    passes.iter().flat_map(|named| {
        named
            .accesses
            .iter()
            .filter_map(|access| access.resource().completion_timeline())
    })
}

/// How long one pass list took on the CPU up to its submit, and how long its
/// reply then waited on the GPU. The GPU's own times on its passes are
/// [`PassListGpuTimes`](super::PassListGpuTimes), read once its submission
/// completes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, PartialEq)]
pub struct PassListTimes {
    /// The CPU's time from the start of the list's recording until it hands
    /// the recording to the queue, which the wire carries as
    /// `cpu_ms_through_the_submit`.
    pub cpu_time_until_the_submit: std::time::Duration,
    /// The CPU's time from just before the submit call until the list is
    /// answered, on both paths: the submit itself, the layouts published and,
    /// for a list handed off at its submit, nothing more; for one waited on,
    /// the GPU's own execution too, whatever the queue held ahead of it and
    /// waking this thread.
    pub gpu_wait: std::time::Duration,
    /// Of `gpu_wait`, how long this thread was blocked on the GPU's work:
    /// nothing for a list handed off at its submit.
    pub blocked_on_the_gpu: std::time::Duration,
}

impl GpuContext {
    /// Refuse a pass of `passes` whose kernel the passes before it already
    /// run through every slot of its descriptor ring, naming the pass.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn refuse_a_kernel_run_past_its_ring(passes: &[LoweredPassNamed]) -> Result<()> {
        let mut passes_of_each_kernel: HashMap<usize, u32> = HashMap::new();
        for named in passes {
            let Some((kernel_key, slots)) = named.pass.kernel_and_its_ring() else {
                continue;
            };
            let passes_of_the_kernel = passes_of_each_kernel.entry(kernel_key).or_insert(0);
            *passes_of_the_kernel += 1;
            if *passes_of_the_kernel > slots {
                return Err(named.refusal_in_this_pass(Error::GpuError(format!(
                    "its kernel runs in {passes_of_the_kernel} passes of this batch, and holds \
                     {slots} slots of its descriptor ring; a kernel runs in at most {slots} \
                     passes of one batch, each through a slot of its own"
                ))));
            }
        }
        Ok(())
    }

    /// Begin `recorder`, then record `passes` into it and submit it while
    /// holding `latest_submission_per_kernel_descriptor_set`, once every
    /// descriptor set its raster and compute passes record through is free and
    /// every write reserved of a surface it reads or writes was submitted,
    /// except those `reserved` its compile's; the list signals the values it
    /// reserved itself. The lock is let go before the caller waits on the
    /// submission.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn record_and_submit_the_passes(
        &self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        reserved: ReservedAheadOfALoneSubmission<'_>,
    ) -> Result<PassListSubmitted> {
        // Planned before the lock is taken, so no other list waits on it, and
        // brought up to date under it; one refused is planned again there, for
        // a surface it found never written may have been written since.
        let planned = self.plan_the_passes(passes, compiles_kept);
        // Begun outside the shared lock. A pooled recorder's submission has
        // completed, so the fence begin() retires is already signaled: one
        // whose wait failed is held until its submission completes, never
        // pooled. From here on every early return closes the recording, or the
        // next begin() refuses.
        recorder.begin()?;
        let (mut latest_submissions, slots, planned, timed_passes_in_the_order_marked) = self
            .lock_once_the_batch_may_be_submitted(
                &self.latest_submission_per_kernel_descriptor_set,
                "a batch of passes waiting for a free slot of a kernel it runs",
                |latest_submissions| {
                    if let Some(reserved_besides) = writes_reserved_besides_on_one_of(
                        reserved.by_its_compile,
                        completion_timelines_touched_by(passes),
                    ) {
                        return Ok(Err(reserved_besides));
                    }
                    Ok(
                        match self.free_slot_for_each_pass(latest_submissions, passes)? {
                            SlotsOfTheRingsLookedOver::Free(slots) => Ok(slots),
                            SlotsOfTheRingsLookedOver::InUse(waits_for) => Err(waits_for),
                        },
                    )
                },
            )
            .and_then(|(locked, slots)| {
                let planned = match planned {
                    Ok(mut planned) => {
                        self.bring_the_plan_up_to_date(
                            &mut planned,
                            passes,
                            compiles_kept,
                            &HashMap::new(),
                        )?;
                        planned
                    }
                    Err(_) => self.plan_the_passes(passes, compiles_kept)?,
                };
                let timed_in_the_order_marked = planned.record(recorder, passes, &slots)?;
                Ok((locked, slots, planned, timed_in_the_order_marked))
            })
            .inspect_err(|_| recorder.abort_recording())?;
        // Taken under the lock every batch submits under, so each surface's
        // values rise in the queue's submission order.
        let mut writes =
            super::pass_lists_in_flight::SurfacesAPassListWrites::of_the_passes(passes)
                .inspect_err(|_| recorder.abort_recording())?;
        if let Some(by_itself) = reserved.by_itself {
            for signaled in &mut writes.completions_signaled {
                if let Some(value) = by_itself.value_on(&signaled.completion_timeline) {
                    signaled.value = value;
                }
            }
        }
        // One boundary before the submit: the GPU may start on the recording
        // before the submit returns, so all of its execution falls after it.
        let submitting = std::time::Instant::now();
        // A reader of a written surface's latest write is held back from here
        // until the batch's values and layouts are recorded, so it never pairs
        // a write the queue has taken with the value or layout before it.
        let completions_being_submitted =
            hold_readers_back_while_submitting(&writes.completions_signaled)
                .inspect_err(|_| recorder.abort_recording())?;
        // A helper's rewrite of a tensor the batch binds begins either before
        // this, and the batch sees it, or once the batch is noted, and waits.
        let rewrites_held_back =
            hold_rewrites_of_tensors_back(tensors_another_process_may_import_bound_by(passes));
        self.submit_the_recorded_pass_list(
            recorder,
            passes,
            &writes.completions_signaled,
            &rewrites_held_back,
        )?;
        let this_submission = recorder.latest_submission();
        let rewrites_under_way =
            self.note_the_tensors_bound_were_submitted(rewrites_held_back, this_submission);
        for (named, slot) in passes.iter().zip(&slots) {
            if let (Some((kernel_key, _)), Some(slot)) = (named.pass.kernel_and_its_ring(), slot) {
                latest_submissions
                    .note_a_submission_through((kernel_key, *slot as usize), this_submission);
            }
        }
        // Published between the submit and the wait: once the queue has taken
        // the recording the transitions are the GPU's, so a wait that fails
        // must not leave the tracked layouts describing a state the hardware
        // has already left. Per registration, so every one naming one image
        // learns where it landed.
        completions_being_submitted.note_they_were_submitted_once(|| {
            planned.publish_the_states_it_leaves(&this_submission)
        });
        Ok(PassListSubmitted {
            submitting,
            writes,
            timed_passes_in_the_order_marked,
            tensors_being_rewritten:
                surface_ids_naming_a_tensor_being_rewritten_among_those_bound_by(
                    passes,
                    &rewrites_under_way,
                ),
        })
    }

    /// Note `submission`, just handed to the queue, on each tensor held back
    /// for it, and answer the rewrites it found under way.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn note_the_tensors_bound_were_submitted<'tensors>(
        &self,
        rewrites_held_back: RewritesHeldBackWhileSubmitting<'tensors>,
        submission: crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot,
    ) -> RewritesUnderWayAtASubmission<'tensors> {
        #[cfg(test)]
        if let Some(run_once_submitted) = self.pass_list_submitted_hook.lock().take() {
            run_once_submitted();
        }
        rewrites_held_back.note_they_were_submitted_as(
            crate::core::rhi::GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(submission),
        )
    }

    /// A slot of each raster or compute pass's kernel's ring for each such
    /// pass of `passes`, in its order, `None` for a copy: one no running
    /// submission records through, no batch reserved and no earlier pass
    /// took. When a pass finds none, what to wait for before looking again.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn free_slot_for_each_pass(
        &self,
        latest_submissions: &super::batch_descriptor_sets::LatestSubmissionPerBatchDescriptorSet,
        passes: &[LoweredPassNamed],
    ) -> Result<SlotsOfTheRingsLookedOver> {
        use super::batch_descriptor_sets::DescriptorSetsLookedOver;
        let mut slots: Vec<Option<u32>> = Vec::with_capacity(passes.len());
        let mut taken: Vec<(usize, u32)> = Vec::new();
        for named in passes {
            let Some((kernel_key, slots_of_the_kernel)) = named.pass.kernel_and_its_ring() else {
                slots.push(None);
                continue;
            };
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
                DescriptorSetsLookedOver::EveryOneInUse(waits_for) => {
                    #[cfg(all(test, target_os = "linux"))]
                    self.batches_waiting_for_a_free_slot
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return Ok(SlotsOfTheRingsLookedOver::InUse(waits_for));
                }
                DescriptorSetsLookedOver::NoneLookedAt => {
                    return Err(named.refusal_in_this_pass(Error::GpuError(format!(
                        "every slot of its kernel is taken by earlier passes of this batch; a \
                         kernel runs in at most {slots_of_the_kernel} passes of one batch"
                    ))));
                }
            }
        }
        Ok(SlotsOfTheRingsLookedOver::Free(slots))
    }

    /// Submit a recorded batch of passes, signaling each of
    /// `completions_signaled` once it has completed, and held back behind the
    /// timeline a test set where it set one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn submit_the_recorded_pass_list(
        &self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        completions_signaled: &[SurfaceCompletionSignaled],
        rewrites_held_back: &RewritesHeldBackWhileSubmitting<'_>,
    ) -> Result<()> {
        let signals = the_timelines_signaled(completions_signaled);
        let held_back = self.the_hold_a_pass_list_is_submitted_behind(passes);
        let wait = held_back.wait();
        let recorder = recorder.host_inner_mut();
        let used_before_by = if recorder.submits_to_the_compute_queue() {
            submissions_that_used_what_these_use(passes, rewrites_held_back)
        } else {
            Default::default()
        };
        let submitted = recorder.submit_a_pass_list(wait, &signals, &used_before_by);
        if submitted.is_ok() {
            self.count_a_pass_list_submitted(passes);
        }
        submitted
    }

    /// What a test holds the pass list of `passes` back behind on the GPU: a
    /// list running a compute pass only while a test holds every compute
    /// batch back, any other only behind the next graphics hold. Nothing
    /// outside the engine's own tests.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn the_hold_a_pass_list_is_submitted_behind(
        &self,
        passes: &[LoweredPassNamed],
    ) -> PassListHeldBack {
        #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
        {
            let held_back = match self.compute_batches_held_back_until.lock().as_ref() {
                Some(held_back) if runs_a_compute_pass(passes) => Some(super::BatchHeldBackUntil {
                    timeline: Arc::clone(&held_back.timeline),
                    value: held_back.value,
                }),
                _ if runs_a_compute_pass(passes) => None,
                _ => self.pass_list_held_back_until.lock().take(),
            };
            PassListHeldBack(held_back)
        }
        #[cfg(not(all(test, any(target_os = "linux", target_os = "macos"))))]
        {
            let _ = passes;
            PassListHeldBack(())
        }
    }

    /// Count the pass list of `passes` submitted, by whether it runs a
    /// compute pass, in the engine's own tests.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn count_a_pass_list_submitted(&self, passes: &[LoweredPassNamed]) {
        #[cfg(all(test, target_os = "linux"))]
        {
            let submitted_count = if runs_a_compute_pass(passes) {
                &self.compute_batches_submitted
            } else {
                &self.graphics_batches_submitted
            };
            submitted_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        #[cfg(not(all(test, target_os = "linux")))]
        let _ = passes;
    }

    /// How many pass lists running no compute pass this context has
    /// submitted: lists of draws, copies and mip-chain fills.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn graphics_batches_submitted(&self) -> usize {
        self.graphics_batches_submitted
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times a batch of passes of this context, of draws or
    /// dispatches, went to wait for a free slot of a kernel it runs.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn batches_waiting_for_a_free_slot(&self) -> usize {
        self.batches_waiting_for_a_free_slot
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many pass lists of a compile were recorded again at their submit,
    /// whose barriers no longer held for the state an image it found was in.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn pass_lists_recorded_again(&self) -> usize {
        self.pass_lists_recorded_again
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold the next batch of graphics draws back on the GPU until `timeline`
    /// reaches `value`: it is submitted as any batch is, and runs once the
    /// test signals the timeline.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn hold_the_next_pass_list_back_until(
        &self,
        timeline: Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.pass_list_held_back_until.lock() =
            Some(super::BatchHeldBackUntil { timeline, value });
    }

    /// The lock every batch of passes, raster and compute alike, picks its
    /// descriptor-set slots, records and submits under, held: no batch
    /// records while the caller keeps it.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn hold_the_lock_every_pass_list_submits_under(
        &self,
    ) -> super::batch_descriptor_sets::LockedLatestSubmissions<'_> {
        self.latest_submission_per_kernel_descriptor_set.lock()
    }
}

/// Each storage buffer a pass of `passes` binds that another process may
/// import.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn tensors_another_process_may_import_bound_by(
    passes: &[LoweredPassNamed],
) -> impl Iterator<Item = &crate::core::rhi::Buffer> {
    passes
        .iter()
        .flat_map(|named| named.pass.storage_buffers_bound())
        .filter(|buffer| buffer.may_cross_a_process())
}

/// Hold every helper's rewrite of each of `tensors` back until the submission
/// binding them is noted or refused.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn hold_rewrites_of_tensors_back<'tensors>(
    tensors: impl IntoIterator<Item = &'tensors crate::core::rhi::Buffer>,
) -> RewritesHeldBackWhileSubmitting<'tensors> {
    hold_rewrites_back_while_submitting(
        tensors
            .into_iter()
            .map(|tensor| tensor.host_inner().batches_and_rewrites()),
    )
}

/// The surface ids, from `rewrites_under_way`, of the tensors `passes` bind.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn surface_ids_naming_a_tensor_being_rewritten_among_those_bound_by(
    passes: &[LoweredPassNamed],
    rewrites_under_way: &RewritesUnderWayAtASubmission<'_>,
) -> Vec<std::sync::Arc<str>> {
    tensors_another_process_may_import_bound_by(passes)
        .flat_map(|tensor| {
            rewrites_under_way.surface_ids_of(tensor.host_inner().batches_and_rewrites())
        })
        .cloned()
        .collect()
}

/// Whether a pass of `passes` is a compute pass.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) fn runs_a_compute_pass(passes: &[LoweredPassNamed]) -> bool {
    passes
        .iter()
        .any(|named| matches!(named.pass, super::pass_lowering::LoweredPass::Compute(_)))
}

/// The timeline of each of `completions_signaled`, with the value a
/// submission signals on it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn the_timelines_signaled(
    completions_signaled: &[SurfaceCompletionSignaled],
) -> Vec<(&crate::vulkan::rhi::HostVulkanTimelineSemaphore, u64)> {
    completions_signaled
        .iter()
        .map(|signaled| {
            (
                signaled.completion_timeline.timeline().as_ref(),
                signaled.value,
            )
        })
        .collect()
}

/// What a test holds a pass list back behind on the GPU, from
/// [`GpuContext::the_hold_a_pass_list_is_submitted_behind`].
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) struct PassListHeldBack(Option<super::BatchHeldBackUntil>);
/// Nothing holds a pass list back outside the engine's own tests.
#[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
pub(super) struct PassListHeldBack(());

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl PassListHeldBack {
    /// The timeline the list waits on, with the value it waits for.
    pub(super) fn wait(&self) -> Option<(&crate::vulkan::rhi::HostVulkanTimelineSemaphore, u64)> {
        #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
        {
            self.0
                .as_ref()
                .map(|held_back| (held_back.timeline.as_ref(), held_back.value))
        }
        #[cfg(not(all(test, any(target_os = "linux", target_os = "macos"))))]
        {
            None
        }
    }
}

/// What looking for a slot of its kernel's ring for each pass of a batch
/// found.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) enum SlotsOfTheRingsLookedOver {
    /// A free slot for each raster or compute pass, in its order, `None` for
    /// any other.
    Free(Vec<Option<u32>>),
    /// A pass found every slot of its kernel's ring in use, and what the
    /// batch waits for before looking again.
    InUse(super::batch_descriptor_sets::WhatABatchWaitsFor),
}

/// When a pass list was handed to the queue, and what it writes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) struct PassListSubmitted {
    pub(super) submitting: std::time::Instant,
    /// The surfaces the batch writes, and the completion each signals.
    pub(super) writes: super::pass_lists_in_flight::SurfacesAPassListWrites,
    /// The place among the list's timed passes of the pass each GPU timestamp
    /// mark follows.
    pub(super) timed_passes_in_the_order_marked: Vec<usize>,
    /// Surface ids of the bound tensors a helper was rewriting when the list
    /// was submitted.
    pub(super) tensors_being_rewritten: Vec<std::sync::Arc<str>>,
}
