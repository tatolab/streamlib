// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A playback stream: the hand-off fills the room the device made, a period at a time.

use std::sync::Arc;

use crate::core::Result;
use crate::core::context::{
    AudioBlockForPlaybackHandOff, AudioBlockRequestedByDevice, AudioDeviceStreamRequest,
    AudioPlaybackStream, AudioStreamFormat, DeviceStreamLivenessReport,
};

use super::WasapiStreamDirection;
use super::audio_endpoints::WindowsAudioEndpoints;
use super::opened_audio_client::{OpenedAudioClient, WasapiTransferClient};
use super::stream_thread_and_device_following::{MovesSamplesThroughAHandOff, WasapiStream};

/// One WASAPI playback stream.
pub(super) struct WasapiPlaybackStream {
    stream: WasapiStream,
}

impl WasapiPlaybackStream {
    pub(super) fn open(
        endpoints: &Arc<WindowsAudioEndpoints>,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Self> {
        WasapiStream::open(endpoints, WasapiStreamDirection::Playback, request)
            .map(|stream| Self { stream })
    }
}

impl AudioPlaybackStream for WasapiPlaybackStream {
    fn stream_format(&self) -> AudioStreamFormat {
        self.stream.stream_format
    }

    fn device_period_in_per_channel_samples(&self) -> Option<u32> {
        Some(self.stream.period_sample_count)
    }

    fn liveness_report(&self) -> DeviceStreamLivenessReport {
        self.stream.liveness_report.clone()
    }

    fn start_requesting_from(&mut self, hand_off: AudioBlockForPlaybackHandOff) -> Result<()> {
        let stream_format = self.stream.stream_format;
        self.stream.start(FillsTheRoomInTheDevice {
            hand_off,
            stream_format,
        })
    }

    fn stop_requesting(&mut self) -> Result<()> {
        self.stream.stop()
    }
}

struct FillsTheRoomInTheDevice {
    hand_off: AudioBlockForPlaybackHandOff,
    stream_format: AudioStreamFormat,
}

impl MovesSamplesThroughAHandOff for FillsTheRoomInTheDevice {
    fn move_what_is_ready(&mut self, client: &OpenedAudioClient) -> windows::core::Result<bool> {
        let WasapiTransferClient::Playback(render_client) = &client.transfer_client else {
            return Ok(false);
        };
        let mut room = client
            .buffer_sample_count
            .saturating_sub(client.buffered_sample_count()?);
        let moved = room > 0;
        while room > 0 {
            let sample_count = room.min(client.period_sample_count);
            let byte_count = self.stream_format.interleaved_byte_count_for(sample_count);
            // SAFETY: an initialized playback client with this much room. The bytes are this
            // thread's until they are released, and are zeroed before they are lent.
            unsafe {
                let buffer = render_client.GetBuffer(sample_count)?;
                std::ptr::write_bytes(buffer, 0, byte_count);
                (self.hand_off)(AudioBlockRequestedByDevice {
                    interleaved_sample_bytes_to_fill: std::slice::from_raw_parts_mut(
                        buffer, byte_count,
                    ),
                    sample_count,
                });
                render_client.ReleaseBuffer(sample_count, 0)?;
            }
            room -= sample_count;
        }
        Ok(moved)
    }
}
