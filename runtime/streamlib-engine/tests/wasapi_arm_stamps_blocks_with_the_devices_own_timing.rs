// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The WASAPI arm's capture against the default output's monitor: blocks arrive with nothing
//! playing, and their timestamps are the device's rather than the moment of delivery.
//!
//! Audio tier — needs a Windows machine with an output device, and no microphone. Silent.

#![cfg(target_os = "windows")]

use std::time::Duration;

mod audio_arm_timestamp_contract;
#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
#[path = "support/wasapi_audio_tier.rs"]
mod wasapi_audio_tier;
use audio_arm_timestamp_contract::{
    WhatADevicesStampNames,
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one,
    assert_a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off,
    assert_the_timestamp_contract_holds_on,
};
use wasapi_audio_tier::the_wasapi_arm_and_its_default_output_or_skip;

/// WASAPI stamps an output's monitor with the moment each sample is played,
/// and hands it over up to two of the device's 10 ms periods before then.
const LATEST_A_MONITORS_BLOCK_ENDS_AFTER_ITS_HAND_OFF: Duration = Duration::from_millis(25);

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_quiet_outputs_monitor_stamps_its_blocks_with_the_devices_own_timing() {
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_the_timestamp_contract_holds_on(
        backend.as_ref(),
        Some(default_monitor),
        WhatADevicesStampNames::WhenItIsPlayed {
            latest_a_block_ends_after_its_hand_off: LATEST_A_MONITORS_BLOCK_ENDS_AFTER_ITS_HAND_OFF,
        },
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a Windows machine with an output device. Run with --features streamlib/hardware-tests"
)]
fn a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off() {
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_output_or_skip() else {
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
    let Some((backend, default_monitor)) = the_wasapi_arm_and_its_default_output_or_skip() else {
        return;
    };
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one(
        backend.as_ref(),
        Some(default_monitor),
    );
}
