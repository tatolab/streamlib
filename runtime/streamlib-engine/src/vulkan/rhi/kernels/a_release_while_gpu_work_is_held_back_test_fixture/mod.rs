// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One stream letting a kernel or acceleration structure go while GPU work is
//! held back on the GPU behind a host timeline — another stream's, or the work
//! that used what is let go — and another stream submitting meanwhile.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop;
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore, RhiCommandRecorder};

/// How long the held-back work stays held, however the test goes: a release
/// that waits for it ends only then.
const THE_HELD_BACK_WORK_IS_HELD_FOR: Duration = Duration::from_secs(3);

/// How long a release is given to start before another stream submits.
const THE_RELEASE_STARTS_WITHIN: Duration = Duration::from_millis(100);

/// How many submissions another stream makes while the release runs, and how
/// long apart.
const SUBMISSIONS_OF_ANOTHER_STREAM: usize = 16;
const ANOTHER_STREAM_SUBMITS_EVERY: Duration = Duration::from_millis(10);

/// How long a release is watched, once the other stream has submitted, the
/// held-back work still held: one not waiting for that work ends within it,
/// and one waiting for it does not.
const A_RELEASE_IS_WATCHED_FOR: Duration = Duration::from_millis(300);

/// How long a release waiting for the held-back work may take to end once
/// that work is let go.
const A_RELEASE_ENDS_ONCE_LET_GO_WITHIN: Duration = Duration::from_secs(1);

/// The longest one submission of another stream may wait to be taken by the
/// queue while a release runs, far below how long the work is held back.
const A_SUBMISSION_OF_ANOTHER_STREAM_IS_TAKEN_WITHIN: Duration = Duration::from_millis(250);

/// What one release did while GPU work was held back.
#[derive(Debug)]
pub(crate) struct WhatAReleaseDidWhileGpuWorkWasHeld {
    /// How long the release took, if it ended before the held-back work was
    /// let go.
    ended_while_the_work_was_held_after: Option<Duration>,
    /// Whether the release ended within [`A_RELEASE_ENDS_ONCE_LET_GO_WITHIN`]
    /// of the held-back work being let go, if it had not ended before.
    ended_once_the_work_was_let_go: bool,
    /// How long each submission of another stream, made while the release
    /// ran, waited to be taken by the queue.
    submissions_of_another_stream_took: Vec<Duration>,
}

impl WhatAReleaseDidWhileGpuWorkWasHeld {
    fn longest_submission_of_another_stream(&self) -> Duration {
        self.submissions_of_another_stream_took
            .iter()
            .copied()
            .max()
            .unwrap_or_default()
    }

    fn log(&self, what_was_released: &str) {
        tracing::info!(
            release_took_while_the_work_was_held = ?self.ended_while_the_work_was_held_after,
            ended_once_the_work_was_let_go = self.ended_once_the_work_was_let_go,
            submissions_of_another_stream_took = ?self.submissions_of_another_stream_took,
            "{what_was_released} released while GPU work was held back"
        );
    }

    fn assert_another_stream_never_stalled(&self, what_was_released: &str) {
        assert!(
            self.longest_submission_of_another_stream()
                < A_SUBMISSION_OF_ANOTHER_STREAM_IS_TAKEN_WITHIN,
            "another stream's submission stalled while {what_was_released} was released: {self:?}"
        );
    }

    /// Assert the release, of `what_was_released`, waited neither for another
    /// stream's held-back work nor held up that stream's submissions.
    pub(crate) fn assert_neither_waited_on_the_other(&self, what_was_released: &str) {
        self.log(what_was_released);
        assert!(
            self.ended_while_the_work_was_held_after.is_some(),
            "releasing {what_was_released} waited for another stream's GPU work: {self:?}"
        );
        self.assert_another_stream_never_stalled(what_was_released);
    }

    /// Assert `what_ran`, run while its own GPU work was held back, ended
    /// without waiting for that work, and held up none of the submissions
    /// another stream made meanwhile.
    pub(crate) fn assert_it_ended_while_the_work_was_held(&self, what_ran: &str) {
        self.log(what_ran);
        assert!(
            self.ended_while_the_work_was_held_after.is_some(),
            "{what_ran} waited for the GPU work it held back: {self:?}"
        );
        self.assert_another_stream_never_stalled(what_ran);
    }

    /// Assert the release, of `what_was_released`, waited for its own
    /// held-back work, ended once that work was let go, and held up none of
    /// the submissions another stream made while it waited.
    pub(crate) fn assert_it_waited_for_its_own_work_alone(&self, what_was_released: &str) {
        self.log(what_was_released);
        assert!(
            self.ended_while_the_work_was_held_after.is_none(),
            "{what_was_released} was destroyed while GPU work using it was still held: {self:?}"
        );
        assert!(
            self.ended_once_the_work_was_let_go,
            "releasing {what_was_released} did not end once its GPU work was let go: {self:?}"
        );
        self.assert_another_stream_never_stalled(what_was_released);
    }
}

