// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The audio arm against a real machine: each capture device it lists opens by the id it lists
//! and delivers, an id it does not list is refused at open, and on PipeWire and WASAPI the default
//! output's monitor is listed, with the alias that resolves to it ahead of it.
//!
//! Audio tier — needs a reachable audio backend with a capture device. Each test but the last
//! captures and never plays; the last plays a tone into the default output and is audible unless
//! that output is a null sink, so it runs under `audible-hardware-tests` only.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use streamlib_engine::core::context::{
    AudioBlockRequestedByDevice, AudioSampleFormat, DEFAULT_OUTPUT_MONITOR_DEVICE_ID,
    open_playback_stream_in_requested_format,
};
use streamlib_engine::core::context::{
    AudioClockConfig, AudioDeviceStreamRequest, CaptureDeviceAccessPrompting,
    CapturedAudioBlockFromDevice, RequestedAudioStreamFormat, SharedAudioDeviceBackend,
    SoftwareAudioClock, list_audio_capture_devices, open_capture_stream_in_requested_format,
    probe_audio_device_backend,
};

#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
use rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// A capture that has delivered nothing in this long did not open on a working device.
const FIRST_BLOCK_DEADLINE: Duration = Duration::from_secs(10);

/// The arm the chain chose, or `None`, printing the skip line, where it found no audio.
fn a_real_audio_arm_or_skip() -> Option<SharedAudioDeviceBackend> {
    let backend = probe_audio_device_backend();
    if backend.backend_name() == "silent-null" {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
        return None;
    }
    Some(backend)
}

/// A capture request on `device_id` as Microphone Source makes one.
fn a_capture_request_for(device_id: &str) -> AudioDeviceStreamRequest {
    AudioDeviceStreamRequest {
        device_id: Some(device_id.to_owned()),
        deviceless_pacing_clock: Arc::new(SoftwareAudioClock::new(AudioClockConfig::new(
            48_000, 512,
        ))),
        capture_device_access_prompting: CaptureDeviceAccessPrompting::MayAskTheUser,
        requested_format: RequestedAudioStreamFormat::default(),
    }
}

/// Open `device_id` the way Microphone Source does and wait for its first block.
fn the_first_block_of(backend: &SharedAudioDeviceBackend, device_id: &str) -> Result<(), String> {
    let mut capture_stream = open_capture_stream_in_requested_format(
        backend.as_ref(),
        &a_capture_request_for(device_id),
    )
    .map_err(|refusal| format!("did not open: {refusal}"))?;
    let (delivered_sender, delivered_receiver) = mpsc::channel();
    capture_stream
        .start_delivering_to(Box::new(move |block: CapturedAudioBlockFromDevice<'_>| {
            let _ = delivered_sender.send(block.sample_count);
        }))
        .map_err(|refusal| format!("did not start delivering: {refusal}"))?;
    let delivered = delivered_receiver.recv_timeout(FIRST_BLOCK_DEADLINE);
    capture_stream
        .stop_delivering()
        .map_err(|refusal| format!("did not stop: {refusal}"))?;
    delivered
        .map(|_| ())
        .map_err(|_| format!("delivered no block in {FIRST_BLOCK_DEADLINE:?}"))
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable audio backend with a capture device. Run with --features streamlib/hardware-tests"
)]
fn every_capture_device_the_arm_lists_opens_by_its_id_and_delivers() {
    let Some(backend) = a_real_audio_arm_or_skip() else {
        return;
    };
    let devices = list_audio_capture_devices(backend.as_ref()).expect("the arm lists its devices");
    assert!(
        !devices.is_empty(),
        "the {} arm lists no capture device",
        backend.backend_name()
    );
    let refused: Vec<String> = devices
        .iter()
        .filter_map(|device| {
            let outcome = the_first_block_of(&backend, &device.id);
            eprintln!(
                "{} {:?} '{}' ({}): {}",
                backend.backend_name(),
                device.kind,
                device.id,
                device.name,
                match &outcome {
                    Ok(()) => "opened and delivered",
                    Err(refusal) => refusal.as_str(),
                }
            );
            outcome
                .err()
                .map(|refusal| format!("'{}': {refusal}", device.id))
        })
        .collect();
    assert!(
        refused.is_empty(),
        "listed devices that do not capture: {refused:?}"
    );
}

/// An id no backend lists, spelled the way PipeWire names an ALSA source.
const A_CAPTURE_DEVICE_ID_THAT_IS_NOT_ATTACHED: &str = "alsa_input.usb-gone.mono";

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable audio backend with a capture device. Run with --features streamlib/hardware-tests"
)]
fn a_capture_device_id_the_arm_does_not_list_is_refused_at_open_rather_than_opening_another() {
    let Some(backend) = a_real_audio_arm_or_skip() else {
        return;
    };
    let refusal = match the_first_block_of(&backend, A_CAPTURE_DEVICE_ID_THAT_IS_NOT_ATTACHED) {
        Ok(()) => panic!(
            "the {} arm opened '{A_CAPTURE_DEVICE_ID_THAT_IS_NOT_ATTACHED}', which is not \
             attached, and delivered from another device",
            backend.backend_name()
        ),
        Err(refusal) => refusal,
    };
    eprintln!("{}: {refusal}", backend.backend_name());
    assert!(
        refusal.starts_with("did not open:")
            && refusal.contains(A_CAPTURE_DEVICE_ID_THAT_IS_NOT_ATTACHED),
        "refused at open, naming the id: {refusal}"
    );
    if backend.backend_name() == "pipewire" {
        let listed = backend.list_capture_devices().expect("the arm lists");
        assert!(
            listed
                .devices
                .iter()
                .any(|device| refusal.contains(&device.id)),
            "the refusal names the devices that are attached: {refusal}"
        );
    }
}

