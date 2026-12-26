// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which H.265 picture slots are released before a picture is decoded.

use crate::nv_video_parser::vulkan_h265_decoder::{
    DPB_MARKING_LONG_TERM, DPB_MARKING_SHORT_TERM, DPB_MARKING_UNUSED, DPB_STATE_EMPTY,
    DPB_STATE_IN_USE, HevcDpbEntry,
};

use super::h265::release_every_slot_no_reference_holds;

fn entry(state: i32, marking: i32, output: i32) -> HevcDpbEntry {
    HevcDpbEntry {
        state,
        marking,
        output,
        ..HevcDpbEntry::default()
    }
}

#[test]
fn an_idr_releases_every_slot_the_sequence_before_it_held() {
    let dpb = [
        entry(DPB_STATE_EMPTY, DPB_MARKING_UNUSED, 0),
        entry(DPB_STATE_IN_USE, DPB_MARKING_UNUSED, 1),
        entry(DPB_STATE_EMPTY, DPB_MARKING_UNUSED, 0),
    ];
    let mut slot_of_each_entry = [1, 2, -1];
    let mut slot_in_use = [false, true, true, false];
    release_every_slot_no_reference_holds(&dpb, &mut slot_of_each_entry, &mut slot_in_use);
    assert_eq!(slot_of_each_entry, [-1, -1, -1]);
    assert_eq!(slot_in_use, [false; 4]);
}

#[test]
fn a_picture_still_referenced_keeps_its_slot() {
    let dpb = [
        entry(DPB_STATE_IN_USE, DPB_MARKING_SHORT_TERM, 0),
        entry(DPB_STATE_IN_USE, DPB_MARKING_UNUSED, 1),
        entry(DPB_STATE_IN_USE, DPB_MARKING_LONG_TERM, 0),
    ];
    let mut slot_of_each_entry = [0, 1, 2];
    let mut slot_in_use = [true; 3];
    release_every_slot_no_reference_holds(&dpb, &mut slot_of_each_entry, &mut slot_in_use);
    assert_eq!(slot_of_each_entry, [0, -1, 2]);
    assert_eq!(slot_in_use, [true, false, true]);
}
