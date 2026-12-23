// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures and sound waiting to be sent, given out in the order of their stamps.

use std::collections::VecDeque;
use std::sync::Arc;

/// How much media may wait before it is dropped to stay live.
const LONGEST_WAITING_NS: i64 = 4_000_000_000;

/// How long one track waits for the other to say what comes next.
const LONGEST_WAIT_FOR_THE_OTHER_TRACK_NS: i64 = 500_000_000;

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

/// Media waiting for the connection, one queue a track.
#[derive(Debug)]
pub struct LiveMediaQueue {
    tracks: LiveTracks,
    pictures: VecDeque<StampedLiveMedia>,
    sounds: VecDeque<StampedLiveMedia>,
}

impl LiveMediaQueue {
    pub fn new(tracks: LiveTracks) -> Self {
        Self {
            tracks,
            pictures: VecDeque::new(),
            sounds: VecDeque::new(),
        }
    }

    /// Add `media`; whether the queue was too long and what waited in it was dropped.
    pub fn push(&mut self, media: StampedLiveMedia) -> bool {
        let too_long = self
            .oldest_timestamp_ns()
            .is_some_and(|oldest| media.timestamp_ns - oldest > LONGEST_WAITING_NS);
        if too_long {
            self.pictures.clear();
            self.sounds.clear();
        }
        match media.media {
            LiveMedia::Picture { .. } => self.pictures.push_back(media),
            LiveMedia::Sound { .. } => self.sounds.push_back(media),
        }
        too_long
    }

    /// Whether a live stream can start from what waits: a keyframe, or sound for one with no
    /// picture.
    pub fn can_start_a_live_stream(&self) -> bool {
        if self.tracks.video {
            self.pictures.iter().any(StampedLiveMedia::is_a_keyframe)
        } else {
            !self.sounds.is_empty()
        }
    }

    /// Drop what is older than the newest keyframe, so a live stream starts at the present.
    pub fn drop_what_is_older_than_the_newest_keyframe(&mut self) {
        let Some(newest_keyframe) = self
            .pictures
            .iter()
            .rposition(StampedLiveMedia::is_a_keyframe)
        else {
            return;
        };
        self.pictures.drain(..newest_keyframe);
        let start_ns = self.pictures[0].timestamp_ns;
        self.sounds.retain(|sound| sound.timestamp_ns >= start_ns);
    }

    /// The media stamped earliest, once the other track cannot hold any stamped earlier, or has
    /// been silent too long to wait for.
    pub fn pop_next(&mut self) -> Option<StampedLiveMedia> {
        match self.track_to_pop_from()? {
            LiveTrack::Pictures => self.pictures.pop_front(),
            LiveTrack::Sounds => self.sounds.pop_front(),
        }
    }

    pub fn has_next(&self) -> bool {
        self.track_to_pop_from().is_some()
    }

    pub fn sound_configuration(&self) -> Option<Arc<AacConfiguration>> {
        self.sounds.front().and_then(|sound| match &sound.media {
            LiveMedia::Sound { configuration, .. } => Some(configuration.clone()),
            LiveMedia::Picture { .. } => None,
        })
    }

    fn track_to_pop_from(&self) -> Option<LiveTrack> {
        let waited_long_enough = |track: &VecDeque<StampedLiveMedia>| {
            track
                .front()
                .zip(track.back())
                .is_some_and(|(oldest, newest)| {
                    newest.timestamp_ns - oldest.timestamp_ns >= LONGEST_WAIT_FOR_THE_OTHER_TRACK_NS
                })
        };
        match (self.pictures.front(), self.sounds.front()) {
            (Some(picture), Some(sound)) if picture.timestamp_ns <= sound.timestamp_ns => {
                Some(LiveTrack::Pictures)
            }
            (Some(_), Some(_)) => Some(LiveTrack::Sounds),
            (Some(_), None) => (!self.tracks.audio || waited_long_enough(&self.pictures))
                .then_some(LiveTrack::Pictures),
            (None, Some(_)) => (!self.tracks.video || waited_long_enough(&self.sounds))
                .then_some(LiveTrack::Sounds),
            (None, None) => None,
        }
    }

    fn oldest_timestamp_ns(&self) -> Option<i64> {
        [&self.pictures, &self.sounds]
            .into_iter()
            .filter_map(|track| track.front())
            .map(|media| media.timestamp_ns)
            .min()
    }
}

#[cfg(test)]
mod tests;
