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
    // Nothing lets go of these values later, so one whose submissions have
    // not completed once the bounded wait ends, or whose completion cannot be
    // read, is leaked rather than freed under the GPU. One that cannot say yet
    // goes as it would anyway.
    fn drop(&mut self) {
        let held = std::mem::take(self.held.get_mut());
        if held.is_empty() {
            return;
        }
        let mut submissions_naming_every_one = GpuQueueSubmissionsSnapshot::default();
        let mut held_and_the_submissions_it_waits_on = Vec::with_capacity(held.len());
        for mut value in held {
            let submissions = value.queue_submissions_to_complete(&self.device);
            if let Some(submissions) = &submissions {
                submissions_naming_every_one =
                    submissions_naming_every_one.covering_both(submissions);
            }
            held_and_the_submissions_it_waits_on.push((value, submissions));
        }
        let every_one_completed = self.wait_at_most_for(
            &submissions_naming_every_one,
            self.longest_wait_when_dropped,
        );
        let mut leaked_count = 0;
        for (value, submissions) in held_and_the_submissions_it_waits_on {
            match submissions {
                None => {}
                Some(submissions) if every_one_completed || self.have_completed(&submissions) => {
                    value.note_it_is_let_go();
                }
                Some(_) => {
                    std::mem::forget(value);
                    leaked_count += 1;
                }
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::core::context::GpuContext;
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

    /// A held value counting how often it is let go and dropped.
    struct CountedHeld {
        submissions: GpuQueueSubmissionsSnapshot,
        let_go: Arc<AtomicUsize>,
        dropped: Arc<AtomicUsize>,
    }

    impl HeldUntilItsQueueSubmissionsComplete for CountedHeld {
        fn queue_submissions_to_complete(
            &mut self,
            _device: &GpuDevice,
        ) -> Option<GpuQueueSubmissionsSnapshot> {
            Some(self.submissions)
        }

        fn note_it_is_let_go(&self) {
            self.let_go.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for CountedHeld {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A list dropped while one value's submission is held back on the GPU
    /// still lets go of the value whose submission completed, and leaks only
    /// the one still running.
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_drop_whose_wait_runs_out_still_lets_go_of_what_completed() {
        let Ok(gpu) = GpuContext::init_for_platform_sync() else {
            println!("no GPU — skipping");
            return;
        };
        let host_device = Arc::clone(&gpu.device().inner);
        let mut completed_recorder = gpu.create_command_recorder("completed").expect("recorder");
        completed_recorder.begin().expect("begin");
        completed_recorder
            .submit_and_wait()
            .expect("a completed submission");
        let completed = GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(
            completed_recorder.latest_submission(),
        );
        let gate = HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a gate");
        let mut held_back_recorder = gpu.create_command_recorder("held back").expect("recorder");
        held_back_recorder.begin().expect("begin");
        held_back_recorder
            .host_inner_mut()
            .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
            .expect("a held-back submission");
        let still_running = GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(
            held_back_recorder.latest_submission(),
        );

        let let_go = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicUsize::new(0));
        let held = HeldUntilQueueSubmissionsComplete::new(
            "counted values",
            Duration::from_millis(50),
            Arc::clone(gpu.device()),
        );
        held.hold([completed, still_running].map(|submissions| CountedHeld {
            submissions,
            let_go: Arc::clone(&let_go),
            dropped: Arc::clone(&dropped),
        }));
        drop(held);
        let (let_go, dropped) = (
            let_go.load(Ordering::SeqCst),
            dropped.load(Ordering::SeqCst),
        );
        gate.signal_host(1).expect("the GPU is let go");
        host_device
            .wait_idle()
            .expect("the held-back submission drains");

        assert_eq!(
            (let_go, dropped),
            (1, 1),
            "the value whose submission completed is let go and the running one leaked"
        );
    }
}
