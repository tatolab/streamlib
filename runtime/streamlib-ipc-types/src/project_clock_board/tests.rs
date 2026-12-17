// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_project_clock_board_key_is_one_u32_under_its_pinned_name() {
    assert_eq!(std::mem::size_of::<ProjectClockBoardKey>(), 4);
    assert_eq!(std::mem::align_of::<ProjectClockBoardKey>(), 4);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardKey, entry_index), 0);
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <ProjectClockBoardKey as ZeroCopySend>::type_name() },
        "ProjectClockBoardKey"
    );
}

#[test]
fn a_project_clock_board_entry_is_its_u32s_and_eight_byte_fields_under_its_pinned_name() {
    assert_eq!(std::mem::size_of::<ProjectClockBoardEntry>(), 96);
    assert_eq!(std::mem::align_of::<ProjectClockBoardEntry>(), 8);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, mode), 0);
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, a_step_is_open),
        4
    );
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, step_index), 8);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, step_ns), 16);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, base_ns), 24);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, anchor_ns), 32);
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, scale_f64_bits),
        40
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, pace_f64_bits),
        48
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, held_at_project_ns),
        56
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, project_ns_behind_the_pace),
        64
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, time_is_held),
        72
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, about_to_be_replaced),
        76
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, beat_frames),
        80
    );
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, beat_per_seconds),
        84
    );
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, wave_open), 88);
    assert_eq!(std::mem::offset_of!(ProjectClockBoardEntry, reserved), 92);
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <ProjectClockBoardEntry as ZeroCopySend>::type_name() },
        "ProjectClockBoardEntryWithItsWaves"
    );
}
