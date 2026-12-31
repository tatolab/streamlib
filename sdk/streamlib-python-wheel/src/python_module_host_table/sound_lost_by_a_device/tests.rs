// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib::sdk::context::DeviceStreamFailureRecorder;

use super::*;

#[test]
fn a_count_is_told_once_from_zero_and_again_as_it_rises() {
    let (recorder, report) =
        DeviceStreamFailureRecorder::recording_into_a_new_report_that_counts_lost_sound();
    let lost = SoundLostByADevice::told_as(TIMES_THE_MICROPHONE_LOST_SOUND, report, None);
    assert_eq!([lost.a_new_count(), lost.a_new_count()], [Some(0), None]);
    recorder.record_that_the_device_lost_sound();
    assert_eq!([lost.a_new_count(), lost.a_new_count()], [Some(1), None]);
}

#[test]
fn a_backend_that_keeps_no_count_tells_none() {
    let (_recorder, report) = DeviceStreamFailureRecorder::recording_into_a_new_report();
    assert_eq!(
        SoundLostByADevice::told_as(TIMES_THE_MICROPHONE_LOST_SOUND, report, None).a_new_count(),
        None
    );
}