/// The arms that list an output's monitor on every machine with an output.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const CAPTURES_AN_OUTPUTS_MONITOR: [&str; 2] = ["pipewire", "wasapi"];

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session or Windows' audio service, with a default output. Run with --features streamlib/hardware-tests"
)]
fn the_arm_lists_the_default_outputs_monitor_behind_the_alias_that_resolves_to_it() {
    let Some(backend) = a_real_audio_arm_or_skip() else {
        return;
    };
    if !CAPTURES_AN_OUTPUTS_MONITOR.contains(&backend.backend_name()) {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
        return;
    }
    let listing = backend
        .list_capture_devices()
        .expect("the arm lists its devices");
    let default_output_monitor = listing
        .default_output_monitor_device_id
        .clone()
        .expect("the machine has a default output");
    let ids: Vec<String> = listing
        .devices_with_the_default_output_monitor_alias()
        .into_iter()
        .map(|device| device.id)
        .collect();
    let alias_position = ids
        .iter()
        .position(|id| id == DEFAULT_OUTPUT_MONITOR_DEVICE_ID)
        .expect("the alias is listed");
    assert_eq!(
        ids.get(alias_position + 1),
        Some(&default_output_monitor),
        "the default output's monitor is the first monitor, right behind the alias: {ids:?}"
    );
}

/// The tone played into the default output: loud enough to read back off its monitor far above
/// silence, and quiet through a speaker.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const TONE_AMPLITUDE: f32 = 0.1;

#[cfg(any(target_os = "linux", target_os = "windows"))]
const TONE_FREQUENCY_HZ: f32 = 440.0;

/// How long the monitor is captured while the tone plays.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const MONITOR_CAPTURE_DURATION: Duration = Duration::from_millis(1500);

/// The peak the monitor must reach: half the tone's, far above a silent output's zeros.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const MONITOR_PEAK_MINIMUM: f32 = TONE_AMPLITUDE / 2.0;

/// The largest sample magnitude in one block of interleaved little-endian scalars.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn peak_of(interleaved_sample_bytes: &[u8], sample_format: AudioSampleFormat) -> f32 {
    match sample_format {
        AudioSampleFormat::F32 => interleaved_sample_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|scalar| f32::from_le_bytes(*scalar).abs())
            .fold(0.0, f32::max),
        AudioSampleFormat::I16 => interleaved_sample_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|scalar| f32::from(i16::from_le_bytes(*scalar)).abs() / 32_768.0)
            .fold(0.0, f32::max),
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
#[cfg_attr(
    not(feature = "audible-hardware-tests"),
    ignore = "audible unless the default output is a null sink — plays a tone into the default output and captures the default output's monitor. Run with --features streamlib-engine/audible-hardware-tests"
)]
fn the_alias_captures_what_the_default_output_plays() {
    let Some(backend) = a_real_audio_arm_or_skip() else {
        return;
    };
    if !CAPTURES_AN_OUTPUTS_MONITOR.contains(&backend.backend_name()) {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
        return;
    }

    let mut playback_stream = open_playback_stream_in_requested_format(
        backend.as_ref(),
        &AudioDeviceStreamRequest {
            device_id: None,
            deviceless_pacing_clock: Arc::new(SoftwareAudioClock::new(AudioClockConfig::new(
                48_000, 512,
            ))),
            capture_device_access_prompting: CaptureDeviceAccessPrompting::MayAskTheUser,
            requested_format: RequestedAudioStreamFormat {
                sample_rate: Some(48_000),
                channels: Some(1),
                sample_format: Some(AudioSampleFormat::F32),
            },
        },
    )
    .expect("the default output opens");
    let samples_played = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let samples_played_by_the_hand_off = Arc::clone(&samples_played);
    playback_stream
        .start_requesting_from(Box::new(
            move |requested: AudioBlockRequestedByDevice<'_>| {
                let first_sample = samples_played_by_the_hand_off.fetch_add(
                    u64::from(requested.sample_count),
                    std::sync::atomic::Ordering::Relaxed,
                );
                for (offset, scalar) in requested
                    .interleaved_sample_bytes_to_fill
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    let phase =
                        (first_sample + offset as u64) as f32 * TONE_FREQUENCY_HZ / 48_000.0;
                    let sample = TONE_AMPLITUDE * (phase * std::f32::consts::TAU).sin();
                    *scalar = sample.to_le_bytes();
                }
            },
        ))
        .expect("the default output asks for samples");

    let mut capture_stream = open_capture_stream_in_requested_format(
        backend.as_ref(),
        &a_capture_request_for(DEFAULT_OUTPUT_MONITOR_DEVICE_ID),
    )
    .expect("the default output's monitor opens through the alias");
    let sample_format = capture_stream.stream_format().sample_format;
    let (peak_sender, peak_receiver) = mpsc::channel();
    capture_stream
        .start_delivering_to(Box::new(move |block: CapturedAudioBlockFromDevice<'_>| {
            let _ = peak_sender.send(peak_of(block.interleaved_sample_bytes, sample_format));
        }))
        .expect("the monitor delivers");
    std::thread::sleep(MONITOR_CAPTURE_DURATION);
    capture_stream.stop_delivering().expect("the monitor stops");
    playback_stream.stop_requesting().expect("the output stops");

    let peak = peak_receiver.try_iter().fold(0.0, f32::max);
    eprintln!(
        "the alias captured a peak of {peak:.3} while the default output played a {TONE_AMPLITUDE} \
         tone"
    );
    assert!(
        peak >= MONITOR_PEAK_MINIMUM,
        "the alias captured a peak of {peak}, below {MONITOR_PEAK_MINIMUM}: it is not the monitor \
         of the output the tone played into"
    );
}
