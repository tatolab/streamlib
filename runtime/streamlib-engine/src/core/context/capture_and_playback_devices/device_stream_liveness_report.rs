// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether a device stream is still serving its device: the report an owner
//! reads and the recorder only the backend arm that owns the device holds.
//!
//! Named for the device stream rather than for one device class, because a
//! device that dies looks the same whatever it carries.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::core::error::WhyTheDeviceRefused;

/// What ended a stream its owner did not stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyTheDeviceStreamEnded {
    /// Its device stopped serving it, for the reason a refusal at open names: unplugged or gone
    /// is [`WhyTheDeviceRefused::Missing`], access taken back or denied after the ask is
    /// [`WhyTheDeviceRefused::NotPermitted`].
    ItsDeviceStoppedServing(WhyTheDeviceRefused),
    /// The arm failed it, not its device: the hand-off its owner installed panicked on the device
    /// thread, or the arm could not convert, carry or keep up with what the device delivered.
    TheArmFailedIt,
}

/// Why a stream stopped serving its device without being asked to: what ended it, and the arm's
/// words for it.
///
/// Words beside the kind rather than a core [`crate::core::Error`]: it is read repeatedly off an
/// [`DeviceStreamLivenessReport`] long after the thread that produced it is gone, and `Error` is
/// not `Clone`.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceStreamFailureReason {
    why: WhyTheDeviceStreamEnded,
    words: String,
}

impl DeviceStreamFailureReason {
    /// The stream's device stopped serving it for `why`, in `words`.
    pub fn of_its_device(why: WhyTheDeviceRefused, words: impl Into<String>) -> Self {
        Self {
            why: WhyTheDeviceStreamEnded::ItsDeviceStoppedServing(why),
            words: words.into(),
        }
    }

    /// The arm failed the stream, not its device, in `words`.
    pub fn of_a_failure_of_the_arm(words: impl Into<String>) -> Self {
        Self {
            why: WhyTheDeviceStreamEnded::TheArmFailedIt,
            words: words.into(),
        }
    }

    /// What ended the stream.
    pub fn why(&self) -> WhyTheDeviceStreamEnded {
        self.why
    }
}

impl std::fmt::Display for DeviceStreamFailureReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.words)
    }
}

// Written by hand rather than derived, and the same text as `Display`: this is
// read in a log field, where the derived wrapper would be noise around the only
// part anyone acts on.
impl std::fmt::Debug for DeviceStreamFailureReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.words)
    }
}

/// What an arm states about its stream and an owner reads.
#[derive(Debug, Default)]
struct WhatAnArmStatesOfItsStream {
    failure_that_ended_the_stream: OnceLock<DeviceStreamFailureReason>,
    /// `None` on an arm that is not told when its device loses sound.
    times_the_device_lost_sound: Option<AtomicU64>,
}

#[derive(Clone, Debug)]
pub struct DeviceStreamLivenessReport {
    stated: Arc<WhatAnArmStatesOfItsStream>,
}

impl DeviceStreamLivenessReport {
    /// A report for a stream nothing can stop serving its device.
    ///
    /// The silent null audio backend's whole answer: a stream paced by a timer
    /// against no device has no device to lose, so there is no recorder to
    /// pair this with. Its own constructor rather than a recorder whose failure branch
    /// is unreachable, because "never dies" is part of that arm's design and
    /// deserves to be stated.
    pub fn of_a_project_that_cannot_fail() -> Self {
        Self {
            stated: Arc::default(),
        }
    }

    /// Why the stream stopped serving its device on its own, or `None` while
    /// it is still serving it.
    ///
    /// A stream its owner stopped deliberately answers `None`: being told to
    /// stop is not a failure, and reporting it as one would make the signal
    /// useless at exactly the moment an owner reads it.
    pub fn failure_that_ended_the_stream(&self) -> Option<DeviceStreamFailureReason> {
        self.stated.failure_that_ended_the_stream.get().cloned()
    }

    /// How often the device lost sound while it went on serving the stream, or `None` where
    /// the arm is not told, which is not the same as never.
    pub fn times_the_device_lost_sound(&self) -> Option<u64> {
        self.stated
            .times_the_device_lost_sound
            .as_ref()
            .map(|times| times.load(Ordering::Relaxed))
    }
}

/// The write side of a stream's liveness, held by the arm that owns the device.
///
/// Separate from the report so the direction is structural rather than a rule
/// in prose: an owner reads, an arm states, and neither can do the other's job.
#[derive(Clone, Debug)]
pub struct DeviceStreamFailureRecorder {
    stated: Arc<WhatAnArmStatesOfItsStream>,
}

impl DeviceStreamFailureRecorder {
    /// Mint the pair a stream opens with: the recorder its own device thread
    /// keeps, and the report its owner reads.
    pub fn recording_into_a_new_report() -> (Self, DeviceStreamLivenessReport) {
        Self::stating(WhatAnArmStatesOfItsStream::default())
    }

