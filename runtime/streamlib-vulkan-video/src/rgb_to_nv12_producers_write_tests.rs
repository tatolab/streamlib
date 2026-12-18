// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which producer's write a frame imported from another process waits for,
//! and how many conversion slots a converter takes, decided with no GPU.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::VideoError;
use crate::rgb_to_nv12::{the_descriptor_sets_slots_take, the_producers_write_to_wait_for};

fn a_timeline_handle() -> vk::Semaphore {
    vk::Semaphore::from_raw(0x5ea_f00d)
}

#[test]
fn a_frame_naming_value_zero_waits_for_no_write() {
    for produce_done in [None, Some(a_timeline_handle())] {
        let wait = the_producers_write_to_wait_for(0, produce_done)
            .expect("a write done before the frame was sent is not waited for");
        assert!(wait.is_none(), "value 0 waits for nothing: {wait:?}");
    }
}

#[test]
fn a_frame_naming_a_value_waits_for_it_on_its_timeline() {
    let timeline = a_timeline_handle();
    let wait = the_producers_write_to_wait_for(7, Some(timeline))
        .expect("a value with a timeline to reach it is waited for")
        .expect("a nonzero value is waited for");
    assert_eq!(wait.timeline, timeline);
    assert_eq!(wait.value, 7);
}

#[test]
fn a_frame_naming_a_value_with_no_timeline_to_reach_it_is_refused() {
    let refused = the_producers_write_to_wait_for(7, None);
    assert!(
        matches!(&refused, Err(VideoError::Configuration(why)) if why.contains("produce_done value 7")),
        "a value no timeline reaches is refused rather than never waited for: {refused:?}"
    );
}

#[test]
fn a_converter_takes_one_descriptor_set_per_slot_and_refuses_none() {
    assert_eq!(the_descriptor_sets_slots_take(3).ok(), Some(3));
    for slot_count in [0, u32::MAX as usize / 2 + 1] {
        assert!(
            matches!(
                the_descriptor_sets_slots_take(slot_count),
                Err(VideoError::Configuration(_))
            ),
            "{slot_count} slots are refused"
        );
    }
}
