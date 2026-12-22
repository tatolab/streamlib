// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A submission writing registered surfaces outside a pass list — a
//! surface-export staging copy, a color conversion, a ray-tracing trace, a
//! texture acquired back from a helper that released it — signaling each
//! written surface's completion timeline as a batch of passes does, under the
//! same lock and in the same order.

use super::*;

use super::batch_descriptor_sets::writes_reserved_on_one_of;
use super::pass_lists_in_flight::SurfacesAPassListWrites;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, SurfaceCompletionTimeline, hold_readers_back_while_submitting,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// What a submission writing registered surfaces outside a pass list waits on
/// before the GPU runs it, and each timeline value it signals once it has
/// completed: the value its caller signals of its own, then the completion of
/// each surface it writes.
pub(crate) struct WaitAndSignalsOfAWrite<'submission> {
    pub(crate) wait: Option<(&'submission HostVulkanTimelineSemaphore, u64)>,
    pub(crate) signals: &'submission [(&'submission HostVulkanTimelineSemaphore, u64)],
}

/// The completion a submission writing registered textures outside a pass
/// list signaled on each texture it wrote that carries a completion timeline.
pub(crate) struct CompletionsOfAWrite {
    completions_signaled: Vec<SurfaceCompletionSignaled>,
}

impl CompletionsOfAWrite {
    /// The value the submission signaled on `registration`'s completion
    /// timeline; `None` for a texture it did not write, or one carrying no
    /// completion timeline.
    pub(crate) fn completion_value_signaled_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        let completion_timeline = registration.completion_timeline()?;
        self.completions_signaled
            .iter()
            .find(|signaled| signaled.is_on(completion_timeline))
            .map(|signaled| signaled.value)
    }
}

