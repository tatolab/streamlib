// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The WASAPI arm's capture against the default output's monitor: blocks arrive with nothing
//! playing, and their timestamps are the device's rather than the moment of delivery.
//!
//! Audio tier — needs a Windows machine with an output device, and no microphone. Silent.

#![cfg(target_os = "windows")]

use streamlib_engine::core::context::{SharedAudioDeviceBackend, probe_audio_device_backend};

mod audio_arm_timestamp_contract;
#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
use audio_arm_timestamp_contract::{
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one,
    assert_a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off,
    assert_the_timestamp_contract_holds_on,
};
use rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// The arm the chain chose, with the id of the default output's monitor, or `None`, printing the skip line.
fn the_wasapi_arm_and_its_default_monitor_or_skip() -> Option<(SharedAudioDeviceBackend, String)> {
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

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_quiet_outputs_monitor_stamps_its_blocks_with_the_devices_own_timing() {
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_monitor_or_skip() else {
        return;
    };
    assert_the_timestamp_contract_holds_on(backend.as_ref(), Some(default_monitor));
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off() {
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_monitor_or_skip() else {
        return;
    };
    assert_a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off(
        backend.as_ref(),
        Some(default_monitor),
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one() {
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_monitor_or_skip() else {
        return;
    };
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one(
        backend.as_ref(),
        Some(default_monitor),
    );
}
