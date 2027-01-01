// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ALSA arm against a real capture device: blocks arrive, and their
//! timestamps are the device's rather than the moment of delivery.
//!
//! The arm is constructed directly rather than reached through
//! `probe_audio_device_backend`. The chain takes the first arm that opens and
//! no dial overrides it — which is the decided behavior — so on any machine
//! with a PipeWire session the probe answers "pipewire" and this arm would
//! never be exercised.
//!
//! Two device paths are covered, because they answer different questions. The
//! `default` PCM is what a caller gets, but on a desktop it resolves to the
//! PipeWire ALSA compat plugin — so it proves the seam without proving the
//! driver path this arm exists for. A raw `hw:` node bypasses any daemon and
//! is the machine-with-no-PipeWire case the ticket names.
//!
//! Audio tier — needs `/dev/snd` and a capture device ALSA can open.

#![cfg(target_os = "linux")]

use streamlib_engine::linux_alsa_audio_device_backend::AlsaAudioDeviceBackend;

mod audio_arm_timestamp_contract;
#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
use audio_arm_timestamp_contract::{
    WhatADevicesStampNames,
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one,
    assert_a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off,
    assert_the_timestamp_contract_holds_on,
};
use rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// The arm, or `None` when this machine has no `libasound` and no capture
/// hardware at all.
///
/// `None` rather than a panic, so the tier stays well-behaved when the feature
/// is on but the runner has no sound card — the same shape `try_vulkan_device()`
/// gives the GPU tier. A machine with no audio is
/// a supported environment; it just cannot answer the question these tests ask.
///
/// A machine that *does* have capture hardware is a different case, and it is
/// asserted rather than skipped: the arm probes `default` alone, so a host whose
/// `default` is unusable — the ALSA-to-PipeWire plugin with no daemon behind it,
/// say — declines the arm while `hw:` nodes sit there working. Skipping quietly
/// would hide exactly the machine this arm exists for.
fn alsa_arm() -> Option<AlsaAudioDeviceBackend> {
    match AlsaAudioDeviceBackend::load_and_open() {
        Ok(backend) => Some(backend),
        Err(reason) => {
            let raw_capture_devices = raw_capture_device_names_in_dev_snd();
            assert!(
                raw_capture_devices.is_empty(),
                "this machine has capture hardware ({raw_capture_devices:?}) and the ALSA arm \
                 still declined: {reason}. The arm probes '{DEFAULT_CAPTURE_PCM_NAME}' only, \
                 so a host whose default PCM cannot be opened lands on the null backend with \
                 a working device present"
            );
            None
        }
    }
}

/// [`alsa_arm`], printing the skip line naming an audio device when it is `None`.
fn alsa_arm_or_skip() -> Option<AlsaAudioDeviceBackend> {
    let alsa_arm = alsa_arm();
    if alsa_arm.is_none() {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
    }
    alsa_arm
}

/// What a caller gets when it names no device — restated here because the tier
/// asserts against the arm's own probe target.
const DEFAULT_CAPTURE_PCM_NAME: &str = "default";

/// Every raw capture node the kernel exposes, newest-sorted, opened by nobody.
///
/// The kernel names capture PCMs `pcmC<card>D<device>c`, which is exactly the
/// `hw:<card>,<device>` spelling ALSA opens — so these are drivers, with no
/// daemon or compat plugin in the path.
fn raw_capture_device_names_in_dev_snd() -> Vec<String> {
    let Ok(dev_snd) = std::fs::read_dir("/dev/snd") else {
        return Vec::new();
    };
    let mut raw_capture_device_names: Vec<String> = dev_snd
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let card_and_device = name.strip_prefix("pcmC")?.strip_suffix('c')?;
            let (card, device) = card_and_device.split_once('D')?;
            Some(format!("hw:{card},{device}"))
        })
        .collect();
    raw_capture_device_names.sort();
    raw_capture_device_names
}

/// The first raw capture node this machine will actually hand over.
///
/// `None` when the machine has none, or when every one of them is already held:
/// `EBUSY` on a card a daemon has open is expected, not a failure.
fn a_raw_capture_device_this_machine_will_open(backend: &AlsaAudioDeviceBackend) -> Option<String> {
    use std::sync::Arc;
    use streamlib_engine::core::context::{
        AudioClockConfig, AudioDeviceBackend, AudioDeviceStreamRequest,
        CaptureDeviceAccessPrompting, RequestedAudioStreamFormat, SharedAudioClock,
        SoftwareAudioClock,
    };

    raw_capture_device_names_in_dev_snd()
        .into_iter()
        .find(|device_name| {
            let deviceless_pacing_clock: SharedAudioClock =
                Arc::new(SoftwareAudioClock::new(AudioClockConfig::new(48_000, 512)));
            backend
                .open_capture_stream(&AudioDeviceStreamRequest {
                    device_id: Some(device_name.clone()),
                    deviceless_pacing_clock,
                    capture_device_access_prompting: CaptureDeviceAccessPrompting::MayAskTheUser,
                    requested_format: RequestedAudioStreamFormat::default(),
                })
                .is_ok()
        })
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs /dev/snd and a capture device ALSA can open. Run with --features streamlib/hardware-tests"
)]
fn the_default_device_stamps_its_blocks_with_the_devices_own_timing() {
    let Some(backend) = alsa_arm_or_skip() else {
        return;
    };
    assert_the_timestamp_contract_holds_on(
        &backend,
        None,
        WhatADevicesStampNames::WhenItWasRecorded,
    );
}

/// The arm's reason to exist: `libasound` talking to the driver, with no
/// daemon and no compat plugin between. On a desktop the `default` PCM resolves
/// to PipeWire's ALSA plugin, which synthesizes its timestamps — so that path
/// alone cannot prove this.
#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs /dev/snd and a capture device ALSA can open. Run with --features streamlib/hardware-tests"
)]
fn a_raw_hardware_device_stamps_its_blocks_with_the_drivers_own_timing() {
    let Some(backend) = alsa_arm_or_skip() else {
        return;
    };
    let Some(raw_capture_device) = a_raw_capture_device_this_machine_will_open(&backend) else {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
        return;
    };
    assert_the_timestamp_contract_holds_on(
        &backend,
        Some(raw_capture_device),
        WhatADevicesStampNames::WhenItWasRecorded,
    );
}

/// The two delivery clauses the seam states, on the arm that has a device
/// behind them — and the restart path, where a project that left its PCM
/// running would surface as `EBUSY`.
#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs /dev/snd and a capture device ALSA can open. Run with --features streamlib/hardware-tests"
)]
fn a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off() {
    let Some(backend) = alsa_arm_or_skip() else {
        return;
    };
    assert_a_stopped_project_is_silent_and_a_restart_replaces_the_hand_off(&backend, None);
}

/// A device that is delivering has not failed, and neither has one its owner
/// stopped.
#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs /dev/snd and a capture device ALSA can open. Run with --features streamlib/hardware-tests"
)]
fn a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one() {
    let Some(backend) = alsa_arm_or_skip() else {
        return;
    };
    assert_a_live_capture_stream_reports_no_failure_and_neither_does_a_stopped_one(&backend, None);
}