impl GpuContext {
    /// Run `note_what_it_writes`, then `submit`, each handed `submitter`,
    /// under the lock every batch of passes submits under, so each completion
    /// value the submission signals rises in the queue's order with the
    /// batches'; then, still under it, `publish_the_layouts_the_writes_leave`,
    /// handed what was noted and what was submitted, and only after that
    /// record each value as the latest write of its surface. A reader of the
    /// latest write of a surface the submission writes is held back from its
    /// submit until both are recorded, so it never pairs the write with the
    /// value or layout before it. `submit` is handed `extra_signal` first
    /// among the timeline values it signals, and submits them once whenever it
    /// answers `Ok`, with what it submitted. A refused noting or submit
    /// records no value. A write reserved on one of `touched`, the completion
    /// timelines of the surfaces it reads or writes, is submitted ahead of it,
    /// or the submission is refused by name.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn submit_a_write_outside_a_pass_list<Submitter, Noted, Submitted>(
        &self,
        submitter: &mut Submitter,
        touched: &[&Arc<SurfaceCompletionTimeline>],
        note_what_it_writes: impl FnOnce(&mut Submitter, &mut SurfacesAPassListWrites) -> Result<Noted>,
        extra_signal: Option<(&HostVulkanTimelineSemaphore, u64)>,
        submit: impl FnOnce(&mut Submitter, &Noted, WaitAndSignalsOfAWrite<'_>) -> Result<Submitted>,
        publish_the_layouts_the_writes_leave: impl FnOnce(&Noted, &Submitted),
    ) -> Result<(Noted, Submitted, SurfacesAPassListWrites)> {
        #[cfg(all(test, target_os = "linux"))]
        let thread_held = self.hold_of_the_write_about_to_be_submitted();
        #[cfg(all(test, target_os = "linux"))]
        if let Some(thread_held) = &thread_held {
            thread_held.hold_this_thread();
        }
        let (every_batch_submits_under, ()) = self.lock_once_the_batchs_descriptor_sets_are_free(
            &self.latest_submission_per_kernel_descriptor_set,
            "a submission outside a pass list",
            |_| Ok(writes_reserved_on_one_of(touched.iter().copied()).map_or(Ok(()), Err)),
        )?;
        #[cfg(all(test, target_os = "linux"))]
        if self
            .the_next_write_outside_a_pass_list_is_refused_its_noting
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Error::GpuError(
                "a test refused noting what the next write outside a pass list writes".into(),
            ));
        }
        let mut writes = SurfacesAPassListWrites::of_nothing_yet();
        let noted = note_what_it_writes(submitter, &mut writes)?;
        let completions_being_submitted =
            hold_readers_back_while_submitting(&writes.completions_signaled)?;
        let signals: Vec<(&HostVulkanTimelineSemaphore, u64)> = extra_signal
            .into_iter()
            .chain(writes.completions_signaled.iter().map(|signaled| {
                (
                    signaled.completion_timeline.timeline().as_ref(),
                    signaled.value,
                )
            }))
            .collect();
        #[cfg(all(test, target_os = "linux"))]
        let held_back = self.write_outside_a_pass_list_held_back_until.lock().take();
        #[cfg(all(test, target_os = "linux"))]
        let wait = held_back
            .as_ref()
            .map(|held_back| (held_back.timeline.as_ref(), held_back.value));
        #[cfg(not(all(test, target_os = "linux")))]
        let wait: Option<(&HostVulkanTimelineSemaphore, u64)> = None;
        let submitted = submit(
            submitter,
            &noted,
            WaitAndSignalsOfAWrite {
                wait,
                signals: &signals,
            },
        )?;
        completions_being_submitted.note_they_were_submitted_once(|| {
            publish_the_layouts_the_writes_leave(&noted, &submitted)
        });
        drop(signals);
        drop(every_batch_submits_under);
        #[cfg(all(test, target_os = "linux"))]
        if let Some(thread_held) = &thread_held {
            thread_held.hold_this_thread();
        }
        Ok((noted, submitted, writes))
    }

    /// [`Self::submit_a_write_outside_a_pass_list`] of a submission writing
    /// each texture of `written`: `record_and_submit` records and submits it,
    /// signaling what it is handed — once, whenever it answers `Ok`, or a
    /// reader would wait for a value nothing signals — and answers what it
    /// submitted; `publish_the_layouts_the_write_leaves`, handed that, updates
    /// the layout of each texture it transitions. A texture carrying no
    /// completion timeline is signaled nothing; the caller waits for the
    /// submission before anything reads after it. `read` names the completion
    /// timeline of each surface it only reads.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn submit_a_write_of_registered_textures<Submitted>(
        &self,
        written: &[&TextureRegistration],
        read: &[&Arc<SurfaceCompletionTimeline>],
        record_and_submit: impl FnOnce(WaitAndSignalsOfAWrite<'_>) -> Result<Submitted>,
        publish_the_layouts_the_write_leaves: impl FnOnce(&Submitted),
    ) -> Result<(Submitted, CompletionsOfAWrite)> {
        let touched: Vec<&Arc<SurfaceCompletionTimeline>> = written
            .iter()
            .filter_map(|registration| registration.completion_timeline())
            .chain(read.iter().copied())
            .collect();
        let ((), submitted, writes) = self.submit_a_write_outside_a_pass_list(
            &mut (),
            &touched,
            |(), writes| {
                for registration in written {
                    writes.note_a_written_texture(registration)?;
                }
                Ok(())
            },
            None,
            |(), (), wait_and_signals| record_and_submit(wait_and_signals),
            |(), submitted| publish_the_layouts_the_write_leaves(submitted),
        )?;
        Ok((
            submitted,
            CompletionsOfAWrite {
                completions_signaled: writes.completions_signaled,
            },
        ))
    }

    /// Refuse noting what the next write outside a pass list writes, under
    /// the lock it submits under, before anything is submitted.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn refuse_noting_the_next_write_outside_a_pass_list(&self) {
        self.the_next_write_outside_a_pass_list_is_refused_its_noting
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Hold the next submission writing registered surfaces outside a pass
    /// list — a staging copy, a color conversion, a pixel buffer copied in,
    /// the barrier ahead of a trace, a ray-tracing trace, a texture acquired
    /// back — back on the GPU until `timeline` reaches
    /// `value`: it is submitted as any is, and runs once the test signals the
    /// timeline.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn hold_the_next_write_outside_a_pass_list_back_until(
        &self,
        timeline: Arc<HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.write_outside_a_pass_list_held_back_until.lock() =
            Some(BatchHeldBackUntil { timeline, value });
    }

    /// Hold the thread making the submission after the next
    /// `submissions_ahead` writing registered surfaces outside a pass list,
    /// just before it is made and once it is, before anything waits for it.
    /// Each time, the receiver answers as the thread is held, and it goes on
    /// once the sender sends, or drops.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn hold_the_thread_of_a_write_outside_a_pass_list(
        &self,
        submissions_ahead: usize,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (held, once_held) = std::sync::mpsc::channel();
        let (go_on, told_to_go_on) = std::sync::mpsc::channel();
        *self.write_outside_a_pass_list_whose_thread_is_held.lock() =
            Some(WriteWhoseThreadIsHeld {
                submissions_ahead,
                held,
                told_to_go_on,
            });
        (once_held, go_on)
    }

    /// The hold [`Self::hold_the_thread_of_a_write_outside_a_pass_list`] asked
    /// for, where the submission about to be made is the one it names.
    #[cfg(all(test, target_os = "linux"))]
    fn hold_of_the_write_about_to_be_submitted(&self) -> Option<WriteWhoseThreadIsHeld> {
        let mut asked = self.write_outside_a_pass_list_whose_thread_is_held.lock();
        if let Some(asked) = asked.as_mut()
            && asked.submissions_ahead > 0
        {
            asked.submissions_ahead -= 1;
            return None;
        }
        asked.take()
    }
}

#[cfg(all(test, target_os = "linux"))]
impl WriteWhoseThreadIsHeld {
    /// Hold this thread until the test tells it to go on.
    fn hold_this_thread(&self) {
        // Either end gone is a test that failed: nothing is left to hold for.
        let _ = self.held.send(());
        let _ = self.told_to_go_on.recv();
    }
}
