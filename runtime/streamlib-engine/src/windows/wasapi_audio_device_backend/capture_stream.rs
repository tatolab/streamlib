// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A capture stream: each packet the device delivers, stamped with the device's own time.

use std::sync::Arc;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR,
};

use crate::core::Result;
use crate::core::context::{
    AudioCaptureStream, AudioDeviceStreamRequest, AudioStreamFormat, CapturedAudioBlockFromDevice,
    CapturedAudioBlockHandOff, DeviceStreamFailureRecorder, DeviceStreamLivenessReport,
};
use crate::core::media_clock::MediaClock;

use super::WasapiStreamDirection;
use super::audio_endpoints::WindowsAudioEndpoints;
use super::opened_audio_client::{OpenedAudioClient, WasapiTransferClient};
use super::stream_thread_and_device_following::{MovesSamplesThroughAHandOff, WasapiStream};

/// One WASAPI capture stream, on an input or on an output's monitor.
pub(super) struct WasapiCaptureStream {
    stream: WasapiStream,
}

impl WasapiCaptureStream {
    pub(super) fn open(
        endpoints: &Arc<WindowsAudioEndpoints>,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Self> {
        WasapiStream::open(endpoints, WasapiStreamDirection::Capture, request)
            .map(|stream| Self { stream })
    }
}

impl AudioCaptureStream for WasapiCaptureStream {
    fn stream_format(&self) -> AudioStreamFormat {
        self.stream.stream_format
    }

    fn liveness_report(&self) -> DeviceStreamLivenessReport {
        self.stream.liveness_report.clone()
    }

    fn start_delivering_to(&mut self, hand_off: CapturedAudioBlockHandOff) -> Result<()> {
        let stream_format = self.stream.stream_format;
        let failure_recorder = self.stream.failure_recorder.clone();
        self.stream.start(DeliversCapturedPackets {
            failure_recorder,
            hand_off,
            stream_format,
            silence: Vec::new(),
            end_of_the_last_packet_ns: None,
        })
    }

    fn stop_delivering(&mut self) -> Result<()> {
        self.stream.stop()
    }
}

struct DeliversCapturedPackets {
    failure_recorder: DeviceStreamFailureRecorder,
    hand_off: CapturedAudioBlockHandOff,
    stream_format: AudioStreamFormat,
    /// Zeros for a packet Windows calls silent, whose bytes it leaves undefined.
    silence: Vec<u8>,
    end_of_the_last_packet_ns: Option<i64>,
}

impl MovesSamplesThroughAHandOff for DeliversCapturedPackets {
    fn follow_another_client(&mut self) {
        self.end_of_the_last_packet_ns = None;
    }

    fn move_what_is_ready(&mut self, client: &OpenedAudioClient) -> windows::core::Result<bool> {
        let WasapiTransferClient::Capture(capture_client) = &client.transfer_client else {
            return Ok(false);
        };
        let mut moved = false;
        // SAFETY: an initialized capture client. Each packet's bytes are Windows' own until it is
        // released, and are read only before that.
        unsafe {
            while capture_client.GetNextPacketSize()? > 0 {
                let mut packet = std::ptr::null_mut();
                let mut sample_count = 0;
                let mut flags = 0;
                let mut device_time_in_hundred_nanosecond_units = 0;
                capture_client.GetBuffer(
                    &raw mut packet,
                    &raw mut sample_count,
                    &raw mut flags,
                    None,
                    Some(&raw mut device_time_in_hundred_nanosecond_units),
                )?;
                if sample_count == 0 {
                    break;
                }
                let byte_count = self.stream_format.interleaved_byte_count_for(sample_count);
                let packet_is_silent = has_flag(flags, AUDCLNT_BUFFERFLAGS_SILENT.0);
                if packet_is_silent {
                    self.silence.resize(byte_count.max(self.silence.len()), 0);
                }
                let duration_ns = i64::from(sample_count) * 1_000_000_000
                    / i64::from(self.stream_format.sample_rate);
                let samples_were_lost = has_flag(flags, AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0);
                let end_of_the_packet_this_follows_ns = self
                    .end_of_the_last_packet_ns
                    .filter(|_| !samples_were_lost);
                let first_sample_timestamp_ns = when_a_packet_began(
                    (!has_flag(flags, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0))
                        .then_some(device_time_in_hundred_nanosecond_units),
                    end_of_the_packet_this_follows_ns,
                    || MediaClock::now().as_nanos() as i64 - duration_ns,
                );
                if samples_were_lost && self.end_of_the_last_packet_ns.is_some() {
                    self.failure_recorder.record_that_the_device_lost_sound();
                    tracing::debug!(
                        device = %client.endpoint_name,
                        "WASAPI capture lost samples; the gap is derivable from the timestamps of \
                         the blocks either side of it"
                    );
                }
                self.end_of_the_last_packet_ns = Some(first_sample_timestamp_ns + duration_ns);
                (self.hand_off)(CapturedAudioBlockFromDevice {
                    interleaved_sample_bytes: if packet_is_silent {
                        &self.silence[..byte_count]
                    } else {
                        std::slice::from_raw_parts(packet, byte_count)
                    },
                    sample_count,
                    first_sample_timestamp_ns,
                });
                capture_client.ReleaseBuffer(sample_count)?;
                moved = true;
            }
        }
        Ok(moved)
    }
}

fn has_flag(flags: u32, flag: i32) -> bool {
    flags & flag as u32 != 0
}

/// When a packet's first sample was captured, in [`MediaClock`]'s domain: the device's own time
/// where it gave one, else where the packet it follows on ended, else what `without_either` says.
pub(super) fn when_a_packet_began(
    device_time_in_hundred_nanosecond_units: Option<u64>,
    end_of_the_last_packet_ns: Option<i64>,
    without_either: impl FnOnce() -> i64,
) -> i64 {
    device_time_in_hundred_nanosecond_units
        .and_then(|time| i64::try_from(time).ok()?.checked_mul(100))
        .or(end_of_the_last_packet_ns)
        .unwrap_or_else(without_either)
}
