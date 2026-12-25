// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const MILLISECOND_NS: i64 = 1_000_000;
const PICTURE_AND_SOUND: LiveTracks = LiveTracks {
    video: true,
    audio: true,
};

fn picture(at_ms: i64, keyframe: bool) -> StampedLiveMedia {
    StampedLiveMedia {
        media: LiveMedia::Picture {
            access_unit: Vec::new(),
            keyframe,
        },
        timestamp_ns: at_ms * MILLISECOND_NS,
    }
}

fn sound(at_ms: i64) -> StampedLiveMedia {
    StampedLiveMedia {
        media: LiveMedia::Sound {
            access_unit: Vec::new(),
            configuration: Arc::new(AacConfiguration {
                audio_specific_config: vec![0x11, 0x90],
                sample_rate: 48_000,
                channel_count: 2,
            }),
        },
        timestamp_ns: at_ms * MILLISECOND_NS,
    }
}

/// A queue whose media arrives when the test says it does.
struct TimedQueue {
    queue: LiveMediaQueue,
    start: Instant,
}

impl TimedQueue {
    fn new() -> Self {
        Self {
            queue: LiveMediaQueue::new(PICTURE_AND_SOUND),
            start: Instant::now(),
        }
    }

    fn at(&self, now_ms: u64) -> Instant {
        self.start + Duration::from_millis(now_ms)
    }

    fn push(&mut self, now_ms: u64, media: StampedLiveMedia) -> bool {
        self.queue.push(media, self.at(now_ms))
    }

    fn popped_ms(&mut self, now_ms: u64) -> Vec<i64> {
        let now = self.at(now_ms);
        std::iter::from_fn(|| self.queue.pop_next(now))
            .map(|media| media.timestamp_ns / MILLISECOND_NS)
            .collect()
    }
}

#[test]
fn media_leaves_in_the_order_of_its_stamps_though_sound_arrives_later() {
    let mut queue = TimedQueue::new();
    for media in [picture(0, true), picture(33, false), picture(66, false)] {
        queue.push(66, media);
    }
    assert!(
        queue.popped_ms(66).is_empty(),
        "sound may still come for 0 ms"
    );
    for media in [sound(10), sound(31), sound(52)] {
        queue.push(70, media);
    }
    assert_eq!(queue.popped_ms(70), [0, 10, 31, 33, 52]);
}

#[test]
fn pictures_that_run_a_second_behind_the_sound_still_leave_in_order() {
    let mut queue = TimedQueue::new();
    let mut left = Vec::new();
    for now_ms in (0..6_000).step_by(50) {
        queue.push(now_ms, sound(now_ms as i64));
        if now_ms >= 1_000 {
            queue.push(now_ms, picture(now_ms as i64 - 1_000, now_ms == 1_000));
        }
        // Until the first picture comes there is nothing to wait for but a silent track.
        if now_ms >= 1_000 {
            left.extend(queue.popped_ms(now_ms));
        }
    }
    assert!(left.len() > 150);
    assert!(left.is_sorted(), "{left:?}");
}

#[test]
fn a_track_whose_other_track_fell_silent_leaves_after_half_a_second() {
    let mut queue = TimedQueue::new();
    for at_ms in (0..=600).step_by(100) {
        queue.push(at_ms as u64, picture(at_ms, at_ms == 0));
    }
    assert_eq!(queue.popped_ms(600), [0, 100]);
}

#[test]
fn media_waiting_too_long_is_dropped_and_said_to_be() {
    let mut queue = TimedQueue::new();
    assert!(!queue.push(0, picture(0, true)));
    assert!(!queue.push(4_000, sound(4_000)));
    assert!(queue.push(4_001, picture(4_001, false)));
    assert!(!queue.queue.can_start_a_live_stream());
}

#[test]
fn a_pause_in_what_arrives_drops_nothing() {
    let mut queue = TimedQueue::new();
    queue.push(0, picture(0, true));
    assert_eq!(queue.popped_ms(500), [0]);
    assert!(!queue.push(10_000, picture(10_000, false)));
    assert!(!queue.push(10_001, sound(10_001)));
    assert_eq!(queue.popped_ms(10_001), [10_000]);
}

#[test]
fn a_live_stream_starts_at_the_newest_keyframe_and_the_sound_from_then_on() {
    let mut queue = TimedQueue::new();
    for media in [
        picture(0, true),
        picture(100, true),
        picture(133, false),
        sound(90),
        sound(110),
        sound(140),
    ] {
        queue.push(140, media);
    }
    queue.queue.drop_what_is_older_than_the_newest_keyframe();
    assert_eq!(queue.popped_ms(140), [100, 110, 133]);
}
