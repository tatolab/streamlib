// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Values held until the GPU work naming them has completed, then let go
//! without blocking: what a shared pool takes out of itself, and what a batch
//! of graphics draws reads.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use crate::core::rhi::{GpuDevice, GpuQueueSubmissionsSnapshot};

/// One value held until the queue submissions naming it have completed.
pub(crate) trait HeldUntilItsQueueSubmissionsComplete: Send {
    /// The submissions that must complete before it is let go; `None` while
    /// it cannot say yet, and is kept. Answering may take and keep a snapshot,
    /// so one decision asks each value once.
    fn queue_submissions_to_complete(
        &mut self,
        device: &GpuDevice,
    ) -> Option<GpuQueueSubmissionsSnapshot>;

    /// Called as it is let go, once its submissions have completed.
    fn note_it_is_let_go(&self) {}
}

/// Values of one kind, each held until the queue submissions naming it have
/// completed.
pub(crate) struct HeldUntilQueueSubmissionsComplete<Held: HeldUntilItsQueueSubmissionsComplete> {
    held: Mutex<Vec<Held>>,
    /// Names what is held in a log line.
    what_is_held: &'static str,
    /// The longest dropping this waits for the submissions naming what it
    /// still holds, leaking what they have not let go by then.
    longest_wait_when_dropped: Duration,
    device: Arc<GpuDevice>,
}

impl<Held: HeldUntilItsQueueSubmissionsComplete> HeldUntilQueueSubmissionsComplete<Held> {
    pub(crate) fn new(
        what_is_held: &'static str,
        longest_wait_when_dropped: Duration,
        device: Arc<GpuDevice>,
    ) -> Self {
        Self {
            held: Mutex::new(Vec::new()),
            what_is_held,
            longest_wait_when_dropped,
            device,
        }
    }

    /// How many values are held.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn count(&self) -> usize {
        self.held.lock().len()
    }

    /// Hold `held` until the submissions naming each have completed.
    pub(crate) fn hold(&self, held: impl IntoIterator<Item = Held>) {
        self.held.lock().extend(held);
    }

    /// Let go of at most `most` values whose submissions have completed,
    /// without blocking, and outside the lock, since letting go can free
    /// memory; answers how many. A completion that cannot be read keeps its
    /// value.
    pub(crate) fn let_go_of_the_completed(&self, most: usize) -> usize {
        let completed: Vec<Held> = {
            let mut held = self.held.lock();
            let mut taken = 0;
            held.extract_if(.., |value| {
                if taken == most {
                    return false;
                }
                let has_completed = value
                    .queue_submissions_to_complete(&self.device)
                    .is_some_and(|submissions| self.have_completed(&submissions));
                taken += usize::from(has_completed);
                has_completed
            })
            .collect()
        };
        let let_go_count = completed.len();
        for value in completed {
            value.note_it_is_let_go();
        }
        let_go_count
    }

    /// Block at most `longest_wait` for the submissions naming every value
    /// that can say which.
    pub(crate) fn wait_at_most_for_every_one(&self, longest_wait: Duration) {
        let submissions = {
            let mut held = self.held.lock();
            held.iter_mut()
                .filter_map(|value| value.queue_submissions_to_complete(&self.device))
                .fold(
                    GpuQueueSubmissionsSnapshot::default(),
                    |covering_the_others, submissions| {
                        covering_the_others.covering_both(&submissions)
                    },
                )
        };
        self.wait_at_most_for(&submissions, longest_wait);
    }

    /// Block at most `longest_wait` for `submissions`; answers whether they
    /// completed in time, logging why not.
    fn wait_at_most_for(
        &self,
        submissions: &GpuQueueSubmissionsSnapshot,
        longest_wait: Duration,
    ) -> bool {
        let waited = self
            .device
            .wait_for_every_queue_submission_in_snapshot(submissions, longest_wait);
        let completed = matches!(waited, Ok(true));
        if !completed {
            tracing::warn!(
                "the GPU work naming the {} did not complete within {longest_wait:?} ({waited:?})",
                self.what_is_held
            );
        }
        completed
    }

    fn have_completed(&self, submissions: &GpuQueueSubmissionsSnapshot) -> bool {
        self.device
            .every_queue_submission_in_snapshot_has_completed(submissions)
            .unwrap_or_else(|unreadable| {
                tracing::warn!(
                    "the GPU's queue completion could not be read, so none of the {} is let go: \
                     {unreadable}",
                    self.what_is_held
                );
                false
            })
    }
}

impl<Held: HeldUntilItsQueueSubmissionsComplete> Drop for HeldUntilQueueSubmissionsComplete<Held> {
    // Nothing lets go of these values later, so one whose submissions the
    // bounded wait did not see complete is leaked rather than freed under the
    // GPU. One that cannot say yet goes as it would anyway.
    fn drop(&mut self) {
        let held = std::mem::take(self.held.get_mut());
        if held.is_empty() {
            return;
        }
        let mut submissions_naming_every_one = GpuQueueSubmissionsSnapshot::default();
        let mut held_and_whether_it_waits_on_the_gpu = Vec::with_capacity(held.len());
        for mut value in held {
            let submissions = value.queue_submissions_to_complete(&self.device);
            if let Some(submissions) = &submissions {
                submissions_naming_every_one =
                    submissions_naming_every_one.covering_both(submissions);
            }
            held_and_whether_it_waits_on_the_gpu.push((value, submissions.is_some()));
        }
        let completed = self.wait_at_most_for(
            &submissions_naming_every_one,
            self.longest_wait_when_dropped,
        );
        let mut leaked_count = 0;
        for (value, waits_on_the_gpu) in held_and_whether_it_waits_on_the_gpu {
            if waits_on_the_gpu && !completed {
                std::mem::forget(value);
                leaked_count += 1;
            } else if waits_on_the_gpu {
                value.note_it_is_let_go();
            }
        }
        if leaked_count > 0 {
            tracing::error!(
                "{leaked_count} of the {} were let go of with GPU work naming them that did not \
                 complete within {:?}; they are leaked rather than freed under the GPU",
                self.what_is_held,
                self.longest_wait_when_dropped
            );
        }
    }
}
