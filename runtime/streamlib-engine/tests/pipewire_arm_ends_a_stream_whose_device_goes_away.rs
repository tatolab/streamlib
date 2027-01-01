// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The PipeWire arm against a real session that takes a named device away: in both directions, a
//! stream whose sink leaves, or whose links are destroyed while its sink stays, ends with a reason
//! and never moves to the session default; and a sink the session does not list is refused at open.
//!
//! Audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Everything
//! plays into that sink, so nothing is heard.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use streamlib_engine::core::context::{
    AudioBlockRequestedByDevice, AudioCaptureStream, AudioClockConfig, AudioDeviceStreamRequest,
    AudioPlaybackStream, CaptureDeviceAccessPrompting, CapturedAudioBlockFromDevice,
    DeviceStreamLivenessReport, RequestedAudioStreamFormat, SharedAudioDeviceBackend,
    SoftwareAudioClock, WhyTheDeviceStreamEnded, probe_audio_device_backend,
};
use streamlib_engine::core::error::WhyTheDeviceRefused;

#[path = "support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
use rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// A stream that has moved no block in this long did not open on a working device.
const FIRST_BLOCK_DEADLINE: Duration = Duration::from_secs(10);

/// How long a stream that lost its device may take to say so.
const LOST_DEVICE_FAILURE_DEADLINE: Duration = Duration::from_secs(5);

/// How long an ended stream is watched for a block moved to or from another device.
const AFTER_THE_FAILURE_WATCH: Duration = Duration::from_secs(1);

const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// An id no session lists, spelled the way PipeWire names an ALSA sink.
const A_SINK_THAT_IS_NOT_ATTACHED: &str = "alsa_output.usb-gone.analog-stereo";

/// The PipeWire arm where the fixture can add a sink to its session, or `None`, printing the skip
/// line.
fn pipewire_arm_or_skip() -> Option<SharedAudioDeviceBackend> {
    let backend = probe_audio_device_backend();
    if backend.backend_name() != "pipewire" || fixture_null_sink_script("unused", "check").is_err()
    {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
        return None;
    }
    Some(backend)
}

/// Run `virtual_audio_device.sh` on the sink `sink_name`.
fn fixture_null_sink_script(sink_name: &str, verb: &str) -> Result<(), String> {
    let output = std::process::Command::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/virtual_audio_device.sh"
    ))
    .arg(verb)
    .env("STREAMLIB_FIXTURE_AUDIO_SINK_NAME", sink_name)
    .output()
    .map_err(|refusal| format!("the fixture did not run: {refusal}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{} {}",
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// A null sink of one test's own, removed when this drops so a failed test leaves none behind.
struct FixtureNullSink {
    sink_name: String,
}

impl FixtureNullSink {
    fn add(purpose: &str) -> Self {
        let sink_name = format!("streamlib-fixture-{purpose}-{}", std::process::id());
        fixture_null_sink_script(&sink_name, "start").expect("the fixture adds its null sink");
        Self { sink_name }
    }

    fn lose_by(&self, loss: DeviceLoss) {
        let verb = match loss {
            DeviceLoss::TheSinkLeavesTheSession => "stop",
            DeviceLoss::ItsLinksAreDestroyed => "unlink",
        };
        fixture_null_sink_script(&self.sink_name, verb)
            .unwrap_or_else(|refusal| panic!("the fixture's {verb}: {refusal}"));
    }
}

impl Drop for FixtureNullSink {
    fn drop(&mut self) {
        let _ = fixture_null_sink_script(&self.sink_name, "stop");
    }
}

#[derive(Debug, Clone, Copy)]
enum DeviceLoss {
    TheSinkLeavesTheSession,
    /// What a session manager that only unlinks a stream leaves behind: the sink stays and the
    /// session tells the stream nothing.
    ItsLinksAreDestroyed,
}

fn a_request_for(device_id: &str) -> AudioDeviceStreamRequest {
    AudioDeviceStreamRequest {
        device_id: Some(device_id.to_owned()),
        deviceless_pacing_clock: Arc::new(SoftwareAudioClock::new(AudioClockConfig::new(
            48_000, 512,
        ))),
        capture_device_access_prompting: CaptureDeviceAccessPrompting::MayAskTheUser,
        requested_format: RequestedAudioStreamFormat::default(),
    }
}

/// An open stream that counts the blocks it moves. Held for the length of a test.
struct StreamUnderTest<OpenStream> {
    _open_stream: OpenStream,
    liveness_report: DeviceStreamLivenessReport,
    blocks_moved: Arc<AtomicU64>,
}

fn a_capture_of_the_monitor_of(
    backend: &SharedAudioDeviceBackend,
    sink: &FixtureNullSink,
) -> StreamUnderTest<Box<dyn AudioCaptureStream>> {
    let mut capture_stream = backend
        .open_capture_stream(&a_request_for(&format!("{}.monitor", sink.sink_name)))
        .expect("the sink's monitor opens");
    let blocks_moved = Arc::new(AtomicU64::new(0));
    let blocks_delivered = Arc::clone(&blocks_moved);
    capture_stream
        .start_delivering_to(Box::new(move |_: CapturedAudioBlockFromDevice<'_>| {
            blocks_delivered.fetch_add(1, Ordering::Relaxed);
        }))
        .expect("the monitor delivers");
    StreamUnderTest {
        liveness_report: capture_stream.liveness_report(),
        _open_stream: capture_stream,
        blocks_moved,
    }
}

fn a_playback_into(
    backend: &SharedAudioDeviceBackend,
    sink: &FixtureNullSink,
) -> StreamUnderTest<Box<dyn AudioPlaybackStream>> {
    let mut playback_stream = backend
        .open_playback_stream(&a_request_for(&sink.sink_name))
        .expect("the sink opens");
    let blocks_moved = Arc::new(AtomicU64::new(0));
    let blocks_requested = Arc::clone(&blocks_moved);
    playback_stream
        .start_requesting_from(Box::new(
            move |requested: AudioBlockRequestedByDevice<'_>| {
                requested.interleaved_sample_bytes_to_fill.fill(0);
                blocks_requested.fetch_add(1, Ordering::Relaxed);
            },
        ))
        .expect("the sink asks for samples");
    StreamUnderTest {
        liveness_report: playback_stream.liveness_report(),
        _open_stream: playback_stream,
        blocks_moved,
    }
}

