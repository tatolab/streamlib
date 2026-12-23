// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which submission last recorded through each descriptor set a batch of compute dispatches or
//! graphics draws records through, so a batch records through a set only once the GPU is done
//! with it: a set, and what is staged on it, is rewritten for the next recording through it.
//! Every wait a batch makes on a submission is bounded, here.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::GpuContext;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    HasAReservedWriteSubmitted, SurfaceCompletionSignaled, SurfaceCompletionTimeline,
};
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot;

/// The longest any wait on a batch's submission lasts: a batch's wait for a
/// free descriptor set, a graphics batch's own wait, a geometry refill waiting
/// for the draws reading it, and holds let go of with a context. A submission
/// running longer is taken for a hung GPU, and the wait is refused by name.
/// The span a reader on another device waits for a producer's write.
pub(crate) const LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION: std::time::Duration =
    streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE;

/// One wait on a batch's submission, made of as many blocking calls as it takes, the bound on it
/// running over them all.
pub(crate) struct BoundedWaitOnASubmission {
    began: std::time::Instant,
    longest_wait: std::time::Duration,
}

impl BoundedWaitOnASubmission {
    /// How long the wait may still last.
    pub(super) fn left(&self) -> std::time::Duration {
        self.longest_wait.saturating_sub(self.began.elapsed())
    }
}

/// The latest queue submission that recorded through each descriptor set of each kernel a
/// batch records through, keyed by the kernel's handle and the set's index, and each set a
/// batch recording outside the lock reserved, until it is submitted or let go of, with what
/// has that batch submitted.
#[derive(Default)]
pub(crate) struct LatestSubmissionPerBatchDescriptorSet {
    latest: HashMap<(usize, usize), HostVulkanQueueSubmissionsSnapshot>,
    reserved: HashMap<(usize, usize), Weak<dyn HasAReservedWriteSubmitted>>,
}

impl LatestSubmissionPerBatchDescriptorSet {
    /// Note `submission` as the latest to record through `descriptor_set`, which a
    /// reservation of it then no longer holds.
    pub(super) fn note_a_submission_through(
        &mut self,
        descriptor_set: (usize, usize),
        submission: HostVulkanQueueSubmissionsSnapshot,
    ) {
        self.latest.insert(descriptor_set, submission);
        self.reserved.remove(&descriptor_set);
    }

    /// Reserve `descriptor_set` for a batch recording through it outside the lock, which
    /// `submits_the_batch` has submitted.
    pub(super) fn reserve(
        &mut self,
        descriptor_set: (usize, usize),
        submits_the_batch: Weak<dyn HasAReservedWriteSubmitted>,
    ) {
        self.reserved.insert(descriptor_set, submits_the_batch);
    }

    /// Let go of the reservation of each of `descriptor_sets`, whose batch was never submitted.
    pub(super) fn let_go_of_the_reservations_of(&mut self, descriptor_sets: &[(usize, usize)]) {
        for descriptor_set in descriptor_sets {
            self.reserved.remove(descriptor_set);
        }
    }
}

/// Every batch descriptor set in use: the lock a batch picks its sets under, and the wake of a
/// batch waiting for a set another batch reserved.
#[derive(Default)]
pub(super) struct BatchDescriptorSetsInUse {
    latest_submissions: parking_lot::Mutex<LatestSubmissionPerBatchDescriptorSet>,
    a_reservation_was_let_go: parking_lot::Condvar,
    #[cfg(all(test, target_os = "linux"))]
    waits_for_a_reserved_write: std::sync::atomic::AtomicU64,
}

impl BatchDescriptorSetsInUse {
    /// The lock every batch picks its sets, and submits through them, under.
    pub(super) fn lock(&self) -> LockedLatestSubmissions<'_> {
        self.latest_submissions.lock()
    }

    /// Wake every batch waiting for a reserved set, once a reservation was submitted or let
    /// go of.
    pub(super) fn tell_a_reservation_was_let_go(&self) {
        self.a_reservation_was_let_go.notify_all();
    }
}

/// The lock over a [`LatestSubmissionPerBatchDescriptorSet`], held while a batch picks its
/// sets and while it submits through them.
pub(crate) type LockedLatestSubmissions<'lock> =
    parking_lot::MutexGuard<'lock, LatestSubmissionPerBatchDescriptorSet>;

/// What a batch waits for before it looks again whether it may be submitted.
pub(super) enum WhatABatchWaitsFor {
    /// The running submission that completes first among those recording through the sets
    /// it looked at.
    ARunningSubmission(HostVulkanQueueSubmissionsSnapshot),
    /// A set reserved by a batch recording through it outside the lock, to be submitted or
    /// let go of; what has it submitted.
    AReservedSet(Weak<dyn HasAReservedWriteSubmitted>),
    /// The writes reserved on the completion timeline of a surface it reads or writes, to be
    /// submitted ahead of it.
    TheWritesReservedOn(Arc<SurfaceCompletionTimeline>),
}