/// Run `release` on another thread while another stream's work is held back
/// on `device`, and submit from a third stream meanwhile.
pub(crate) fn release_while_another_streams_work_is_held_back(
    device: &Arc<HostVulkanDevice>,
    release: impl FnOnce() + Send,
) -> WhatAReleaseDidWhileGpuWorkWasHeld {
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let mut held_back_recorder =
        RhiCommandRecorder::new(device, "another stream's held-back work").expect("a recorder");
    held_back_recorder.begin().expect("begin");
    held_back_recorder
        .host_inner_mut()
        .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
        .expect("the other stream's work is held back");
    let what_it_did = release_while_the_work_behind_a_gate_is_held(device, &gate, release);
    held_back_recorder
        .wait_for_completion()
        .expect("the held-back work completes once let go");
    what_it_did
}

/// Run `release` on another thread while the work that used what it lets go,
/// which the caller submitted waiting on `gate` reaching 1, is held back, and
/// submit from another stream while the release waits.
pub(crate) fn release_while_its_own_work_is_held_back(
    device: &Arc<HostVulkanDevice>,
    gate: &HostVulkanTimelineSemaphore,
    release: impl FnOnce() + Send,
) -> WhatAReleaseDidWhileGpuWorkWasHeld {
    release_while_the_work_behind_a_gate_is_held(device, gate, release)
}

/// Run `release` on another thread while work waiting on `gate` reaching 1 is
/// held back on `device`, and submit from another stream meanwhile. The work is
/// let go after [`THE_HELD_BACK_WORK_IS_HELD_FOR`] however the test goes, so a
/// release waiting for it ends, and a failure never leaves the GPU waiting.
fn release_while_the_work_behind_a_gate_is_held(
    device: &Arc<HostVulkanDevice>,
    gate: &HostVulkanTimelineSemaphore,
    release: impl FnOnce() + Send,
) -> WhatAReleaseDidWhileGpuWorkWasHeld {
    // Made before anything fallible, so a setup that fails lets the held-back
    // work go rather than leave a recorder waiting on it forever.
    let held_back_work = GpuLetGoOnDrop::holding_back(device, gate);
    // Begun before the release starts, so only their submits run alongside it.
    let mut recorders_of_another_stream: Vec<RhiCommandRecorder> = (0
        ..SUBMISSIONS_OF_ANOTHER_STREAM)
        .map(|_| {
            let mut recorder =
                RhiCommandRecorder::new(device, "another stream").expect("a recorder");
            recorder.begin().expect("begin");
            recorder
        })
        .collect();

    let what_it_did = std::thread::scope(|scope| {
        let (test_ended, watched) = mpsc::channel::<()>();
        let held_back_work = &held_back_work;
        scope.spawn(move || {
            let _ = watched.recv_timeout(THE_HELD_BACK_WORK_IS_HELD_FOR);
            held_back_work.let_go();
        });
        let (release_ended, release_watched) = mpsc::channel::<(Instant, Instant)>();
        scope.spawn(move || {
            let released_since = Instant::now();
            release();
            let _ = release_ended.send((released_since, Instant::now()));
        });
        std::thread::sleep(THE_RELEASE_STARTS_WITHIN);
        let submissions_of_another_stream_took = recorders_of_another_stream
            .iter_mut()
            .map(|recorder| {
                let submitting_since = Instant::now();
                recorder.submit().expect("the other stream submits");
                let took = submitting_since.elapsed();
                std::thread::sleep(ANOTHER_STREAM_SUBMITS_EVERY);
                took
            })
            .collect();
        let ended_within_the_watch = release_watched.recv_timeout(A_RELEASE_IS_WATCHED_FOR).ok();
        held_back_work.let_go();
        let the_work_was_let_go_at = held_back_work
            .let_go_at()
            .expect("the held-back work was let go");
        let ended_after_the_watch = match ended_within_the_watch {
            Some(_) => None,
            None => release_watched
                .recv_timeout(A_RELEASE_ENDS_ONCE_LET_GO_WITHIN)
                .ok(),
        };
        let (ended_while_the_work_was_held_after, ended_once_the_work_was_let_go) =
            what_a_release_seen_ending_did(
                ended_within_the_watch,
                ended_after_the_watch,
                the_work_was_let_go_at,
            );
        let _ = test_ended.send(());
        WhatAReleaseDidWhileGpuWorkWasHeld {
            ended_while_the_work_was_held_after,
            ended_once_the_work_was_let_go,
            submissions_of_another_stream_took,
        }
    });
    for recorder in &mut recorders_of_another_stream {
        recorder
            .wait_for_completion()
            .expect("the other stream's work completes");
    }
    what_it_did
}

/// Whether a release, seen ending (when it started and when it ended) within
/// the watch, `ended_within_the_watch`, or after it, `ended_after_the_watch`,
/// ended while the work was held, and after how long, or once the work was
/// let go at `the_work_was_let_go_at`. Compared by when each happened, not by
/// which wait saw the release end, which a slow thread may see only after the
/// work was let go.
fn what_a_release_seen_ending_did(
    ended_within_the_watch: Option<(Instant, Instant)>,
    ended_after_the_watch: Option<(Instant, Instant)>,
    the_work_was_let_go_at: Instant,
) -> (Option<Duration>, bool) {
    match ended_within_the_watch.or(ended_after_the_watch) {
        Some((released_since, release_ended_at)) if release_ended_at < the_work_was_let_go_at => {
            (Some(release_ended_at - released_since), false)
        }
        Some(_) => (None, true),
        None => (None, false),
    }
}

#[cfg(test)]
mod tests;
