// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One stream letting a kernel or acceleration structure go while another
//! stream's GPU work is held back on the GPU behind a host timeline, and the
//! other stream submitting meanwhile.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore, RhiCommandRecorder};

/// How long the other stream's held-back work stays held, however the test
/// goes: a release that waits for it ends only then.
const THE_OTHER_STREAMS_WORK_IS_HELD_FOR: Duration = Duration::from_secs(3);

/// How long a release may take, the other stream's work still held, before it
/// is taken to wait for that work.
const A_RELEASE_ENDS_WITHIN: Duration = Duration::from_secs(1);

/// How long the release is given to start waiting before the other stream
/// submits.
const THE_RELEASE_STARTS_WITHIN: Duration = Duration::from_millis(100);

/// How many submissions the other stream makes while the release runs.
const SUBMISSIONS_OF_THE_OTHER_STREAM: usize = 16;

/// What one release did while another stream's work was held back.
#[derive(Debug)]
pub(crate) struct WhatAReleaseDidWhileAnotherStreamsWorkWasHeld {
    /// Whether the release ended within [`A_RELEASE_ENDS_WITHIN`], before the
    /// other stream's held-back work was let go.
    pub(crate) ended_while_the_other_streams_work_was_held: bool,
    /// How long the release took.
    pub(crate) release_took: Duration,
    /// The longest any of the other stream's submissions waited to be taken
    /// by the queue while the release ran.
    pub(crate) longest_submission_of_the_other_stream: Duration,
}

impl WhatAReleaseDidWhileAnotherStreamsWorkWasHeld {
    /// Assert the release waited neither for the other stream's work nor held
    /// up its submissions, naming `what_was_released`.
    pub(crate) fn assert_neither_waited_on_the_other(&self, what_was_released: &str) {
        tracing::info!(
            release_took = ?self.release_took,
            longest_submission_of_the_other_stream = ?self.longest_submission_of_the_other_stream,
            "{what_was_released} released while another stream's work was held"
        );
        assert!(
            self.ended_while_the_other_streams_work_was_held,
            "releasing {what_was_released} waited for another stream's GPU work: {self:?}"
        );
        assert!(
            self.longest_submission_of_the_other_stream < A_RELEASE_ENDS_WITHIN,
            "another stream's submission stalled while {what_was_released} was released: {self:?}"
        );
    }
}

/// Lets the held-back work go once, from the test's thread or the watchdog's.
struct HeldBackWork<'gate> {
    gate: &'gate HostVulkanTimelineSemaphore,
    let_go: Mutex<bool>,
}

impl HeldBackWork<'_> {
    fn let_go(&self) {
        let mut let_go = self.let_go.lock();
        if !*let_go {
            *let_go = true;
            self.gate
                .signal_host(1)
                .expect("the held-back work is let go");
        }
    }
}

/// Run `release` on another thread while another stream's work is held back
/// on `device`, and submit from that other stream meanwhile. The held-back work
/// is let go after [`THE_OTHER_STREAMS_WORK_IS_HELD_FOR`] however the test
/// goes, so a release waiting for it ends, and a failure never leaves the GPU
/// waiting.
pub(crate) fn release_while_another_streams_work_is_held_back(
    device: &Arc<HostVulkanDevice>,
    release: impl FnOnce() + Send,
) -> WhatAReleaseDidWhileAnotherStreamsWorkWasHeld {
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let held_back_work = HeldBackWork {
        gate: &gate,
        let_go: Mutex::new(false),
    };
    let mut held_back_recorder =
        RhiCommandRecorder::new(device, "another stream's held-back work").expect("a recorder");
    held_back_recorder.begin().expect("begin");
    held_back_recorder
        .host_inner_mut()
        .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
        .expect("the other stream's work is held back");
    // Begun before the release starts, so only their submits run alongside it.
    let mut recorders_of_the_other_stream: Vec<RhiCommandRecorder> = (0
        ..SUBMISSIONS_OF_THE_OTHER_STREAM)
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
            let _ = watched.recv_timeout(THE_OTHER_STREAMS_WORK_IS_HELD_FOR);
            held_back_work.let_go();
        });
        let releasing = scope.spawn(move || {
            let released_since = Instant::now();
            release();
            released_since.elapsed()
        });
        std::thread::sleep(THE_RELEASE_STARTS_WITHIN);
        let longest_submission_of_the_other_stream = recorders_of_the_other_stream
            .iter_mut()
            .map(|recorder| {
                let submitting_since = Instant::now();
                recorder.submit().expect("the other stream submits");
                submitting_since.elapsed()
            })
            .max()
            .unwrap_or_default();
        let watched_since = Instant::now();
        while !releasing.is_finished() && watched_since.elapsed() < A_RELEASE_ENDS_WITHIN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let ended_while_the_other_streams_work_was_held =
            releasing.is_finished() && !*held_back_work.let_go.lock();
        held_back_work.let_go();
        let _ = test_ended.send(());
        let release_took = releasing.join().expect("the release's thread");
        WhatAReleaseDidWhileAnotherStreamsWorkWasHeld {
            ended_while_the_other_streams_work_was_held,
            release_took,
            longest_submission_of_the_other_stream,
        }
    });
    held_back_recorder
        .wait_for_completion()
        .expect("the held-back work completes once let go");
    for recorder in &mut recorders_of_the_other_stream {
        recorder
            .wait_for_completion()
            .expect("the other stream's work completes");
    }
    what_it_did
}
