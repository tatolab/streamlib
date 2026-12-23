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

fn popped_ms(queue: &mut LiveMediaQueue) -> Vec<i64> {
    std::iter::from_fn(|| queue.pop_next())
        .map(|media| media.timestamp_ns / MILLISECOND_NS)
        .collect()
}

#[test]
fn media_leaves_in_the_order_of_its_stamps_though_sound_arrives_later() {
    let mut queue = LiveMediaQueue::new(PICTURE_AND_SOUND);
    for media in [picture(0, true), picture(33, false), picture(66, false)] {
        queue.push(media);
    }
    assert_eq!(queue.pop_next(), None, "sound may still come for 0 ms");
    for media in [sound(10), sound(31), sound(52)] {
        queue.push(media);
    }
    assert_eq!(popped_ms(&mut queue), [0, 10, 31, 33, 52]);
}

#[test]
fn a_track_whose_other_track_fell_silent_leaves_after_half_a_second() {
    let mut queue = LiveMediaQueue::new(PICTURE_AND_SOUND);
    for at_ms in (0..=600).step_by(100) {
        queue.push(picture(at_ms, at_ms == 0));
    }
    assert_eq!(popped_ms(&mut queue), [0, 100]);
}

#[test]
fn media_waiting_too_long_is_dropped_and_said_to_be() {
    let mut queue = LiveMediaQueue::new(PICTURE_AND_SOUND);
    assert!(!queue.push(picture(0, true)));
    assert!(!queue.push(sound(4_000)));
    assert!(queue.push(picture(4_001, false)));
    assert!(!queue.can_start_a_live_stream());
}

#[test]
fn a_live_stream_starts_at_the_newest_keyframe_and_the_sound_from_then_on() {
    let mut queue = LiveMediaQueue::new(PICTURE_AND_SOUND);
    for media in [picture(0, true), picture(100, true), picture(133, false)] {
        queue.push(media);
    }
    for media in [sound(90), sound(110), sound(140)] {
        queue.push(media);
    }
    queue.drop_what_is_older_than_the_newest_keyframe();
    assert_eq!(popped_ms(&mut queue), [100, 110, 133]);
}
