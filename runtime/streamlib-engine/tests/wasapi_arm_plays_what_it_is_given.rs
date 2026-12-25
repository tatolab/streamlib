// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The WASAPI arm against a real output device: the device asks for samples, takes them, and stops
//! asking when told.
//!
//! Audio tier — needs a Windows machine with an output device. Silent: every hand-off writes zeros.

#![cfg(target_os = "windows")]

use streamlib_engine::core::context::{SharedAudioDeviceBackend, probe_audio_device_backend};

mod audio_arm_playback_contract;
#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
use audio_arm_playback_contract::{
    assert_a_live_playback_stream_reports_no_failure_and_neither_does_a_stopped_one,
    assert_a_stopped_project_asks_nothing_and_a_restart_replaces_the_hand_off,
    assert_the_device_asks_for_whole_periods_of_its_own_format,
};
use rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// The arm the chain chose, with the id of the default output, or `None`, printing the skip line.
fn the_wasapi_arm_and_its_default_output_or_skip() -> Option<(SharedAudioDeviceBackend, String)> {
    let backend = probe_audio_device_backend();
    let device_id = (backend.backend_name() == "wasapi")
        .then(|| {
            backend
                .list_capture_devices()
                .expect("Windows lists its audio devices")
                .default_output_monitor_device_id
        })
        .flatten();
    if device_id.is_none() {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
    }
    Some((backend, device_id?))
}

/// The system default, which the stream follows as it moves.
#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn the_default_device_asks_for_whole_periods_of_the_format_it_negotiated() {
    let Some((backend, _)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_the_device_asks_for_whole_periods_of_its_own_format(backend.as_ref(), None);
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_named_device_asks_for_whole_periods_of_the_format_it_negotiated() {
    let Some((backend, default_output)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_the_device_asks_for_whole_periods_of_its_own_format(
        backend.as_ref(),
        Some(default_output),
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_stopped_project_asks_nothing_and_a_restart_replaces_the_hand_off() {
    let Some((backend, default_output)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_a_stopped_project_asks_nothing_and_a_restart_replaces_the_hand_off(
        backend.as_ref(),
        Some(default_output),
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_live_playback_stream_reports_no_failure_and_neither_does_a_stopped_one() {
    let Some((backend, default_output)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_a_live_playback_stream_reports_no_failure_and_neither_does_a_stopped_one(
        backend.as_ref(),
        Some(default_output),
    );
}
