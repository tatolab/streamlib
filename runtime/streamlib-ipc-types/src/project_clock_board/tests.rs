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
    assert_eq!(std::mem::size_of::<ProjectClockBoardEntry>(), 288);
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
    assert_eq!(
        std::mem::offset_of!(ProjectClockBoardEntry, beat_source_kind),
        92
    );
    for (offset, expected) in [
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_source_epoch),
            96,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_anchor_tick_index),
            104,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_anchor_pace_ns),
            112,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_anchor_device_frame_sequence),
            120,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, newest_beat_tick),
            128,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_ticks_the_source_skipped),
            144,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, beat_source_fallbacks),
            152,
        ),
        (
            std::mem::offset_of!(ProjectClockBoardEntry, recent_beat_ticks),
            160,
        ),
    ] {
        assert_eq!(offset, expected);
    }
    assert_eq!(std::mem::size_of::<ProjectClockBoardBeatTick>(), 16);
    assert_eq!(
        ProjectClockBoardEntry::default().recent_beat_ticks,
        [ProjectClockBoardBeatTick::NONE; RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD],
        "a board starts holding no recent tick"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <ProjectClockBoardEntry as ZeroCopySend>::type_name() },
        "ProjectClockBoardEntryWithItsBeatSource"
    );
}

#[test]
fn a_render_submissions_entry_is_its_eight_byte_fields_then_two_u32s_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<ProjectRenderSubmissionsBoardEntry>(),
        48
    );
    assert_eq!(
        std::mem::align_of::<ProjectRenderSubmissionsBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(ProjectRenderSubmissionsBoardEntry, submissions_published),
        0
    );
    assert_eq!(
        std::mem::offset_of!(
            ProjectRenderSubmissionsBoardEntry,
            newest_submitted_at_machine_ns
        ),
        8
    );
    assert_eq!(
        std::mem::offset_of!(ProjectRenderSubmissionsBoardEntry, newest_render_cadence_ns),
        16
    );
    assert_eq!(
        std::mem::offset_of!(ProjectRenderSubmissionsBoardEntry, newest_gpu_execution_ns),
        24
    );
    assert_eq!(
        std::mem::offset_of!(
            ProjectRenderSubmissionsBoardEntry,
            gpu_free_of_the_renders_at_machine_ns
        ),
        32
    );
    assert_eq!(
        std::mem::offset_of!(
            ProjectRenderSubmissionsBoardEntry,
            frames_in_flight_at_the_newest
        ),
        40
    );
    assert_eq!(
        std::mem::offset_of!(ProjectRenderSubmissionsBoardEntry, reserved),
        44
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <ProjectRenderSubmissionsBoardEntry as ZeroCopySend>::type_name() },
        "ProjectRenderSubmissionsBoardEntry"
    );
}

#[test]
fn the_render_submissions_sit_on_an_entry_of_their_own_beside_the_clock() {
    assert_ne!(
        ProjectClockBoardKey::RENDER_SUBMISSIONS,
        ProjectClockBoardKey::PROJECT_CLOCK
    );
}

#[test]
fn a_performance_recording_board_entry_is_one_u32_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<ProjectPerformanceRecordingBoardEntry>(),
        4
    );
    assert_eq!(
        std::mem::align_of::<ProjectPerformanceRecordingBoardEntry>(),
        4
    );
    assert_eq!(
        std::mem::offset_of!(
            ProjectPerformanceRecordingBoardEntry,
            a_recording_is_under_way
        ),
        0
    );
    assert_ne!(
        ProjectClockBoardKey::PERFORMANCE_RECORDING,
        ProjectClockBoardKey::RENDER_SUBMISSIONS
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <ProjectPerformanceRecordingBoardEntry as ZeroCopySend>::type_name() },
        "ProjectPerformanceRecordingBoardEntry"
    );
}