/// The first of `touched`, the completion timelines of the surfaces a submission reads or
/// writes, a write is reserved on: waited for before the submission is made.
pub(super) fn writes_reserved_on_one_of<'timeline>(
    touched: impl IntoIterator<Item = &'timeline Arc<SurfaceCompletionTimeline>>,
) -> Option<WhatABatchWaitsFor> {
    writes_reserved_besides_on_one_of(&[], touched)
}

/// [`writes_reserved_on_one_of`] for a submission of the compile that reserved each of `ours`,
/// which it does not wait for.
pub(super) fn writes_reserved_besides_on_one_of<'timeline>(
    ours: &[SurfaceCompletionSignaled],
    touched: impl IntoIterator<Item = &'timeline Arc<SurfaceCompletionTimeline>>,
) -> Option<WhatABatchWaitsFor> {
    touched
        .into_iter()
        .find(|completion_timeline| completion_timeline.a_write_is_reserved_besides(ours))
        .map(|completion_timeline| {
            WhatABatchWaitsFor::TheWritesReservedOn(Arc::clone(completion_timeline))
        })
}

/// What looking over some of a kernel's descriptor sets found.
pub(super) enum DescriptorSetsLookedOver {
    /// The first set looked at that no running submission records through and no batch
    /// reserved.
    Free(usize),
    /// Every set looked at is in use: the running submission that completes first, where
    /// one runs, else a reservation.
    EveryOneInUse(WhatABatchWaitsFor),
    /// No set was looked at.
    NoneLookedAt,
}

impl GpuContext {
    /// The submission that last recorded through `descriptor_set`, while it still runs.
    pub(super) fn running_submission_through(
        &self,
        latest_submissions: &LatestSubmissionPerBatchDescriptorSet,
        descriptor_set: (usize, usize),
    ) -> Result<Option<HostVulkanQueueSubmissionsSnapshot>> {
        match latest_submissions.latest.get(&descriptor_set) {
            Some(latest)
                if !self
                    .device
                    .inner
                    .every_queue_submission_in_snapshot_has_completed(latest)? =>
            {
                Ok(Some(*latest))
            }
            _ => Ok(None),
        }
    }

    /// The first of `kernel_key`'s `descriptor_sets` no running submission records through and
    /// no batch reserved, or, with every one in use, what to wait for: the running submission
    /// that completes first, where one runs, else a reservation.
    pub(super) fn first_free_descriptor_set(
        &self,
        latest_submissions: &LatestSubmissionPerBatchDescriptorSet,
        kernel_key: usize,
        descriptor_sets: impl IntoIterator<Item = usize>,
    ) -> Result<DescriptorSetsLookedOver> {
        let mut running_first: Option<HostVulkanQueueSubmissionsSnapshot> = None;
        let mut submits_a_batch_reserving_one = None;
        for set in descriptor_sets {
            if let Some(submits_the_batch) = latest_submissions.reserved.get(&(kernel_key, set)) {
                submits_a_batch_reserving_one.get_or_insert(submits_the_batch);
                continue;
            }
            match self.running_submission_through(latest_submissions, (kernel_key, set))? {
                Some(running) => {
                    running_first = Some(match running_first {
                        Some(running_before) => running_before.the_one_completing_first(&running),
                        None => running,
                    });
                }
                None => return Ok(DescriptorSetsLookedOver::Free(set)),
            }
        }
        Ok(match (running_first, submits_a_batch_reserving_one) {
            (Some(running), _) => DescriptorSetsLookedOver::EveryOneInUse(
                WhatABatchWaitsFor::ARunningSubmission(running),
            ),
            (None, Some(submits_the_batch)) => DescriptorSetsLookedOver::EveryOneInUse(
                WhatABatchWaitsFor::AReservedSet(Weak::clone(submits_the_batch)),
            ),
            (None, None) => DescriptorSetsLookedOver::NoneLookedAt,
        })
    }

    /// The longest a wait on a batch's submission lasts:
    /// [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`], or the bound a test set.
    pub(crate) fn longest_a_wait_on_a_batchs_submission(&self) -> std::time::Duration {
        #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
        if let Some(longest_wait) = *self.longest_a_wait_on_a_batchs_submission_a_test_set.lock() {
            return longest_wait;
        }
        LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION
    }

    /// A wait on a batch's submission begun now, lasting at most
    /// [`Self::longest_a_wait_on_a_batchs_submission`].
    pub(crate) fn begin_a_wait_on_a_batchs_submission(&self) -> BoundedWaitOnASubmission {
        BoundedWaitOnASubmission {
            began: std::time::Instant::now(),
            longest_wait: self.longest_a_wait_on_a_batchs_submission(),
        }
    }

