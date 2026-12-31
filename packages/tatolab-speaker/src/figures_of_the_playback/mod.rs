// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the device's callback tells a recording and the live figures of each period it plays.
//! Only the device's one thread calls in here, so its counters are atomic for sharing, not for racing.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tatolab_module_sdk::{ModuleHost, ModuleHostAudioStreamFormat};

use crate::audio_samples_awaiting_playback_ring::{
    AudioSamplesAwaitingPlaybackRing, FilledDevicePeriod,
};

#[cfg(test)]
mod tests;

const THE_DEVICE_TAKES_A_BLOCK: &str = "device takes a block";
const RAN_DRY: &str = "ran dry";
const SOUND_WAITING_LOWEST_EACH_SECOND: &str = "sound waiting, lowest each second, ms";
const SILENCE_PLAYED: &str = "silence played, ms";
pub(crate) const BLOCKS_REFUSED: &str = "blocks refused";

/// One playback's figures, and the ring its device's callback plays from.
pub(crate) struct PlaybackThatIsMeasured {
    module_host: ModuleHost,
    samples_awaiting_playback: Arc<AudioSamplesAwaitingPlaybackRing>,
    bytes_in_a_second: u64,
    lowest_each_second: LowestSoundWaitingEachSecond,
}

impl PlaybackThatIsMeasured {
    /// Name every figure at once, so a playback nothing goes wrong with reads zero, not nothing.
    pub(crate) fn begun(
        module_host: ModuleHost,
        stream_format: ModuleHostAudioStreamFormat,
        samples_awaiting_playback: Arc<AudioSamplesAwaitingPlaybackRing>,
    ) -> Self {
        for counted_from_zero in [SILENCE_PLAYED, BLOCKS_REFUSED] {
            module_host.report_value(counted_from_zero, 0.0);
        }
        let bytes_in_a_second = u64::from(stream_format.sample_rate)
            * u64::from(stream_format.channels)
            * stream_format.sample_format.bytes_per_sample() as u64;
        Self {
            module_host,
            samples_awaiting_playback,
            bytes_in_a_second,
            lowest_each_second: LowestSoundWaitingEachSecond::of(bytes_in_a_second),
        }
    }

    /// Play the next of what is queued into the device's buffer, and measure it.
    pub(crate) fn fill_one_device_period(&self, interleaved_sample_bytes_to_fill: &mut [u8]) {
        let _the_device_takes_a_block = self.module_host.timed_block(THE_DEVICE_TAKES_A_BLOCK);
        let taken_byte_count = interleaved_sample_bytes_to_fill.len() as u64;
        let FilledDevicePeriod::Playing {
            silent_byte_count,
            still_queued_byte_count,
        } = self
            .samples_awaiting_playback
            .fill_one_device_period(interleaved_sample_bytes_to_fill)
        else {
            return;
        };
        if silent_byte_count > 0 {
            let _ran_dry = self.module_host.timed_block(RAN_DRY);
            self.module_host.report_value(
                SILENCE_PLAYED,
                self.milliseconds_in(self.samples_awaiting_playback.underrun_byte_count()),
            );
        }
        if let Some(lowest_byte_count) = self
            .lowest_each_second
            .after_a_period(taken_byte_count, still_queued_byte_count as u64)
        {
            self.module_host.report_value(
                SOUND_WAITING_LOWEST_EACH_SECOND,
                self.milliseconds_in(lowest_byte_count),
            );
        }
    }

    fn milliseconds_in(&self, byte_count: u64) -> f64 {
        byte_count as f64 * 1_000.0 / self.bytes_in_a_second.max(1) as f64
    }
}

/// The least that was left queued in each second of sound the device played. An average would
/// hide the one period that ran dry.
struct LowestSoundWaitingEachSecond {
    bytes_in_a_second: u64,
    bytes_played_this_second: AtomicU64,
    lowest_this_second: AtomicU64,
}

impl LowestSoundWaitingEachSecond {
    fn of(bytes_in_a_second: u64) -> Self {
        Self {
            bytes_in_a_second,
            bytes_played_this_second: AtomicU64::new(0),
            lowest_this_second: AtomicU64::new(u64::MAX),
        }
    }

    /// Count a period the device took, which left `still_queued`. Answers the lowest of the
    /// second it completes.
    fn after_a_period(&self, taken: u64, still_queued: u64) -> Option<u64> {
        let lowest = still_queued.min(self.lowest_this_second.load(Ordering::Relaxed));
        let played = self.bytes_played_this_second.load(Ordering::Relaxed) + taken;
        let the_second_is_over = played >= self.bytes_in_a_second;
        let (played, kept_lowest) = if the_second_is_over {
            (0, u64::MAX)
        } else {
            (played, lowest)
        };
        self.bytes_played_this_second
            .store(played, Ordering::Relaxed);
        self.lowest_this_second
            .store(kept_lowest, Ordering::Relaxed);
        the_second_is_over.then_some(lowest)
    }
}