    /// The same pair for an arm that is told each time its device loses sound.
    pub fn recording_into_a_new_report_that_counts_lost_sound() -> (Self, DeviceStreamLivenessReport)
    {
        Self::stating(WhatAnArmStatesOfItsStream {
            times_the_device_lost_sound: Some(AtomicU64::new(0)),
            ..WhatAnArmStatesOfItsStream::default()
        })
    }

    fn stating(stated: WhatAnArmStatesOfItsStream) -> (Self, DeviceStreamLivenessReport) {
        let stated = Arc::new(stated);
        (
            Self {
                stated: Arc::clone(&stated),
            },
            DeviceStreamLivenessReport { stated },
        )
    }

    /// Record that the device lost sound and goes on serving the stream. Counts nothing on a
    /// report that keeps no count.
    pub fn record_that_the_device_lost_sound(&self) {
        if let Some(times) = &self.stated.times_the_device_lost_sound {
            times.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Record why the stream stopped serving its device.
    ///
    /// The first reason recorded is the one kept — `OnceLock` is what makes
    /// that a property of the type rather than a convention: a stream on its
    /// way down reports more than once, and the first names the cause where
    /// everything after it names a consequence.
    pub fn record_the_failure_that_ended_the_stream(&self, reason: DeviceStreamFailureReason) {
        let _ = self.stated.failure_that_ended_the_stream.set(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_nothing_has_gone_wrong_with_reports_no_failure() {
        let (_recorder, report) = DeviceStreamFailureRecorder::recording_into_a_new_report();
        assert!(
            report.failure_that_ended_the_stream().is_none(),
            "a report that answered a failure before one happened would fire on every \
             healthy stream, which is worth no more than the silence it replaces"
        );
    }

    /// The arm that cannot lose a device answers the same question, so an
    /// owner writes one piece of code and it means the same thing everywhere.
    #[test]
    fn a_project_that_cannot_fail_reports_no_failure() {
        assert!(
            DeviceStreamLivenessReport::of_a_project_that_cannot_fail()
                .failure_that_ended_the_stream()
                .is_none()
        );
    }

    /// The whole point of the shape: the thread that records the failure is
    /// never the thread that reads it.
    #[test]
    fn a_failure_the_arm_records_is_read_through_the_owners_own_clone() {
        let (recorder, report) = DeviceStreamFailureRecorder::recording_into_a_new_report();
        let report_the_publishing_thread_holds = report.clone();

        recorder.record_the_failure_that_ended_the_stream(
            DeviceStreamFailureReason::of_its_device(
                WhyTheDeviceRefused::Missing,
                "the device delivered nothing for 25 consecutive waits",
            ),
        );

        assert_eq!(
            report_the_publishing_thread_holds
                .failure_that_ended_the_stream()
                .map(|reason| reason.to_string()),
            Some("the device delivered nothing for 25 consecutive waits".to_string())
        );
    }

    /// A dying stream reports more than once — the read that failed, then the
    /// teardown behind it — and the first is the one that says what happened.
    #[test]
    fn the_first_reason_recorded_is_the_one_the_owner_reads() {
        let (recorder, report) = DeviceStreamFailureRecorder::recording_into_a_new_report();

        recorder.record_the_failure_that_ended_the_stream(
            DeviceStreamFailureReason::of_its_device(
                WhyTheDeviceRefused::Missing,
                "what actually killed the stream",
            ),
        );
        recorder.record_the_failure_that_ended_the_stream(
            DeviceStreamFailureReason::of_its_device(
                WhyTheDeviceRefused::Missing,
                "a consequence of the first",
            ),
        );

        assert_eq!(
            report
                .failure_that_ended_the_stream()
                .map(|reason| reason.to_string()),
            Some("what actually killed the stream".to_string()),
            "the reason kept has to be the cause, not the last thing the teardown said"
        );
    }

    /// Fail-without-fix: a device that keeps recovering looks like one nothing is wrong with.
    #[test]
    fn each_time_the_device_lost_sound_is_counted_and_ends_nothing() {
        let (recorder, report) =
            DeviceStreamFailureRecorder::recording_into_a_new_report_that_counts_lost_sound();
        assert_eq!(report.times_the_device_lost_sound(), Some(0));
        recorder.record_that_the_device_lost_sound();
        recorder.clone().record_that_the_device_lost_sound();
        assert_eq!(report.times_the_device_lost_sound(), Some(2));
        assert!(report.failure_that_ended_the_stream().is_none());
    }

    #[test]
    fn an_arm_that_is_not_told_of_lost_sound_never_says_none_was_lost() {
        let (recorder, report) = DeviceStreamFailureRecorder::recording_into_a_new_report();
        recorder.record_that_the_device_lost_sound();
        assert_eq!(report.times_the_device_lost_sound(), None);
    }

    /// The reason is read in a log field, so its `Debug` is the text and not a
    /// wrapper around it.
    #[test]
    fn a_reason_reads_the_same_whether_it_is_printed_for_a_human_or_a_log_field() {
        let reason = DeviceStreamFailureReason::of_its_device(
            WhyTheDeviceRefused::Missing,
            "the device went away",
        );
        assert_eq!(format!("{reason:?}"), "the device went away");
        assert_eq!(reason.to_string(), "the device went away");
    }
}