    /// Have every later wait on a batch's submission last at most
    /// `longest_wait`, or [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`] again for
    /// `None`.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn wait_on_a_batchs_submission_at_most(
        &self,
        longest_wait: Option<std::time::Duration>,
    ) {
        *self.longest_a_wait_on_a_batchs_submission_a_test_set.lock() = longest_wait;
    }

    /// How many times a batch began to wait for a write reserved on a surface
    /// it reads or writes.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn waits_of_a_batch_for_a_reserved_write(&self) -> u64 {
        self.latest_submission_per_kernel_descriptor_set
            .waits_for_a_reserved_write
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Block until every queue submission `submission` names has completed,
    /// counted as a stall, or until `waiting`, the wait this is part of,
    /// reaches its bound: refused then, naming `what_waited`.
    pub(crate) fn wait_for_a_batchs_submission_before(
        &self,
        submission: &GpuQueueSubmissionsSnapshot,
        what_waited: &str,
        waiting: &BoundedWaitOnASubmission,
    ) -> Result<()> {
        let left = waiting.left();
        let completed = !left.is_zero()
            && self
                .device
                .inner
                .wait_for_queue_submissions_blocking_counted_at_most(
                    submission.vulkan_queue_submissions(),
                    left,
                    format_args!("{what_waited}"),
                )?;
        if completed {
            return Ok(());
        }
        let longest_wait = waiting.longest_wait;
        Err(Error::GpuError(format!(
            "{what_waited} waited {longest_wait:?} for GPU work it \
             depends on, which had not completed by then; the GPU is taken for hung"
        )))
    }

    /// Lock `sets_in_use` once `pick` finds nothing a batch waits for before its submission,
    /// handing back what it picked, the sets it records through among it. When `pick` names a
    /// running submission instead, wait for it with the lock let go, counted as `waiting_for`, and
    /// pick again; when it names a reserved set, have the batch reserving it submitted with the
    /// lock let go, wait until a reservation is submitted or let go of, and pick again; when it
    /// names the writes reserved on a surface, have them submitted with the lock let go, wait
    /// until they are, and pick again. Every wait together lasts at most
    /// [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`].
    pub(super) fn lock_once_the_batch_may_be_submitted<'lock, Picked>(
        &self,
        sets_in_use: &'lock BatchDescriptorSetsInUse,
        waiting_for: &str,
        mut pick: impl FnMut(
            &LatestSubmissionPerBatchDescriptorSet,
        ) -> Result<std::result::Result<Picked, WhatABatchWaitsFor>>,
    ) -> Result<(LockedLatestSubmissions<'lock>, Picked)> {
        let waiting = self.begin_a_wait_on_a_batchs_submission();
        let mut locked = sets_in_use.lock();
        let mut had_submitted: Option<Weak<dyn HasAReservedWriteSubmitted>> = None;
        loop {
            match pick(&locked)? {
                Ok(picked) => return Ok((locked, picked)),
                Err(WhatABatchWaitsFor::ARunningSubmission(running)) => {
                    drop(locked);
                    self.wait_for_a_batchs_submission_before(
                        &GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(running),
                        waiting_for,
                        &waiting,
                    )?;
                    locked = sets_in_use.lock();
                }
                // Asked with the lock let go, so the reservation may be let go of meanwhile:
                // looked for again before it is waited for.
                Err(WhatABatchWaitsFor::AReservedSet(submits_the_batch))
                    if !had_submitted
                        .as_ref()
                        .is_some_and(|asked| Weak::ptr_eq(asked, &submits_the_batch)) =>
                {
                    drop(locked);
                    if let Some(submits_the_batch) = submits_the_batch.upgrade() {
                        submits_the_batch.have_the_reserved_write_submitted_now();
                    }
                    had_submitted = Some(submits_the_batch);
                    locked = sets_in_use.lock();
                }
                Err(WhatABatchWaitsFor::AReservedSet(_)) => {
                    if sets_in_use
                        .a_reservation_was_let_go
                        .wait_for(&mut locked, waiting.left())
                        .timed_out()
                    {
                        let longest_wait = waiting.longest_wait;
                        return Err(Error::GpuError(format!(
                            "{waiting_for} waited {longest_wait:?} for a descriptor set another \
                             batch reserved, which it neither submitted nor let go of by then"
                        )));
                    }
                }
                Err(WhatABatchWaitsFor::TheWritesReservedOn(completion_timeline)) => {
                    drop(locked);
                    #[cfg(all(test, target_os = "linux"))]
                    sets_in_use
                        .waits_for_a_reserved_write
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    completion_timeline
                        .have_the_reserved_writes_submitted_within(waiting.left())?;
                    locked = sets_in_use.lock();
                }
            }
        }
    }
}
