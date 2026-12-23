// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures and sound waiting to be sent, given out in the order of their stamps.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How much media may wait before it is dropped to stay live.
const LONGEST_WAITING: Duration = Duration::from_secs(4);

/// How long one track waits for the other while the other keeps arriving, such as pictures that
/// go through a slow node the sound does not.
const LONGEST_WAIT_FOR_A_TRACK_RUNNING_BEHIND: Duration = Duration::from_secs(3);
/// How long one track waits for the other once the other fell silent.
const LONGEST_WAIT_FOR_A_SILENT_TRACK: Duration = Duration::from_millis(500);
const A_TRACK_FELL_SILENT_AFTER: Duration = Duration::from_secs(1);

/// The configuration a track of AAC is decoded with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AacConfiguration {
    pub audio_specific_config: Vec<u8>,
    pub sample_rate: u32,
    pub channel_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveMedia {
    /// One H.264 access unit in Annex B form.
    Picture {
        access_unit: Vec<u8>,
        keyframe: bool,
    },
    /// One AAC access unit with no ADTS header.
    Sound {
        access_unit: Vec<u8>,
        configuration: Arc<AacConfiguration>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StampedLiveMedia {
    pub media: LiveMedia,
    pub timestamp_ns: i64,
}

impl StampedLiveMedia {
    fn is_a_keyframe(&self) -> bool {
        matches!(self.media, LiveMedia::Picture { keyframe: true, .. })
    }
}

/// The tracks a live stream carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveTracks {
    pub video: bool,
    pub audio: bool,
}

enum LiveTrack {
    Pictures,
    Sounds,
}

#[derive(Debug)]
struct WaitingMedia {
    media: StampedLiveMedia,
    since: Instant,
}

/// The media of one track that waits, the earliest first.
#[derive(Debug, Default)]
struct WaitingTrack {
    waiting: VecDeque<WaitingMedia>,
    last_arrival: Option<Instant>,
}

impl WaitingTrack {
    fn push(&mut self, media: StampedLiveMedia, now: Instant) {
        self.last_arrival = Some(now);
        self.waiting.push_back(WaitingMedia { media, since: now });
    }

    fn pop(&mut self) -> Option<StampedLiveMedia> {
        self.waiting.pop_front().map(|waiting| waiting.media)
    }

    fn next_timestamp_ns(&self) -> Option<i64> {
        self.waiting
            .front()
            .map(|waiting| waiting.media.timestamp_ns)
    }

    fn has_waited(&self, now: Instant) -> Duration {
        self.waiting.front().map_or(Duration::ZERO, |waiting| {
            now.saturating_duration_since(waiting.since)
        })
    }

    /// How long the other track waits for this one while nothing of this one is here.
    fn is_waited_for(&self, now: Instant) -> Duration {
        let still_arriving = self
            .last_arrival
            .is_some_and(|last| now.saturating_duration_since(last) < A_TRACK_FELL_SILENT_AFTER);
        if still_arriving {
            LONGEST_WAIT_FOR_A_TRACK_RUNNING_BEHIND
        } else {
            LONGEST_WAIT_FOR_A_SILENT_TRACK
        }
    }
}

/// Media waiting for the connection, one queue a track.
#[derive(Debug)]
pub struct LiveMediaQueue {
    tracks: LiveTracks,
    pictures: WaitingTrack,
    sounds: WaitingTrack,
}

impl LiveMediaQueue {
    pub fn new(tracks: LiveTracks) -> Self {
        Self {
            tracks,
            pictures: WaitingTrack::default(),
            sounds: WaitingTrack::default(),
        }
    }

    /// Add `media`, which arrived `now`; whether media had waited too long and all of it was
    /// dropped.
    pub fn push(&mut self, media: StampedLiveMedia, now: Instant) -> bool {
        let too_long = [&self.pictures, &self.sounds]
            .into_iter()
            .any(|track| track.has_waited(now) > LONGEST_WAITING);
        if too_long {
            self.pictures.waiting.clear();
            self.sounds.waiting.clear();
        }
        match media.media {
            LiveMedia::Picture { .. } => self.pictures.push(media, now),
            LiveMedia::Sound { .. } => self.sounds.push(media, now),
        }
        too_long
    }

    /// Whether a live stream can start from what waits: a keyframe, or sound for one with no
    /// picture.
    pub fn can_start_a_live_stream(&self) -> bool {
        if self.tracks.video {
            self.newest_keyframe().is_some()
        } else {
            !self.sounds.waiting.is_empty()
        }
    }

    /// Drop what is older than the newest keyframe, so a live stream starts at the present.
    pub fn drop_what_is_older_than_the_newest_keyframe(&mut self) {
        let Some(newest_keyframe) = self.newest_keyframe() else {
            return;
        };
        self.pictures.waiting.drain(..newest_keyframe);
        if let Some(start_ns) = self.pictures.next_timestamp_ns() {
            self.sounds
                .waiting
                .retain(|sound| sound.media.timestamp_ns >= start_ns);
        }
    }

    /// The media stamped earliest, once the other track cannot hold any stamped earlier, or has
    /// been waited for long enough.
    pub fn pop_next(&mut self, now: Instant) -> Option<StampedLiveMedia> {
        match self.track_to_pop_from(now)? {
            LiveTrack::Pictures => self.pictures.pop(),
            LiveTrack::Sounds => self.sounds.pop(),
        }
    }

    pub fn has_next(&self, now: Instant) -> bool {
        self.track_to_pop_from(now).is_some()
    }

    pub fn sound_configuration(&self) -> Option<Arc<AacConfiguration>> {
        self.sounds
            .waiting
            .front()
            .and_then(|sound| match &sound.media.media {
                LiveMedia::Sound { configuration, .. } => Some(configuration.clone()),
                LiveMedia::Picture { .. } => None,
            })
    }

    fn newest_keyframe(&self) -> Option<usize> {
        self.pictures
            .waiting
            .iter()
            .rposition(|picture| picture.media.is_a_keyframe())
    }

    fn track_to_pop_from(&self, now: Instant) -> Option<LiveTrack> {
        let waited_for_the_other = |track: &WaitingTrack, other: &WaitingTrack| {
            track.has_waited(now) >= other.is_waited_for(now)
        };
        match (
            self.pictures.next_timestamp_ns(),
            self.sounds.next_timestamp_ns(),
        ) {
            (Some(picture_ns), Some(sound_ns)) if picture_ns <= sound_ns => {
                Some(LiveTrack::Pictures)
            }
            (Some(_), Some(_)) => Some(LiveTrack::Sounds),
            (Some(_), None) => (!self.tracks.audio
                || waited_for_the_other(&self.pictures, &self.sounds))
            .then_some(LiveTrack::Pictures),
            (None, Some(_)) => (!self.tracks.video
                || waited_for_the_other(&self.sounds, &self.pictures))
            .then_some(LiveTrack::Sounds),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests;
