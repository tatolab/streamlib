// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The `AacEncoder` body: one window of 1024 samples in, the access units it completes out.
//!
//! The encoder runs a few windows behind its input, because it chooses each block's transform
//! from the blocks after it, so a window's own access unit leaves with a later window.

use std::collections::VecDeque;

use rusty_aac::{AacEncoder, AacEncoderConfig, Error, audio_specific_config_bytes};

use crate::aac_encoder_refusal::AacEncoderRefusal;

/// The rate the input port's window contract resamples to.
pub const AAC_SAMPLE_RATE_HZ: u32 = 48_000;

/// Per-channel samples in one AAC-LC access unit.
pub const SAMPLES_IN_ONE_ACCESS_UNIT: usize = 1024;

const NANOSECONDS_IN_ONE_ACCESS_UNIT: i64 =
    SAMPLES_IN_ONE_ACCESS_UNIT as i64 * 1_000_000_000 / AAC_SAMPLE_RATE_HZ as i64;

/// The most channels an AAC channel configuration this encoder writes places.
pub const HIGHEST_CHANNEL_COUNT: u16 = 6;

/// One access unit with no ADTS header, stamped with the instant of the first sample a decoder
/// gives out for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AacAccessUnit {
    pub bytes: Vec<u8>,
    pub timestamp_ns: i64,
}

/// What the output port states before the first access unit of an encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AacEncoderPortStreamFacts {
    pub channel_count: u16,
    /// The `AudioSpecificConfig`, hex-encoded.
    pub codec_configuration_hex: String,
}

struct EncoderForOneChannelCount {
    encoder: AacEncoder,
    channels: u16,
    /// The stamp of each access unit still inside the encoder, oldest first.
    timestamps_ns_of_the_units_to_come: VecDeque<i64>,
}

/// Encodes windows of 1024 samples at 48 kHz into AAC-LC access units.
pub struct AudioWindowToAacAccessUnitEncoder {
    bitrate_bps: u32,
    encoder: Option<EncoderForOneChannelCount>,
    stream_facts_owed_to_the_port: Option<AacEncoderPortStreamFacts>,
    access_units_encoded: u64,
}

impl AudioWindowToAacAccessUnitEncoder {
    /// An encoder that takes its channel count from the first window it is handed.
    pub fn new(bitrate_bps: u32) -> Self {
        Self {
            bitrate_bps,
            encoder: None,
            stream_facts_owed_to_the_port: None,
            access_units_encoded: 0,
        }
    }

    /// Encode one window of interleaved samples, and give out every access unit now complete.
    ///
    /// A window of another channel count starts a new encoder, and what the one before it still
    /// held is dropped.
    pub fn encode_one_window(
        &mut self,
        interleaved_samples: &[f32],
        channels: u32,
        timestamp_ns: i64,
    ) -> Result<Vec<AacAccessUnit>, AacEncoderRefusal> {
        let channels = u16::try_from(channels)
            .ok()
            .filter(|channels| (1..=HIGHEST_CHANNEL_COUNT).contains(channels))
            .ok_or_else(|| {
                AacEncoderRefusal(format!(
                    "{channels} channels fit no AAC channel layout; it takes 1 to \
                     {HIGHEST_CHANNEL_COUNT}"
                ))
            })?;
        let expected_samples = SAMPLES_IN_ONE_ACCESS_UNIT * usize::from(channels);
        if interleaved_samples.len() != expected_samples {
            return Err(AacEncoderRefusal(format!(
                "a window carries {} samples, and {SAMPLES_IN_ONE_ACCESS_UNIT} in each of \
                 {channels} channels is {expected_samples}",
                interleaved_samples.len()
            )));
        }

        self.encoder.take_if(|encoder| encoder.channels != channels);
        let encoding = match &mut self.encoder {
            Some(encoding) => encoding,
            empty => {
                self.stream_facts_owed_to_the_port = Some(AacEncoderPortStreamFacts {
                    channel_count: channels,
                    codec_configuration_hex: hex_encoded(&audio_specific_config_bytes(
                        AAC_SAMPLE_RATE_HZ,
                        channels,
                    )),
                });
                empty.insert(EncoderForOneChannelCount::new(
                    self.bitrate_bps,
                    channels,
                    timestamp_ns,
                ))
            }
        };
        let access_units = encoding.encode(interleaved_samples, timestamp_ns)?;
        self.access_units_encoded += access_units.len() as u64;
        Ok(access_units)
    }

    /// The stream facts a new encoder owes the output port, once.
    pub fn take_stream_facts_owed_to_the_port(&mut self) -> Option<AacEncoderPortStreamFacts> {
        self.stream_facts_owed_to_the_port.take()
    }

    pub fn access_units_encoded(&self) -> u64 {
        self.access_units_encoded
    }
}

impl EncoderForOneChannelCount {
    fn new(bitrate_bps: u32, channels: u16, first_window_timestamp_ns: i64) -> Self {
        let mut encoder = AacEncoder::new(AacEncoderConfig {
            bitrate_bps,
            ..AacEncoderConfig::default()
        });
        encoder.set_streaming(true);
        Self {
            encoder,
            channels,
            // The first unit decodes to the encoder's priming, one unit ahead of the first window.
            timestamps_ns_of_the_units_to_come: VecDeque::from([
                first_window_timestamp_ns - NANOSECONDS_IN_ONE_ACCESS_UNIT
            ]),
        }
    }

    fn encode(
        &mut self,
        interleaved_samples: &[f32],
        timestamp_ns: i64,
    ) -> Result<Vec<AacAccessUnit>, AacEncoderRefusal> {
        let refused = |failure: Error| AacEncoderRefusal(format!("a window is refused: {failure}"));
        self.encoder
            .push_pcm(interleaved_samples, self.channels, AAC_SAMPLE_RATE_HZ)
            .map_err(refused)?;
        self.timestamps_ns_of_the_units_to_come
            .push_back(timestamp_ns);
        let mut access_units = Vec::new();
        loop {
            match self.encoder.next_packet() {
                Ok(packet) => {
                    let timestamp_ns = self
                        .timestamps_ns_of_the_units_to_come
                        .pop_front()
                        .ok_or_else(|| {
                            AacEncoderRefusal(
                                "the encoder gave out more access units than it was given windows"
                                    .into(),
                            )
                        })?;
                    access_units.push(AacAccessUnit {
                        bytes: packet.data,
                        timestamp_ns,
                    });
                }
                Err(Error::Again) => return Ok(access_units),
                Err(failure) => return Err(refused(failure)),
            }
        }
    }
}

fn hex_encoded(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests;