/// Poll until `condition` holds or `deadline` passes, returning whether it held.
fn holds_within(deadline: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let started_at = Instant::now();
    while !condition() {
        if started_at.elapsed() > deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    true
}

fn assert_losing_the_sink_ends_the_stream<OpenStream>(
    stream: &StreamUnderTest<OpenStream>,
    sink: &FixtureNullSink,
    loss: DeviceLoss,
) {
    assert!(
        holds_within(FIRST_BLOCK_DEADLINE, || stream
            .blocks_moved
            .load(Ordering::Relaxed)
            > 0),
        "'{}' moved no block in {FIRST_BLOCK_DEADLINE:?}",
        sink.sink_name
    );

    sink.lose_by(loss);

    assert!(
        holds_within(LOST_DEVICE_FAILURE_DEADLINE, || stream
            .liveness_report
            .failure_that_ended_the_stream()
            .is_some()),
        "{loss:?}: the stream on '{}' reported no failure in {LOST_DEVICE_FAILURE_DEADLINE:?}",
        sink.sink_name
    );
    let failure = stream
        .liveness_report
        .failure_that_ended_the_stream()
        .expect("just seen");
    eprintln!("{loss:?}: {failure}");
    assert_eq!(
        failure.why(),
        WhyTheDeviceStreamEnded::ItsDeviceStoppedServing(WhyTheDeviceRefused::Missing),
        "{loss:?}: its node shows a device gone: {failure}"
    );

    stream.blocks_moved.store(0, Ordering::Relaxed);
    std::thread::sleep(AFTER_THE_FAILURE_WATCH);
    assert_eq!(
        stream.blocks_moved.load(Ordering::Relaxed),
        0,
        "{loss:?}: the stream on '{}' went on with another device",
        sink.sink_name
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Run with --features streamlib/hardware-tests"
)]
fn a_capture_stream_whose_device_goes_away_fails_rather_than_moving_to_the_default() {
    let Some(backend) = pipewire_arm_or_skip() else {
        return;
    };
    let sink = FixtureNullSink::add("capture-sink-leaves");
    let stream = a_capture_of_the_monitor_of(&backend, &sink);
    assert_losing_the_sink_ends_the_stream(&stream, &sink, DeviceLoss::TheSinkLeavesTheSession);
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Run with --features streamlib/hardware-tests"
)]
fn a_capture_stream_left_unlinked_from_its_device_fails_rather_than_stalling() {
    let Some(backend) = pipewire_arm_or_skip() else {
        return;
    };
    let sink = FixtureNullSink::add("capture-unlinked");
    let stream = a_capture_of_the_monitor_of(&backend, &sink);
    assert_losing_the_sink_ends_the_stream(&stream, &sink, DeviceLoss::ItsLinksAreDestroyed);
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Run with --features streamlib/hardware-tests"
)]
fn a_playback_stream_whose_sink_goes_away_fails_rather_than_moving_to_the_default() {
    let Some(backend) = pipewire_arm_or_skip() else {
        return;
    };
    let sink = FixtureNullSink::add("playback-sink-leaves");
    let stream = a_playback_into(&backend, &sink);
    assert_losing_the_sink_ends_the_stream(&stream, &sink, DeviceLoss::TheSinkLeavesTheSession);
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Run with --features streamlib/hardware-tests"
)]
fn a_playback_stream_left_unlinked_from_its_sink_fails_rather_than_stalling() {
    let Some(backend) = pipewire_arm_or_skip() else {
        return;
    };
    let sink = FixtureNullSink::add("playback-unlinked");
    let stream = a_playback_into(&backend, &sink);
    assert_losing_the_sink_ends_the_stream(&stream, &sink, DeviceLoss::ItsLinksAreDestroyed);
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "audio tier — needs a reachable PipeWire session the fixture can add a null sink to. Run with --features streamlib/hardware-tests"
)]
fn a_playback_device_id_the_session_does_not_list_is_refused_naming_the_sinks_that_are() {
    let Some(backend) = pipewire_arm_or_skip() else {
        return;
    };
    let sink = FixtureNullSink::add("playback-refusal");
    let refusal = match backend.open_playback_stream(&a_request_for(A_SINK_THAT_IS_NOT_ATTACHED)) {
        Ok(_) => panic!("'{A_SINK_THAT_IS_NOT_ATTACHED}' opened, and it is not attached"),
        Err(refusal) => refusal.to_string(),
    };
    assert!(
        refusal.contains(A_SINK_THAT_IS_NOT_ATTACHED) && refusal.contains(&sink.sink_name),
        "{refusal}"
    );
}
