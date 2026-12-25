// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reader of a surface's latest write sees every write the queue has taken,
//! and none a refused submit would have signaled.

use std::sync::{Arc, Barrier};
use std::time::Duration;

use super::surface_completion_timeline::{
    SurfaceCompletionSignaled, SurfaceCompletionTimeline, hold_readers_back_while_submitting,
};
use crate::core::context::GpuContext;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// How long the test lets a reader run before the submission records its
/// value, so a reader that is not held back has read by then.
const A_READER_RUNS_FOR: Duration = Duration::from_millis(50);

/// A completion timeline over a fresh timeline of this machine's device, or
/// `None` where there is no device.
fn a_completion_timeline() -> Option<Arc<SurfaceCompletionTimeline>> {
    a_completion_timeline_standing_at(0)
}

fn a_completion_timeline_standing_at(value: u64) -> Option<Arc<SurfaceCompletionTimeline>> {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return None;
    };
    let timeline = HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), value)
        .expect("a completion timeline");
    Some(Arc::new(SurfaceCompletionTimeline::over(Arc::new(
        timeline,
    ))))
}

/// A reader asking for the latest write while a submission writing the
/// surface is between its submit and recording its value is answered that
/// submission's value, never the one before it.
#[test]
fn a_reader_of_the_latest_write_is_answered_the_write_being_submitted() {
    let Some(completion_timeline) = a_completion_timeline() else {
        return;
    };
    let value = completion_timeline
        .value_for_a_write_being_submitted()
        .expect("the value the write signals");
    let signaled = [SurfaceCompletionSignaled {
        completion_timeline: Arc::clone(&completion_timeline),
        value,
    }];
    let being_submitted =
        hold_readers_back_while_submitting(&signaled).expect("no value is reserved before it");
    let reader_started = Barrier::new(2);
    let latest_read = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            reader_started.wait();
            completion_timeline.latest_submitted_write_and(|| ()).0
        });
        reader_started.wait();
        std::thread::sleep(A_READER_RUNS_FOR);
        being_submitted.note_they_were_submitted_once(|| ());
        reader.join().expect("the reader's thread")
    });
    assert_eq!(
        latest_read,
        Some(value),
        "the reader was answered the write before one the queue had already taken"
    );
}

/// A timeline a dead process left at its last value takes no later write: the
/// next one is refused by name.
#[test]
fn a_write_past_a_timelines_last_value_is_refused() {
    let Some(completion_timeline) = a_completion_timeline_standing_at(u64::MAX) else {
        return;
    };

    let refusal = completion_timeline
        .value_for_a_write_being_submitted()
        .expect_err("no value is past the last one");

    assert!(refusal.to_string().contains("no later write"), "{refusal}");
}

/// A submission that is refused records nothing: a reader is then answered
/// the write before it, and the next write takes the value it would have.
#[test]
fn a_refused_submit_leaves_the_latest_write_as_it_was() {
    let Some(completion_timeline) = a_completion_timeline() else {
        return;
    };
    let first = completion_timeline
        .value_for_a_write_being_submitted()
        .expect("the first write's value");
    let first_signaled = [SurfaceCompletionSignaled {
        completion_timeline: Arc::clone(&completion_timeline),
        value: first,
    }];
    hold_readers_back_while_submitting(&first_signaled)
        .expect("no value is reserved before it")
        .note_they_were_submitted_once(|| ());
    let refused = completion_timeline
        .value_for_a_write_being_submitted()
        .expect("the refused write's value");
    let refused_signaled = [SurfaceCompletionSignaled {
        completion_timeline: Arc::clone(&completion_timeline),
        value: refused,
    }];
    drop(
        hold_readers_back_while_submitting(&refused_signaled)
            .expect("no value is reserved before it"),
    );

    assert_eq!(
        completion_timeline.latest_submitted_write_and(|| ()).0,
        Some(first),
        "a refused submit changed the latest write"
    );
    assert_eq!(
        completion_timeline
            .value_for_a_write_being_submitted()
            .expect("the next write's value"),
        refused,
        "the write after a refused submit does not take the value it left"
    );
}
