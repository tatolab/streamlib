// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

use super::*;
use crate::core::context::ProjectClock;

const SIXTIETH_NS: i64 = 16_666_667;

fn a_clock_naming_a_camera() -> ProjectClockBoardEntry {
    ProjectClock::starting_at(
        ProjectClockSpec::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source: Some(ProjectBeatSource::Node("camera".to_string())),
        },
        0,
    )
    .published()
}

fn frame(sequence: u64, capture_pace_ns: i64) -> DeviceFrameOfABeatSource {
    DeviceFrameOfABeatSource {
        sequence,
        capture_pace_ns,
    }
}

/// The beat a camera's frames drive, and the newest tick written on, as the writer and then the
/// coordinator leave them.
#[derive(Debug, Clone, Copy)]
struct BeatAFrameWasWrittenOn {
    driven: ProjectBeatAsItIsDriven,
    newest_written: Option<ProjectBeatTick>,
}

impl BeatAFrameWasWrittenOn {
    fn of_a_clock_naming_a_camera() -> Self {
        Self {
            driven: ProjectBeatAsItIsDriven::read_off_the_board(&a_clock_naming_a_camera()),
            newest_written: None,
        }
    }

    /// Write `frame` at pace time `pace_now_ns` and publish its tick: the frame's tick, and how it
    /// was found.
    fn written_and_published(
        &mut self,
        frame: DeviceFrameOfABeatSource,
        pace_now_ns: i64,
    ) -> DeviceFrameTick {
        let frame_tick = the_tick_a_device_frame_is_written_on(
            &self.driven,
            self.newest_written,
            frame,
            WhoseFramesTheAnchorCounts::TheFramesOwnDevice,
            pace_now_ns,
        );
        if let DeviceFrameTick::AnchorsTheBeat(anchor) = frame_tick {
            self.driven = self
                .driven
                .anchored_on_a_device_frame(FramesOfABeatSource::CapturedByADevice, anchor);
        }
        self.newest_written = Some(frame_tick.tick());
        if let Some(published) = self
            .driven
            .with_the_tick_of_a_device_frame_published(frame_tick.tick())
        {
            self.driven = published;
        }
        frame_tick
    }

    fn newest_published(&self) -> ProjectBeatTick {
        match self.driven.driven_by {
            DrivenBy::DeviceFrames { newest, .. } => newest,
            DrivenBy::ItsTimer { .. } => panic!("device frames do not drive the beat"),
        }
    }
}

#[test]
fn the_beat_reads_off_its_board_and_writes_back_onto_it_whole() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    for (sequence, capture_ns) in [(3, 100), (4, 200), (6, 300)] {
        beat.written_and_published(frame(sequence, capture_ns), capture_ns);
    }
    let board = beat
        .driven
        .written_onto_the_board(a_clock_naming_a_camera());
    assert_eq!(
        ProjectBeatAsItIsDriven::read_off_the_board(&board),
        beat.driven
    );

    let on_the_timer = beat
        .driven
        .handed_to_its_timer_after_its_source_fell_silent(None, 1_000)
        .expect("device frames drive it");
    let board = on_the_timer.written_onto_the_board(board);
    assert_eq!(
        ProjectBeatAsItIsDriven::read_off_the_board(&board),
        on_the_timer
    );

    let on_a_presenters_pictures = on_the_timer.anchored_on_a_device_frame(
        FramesOfABeatSource::ShownByAPresenter,
        DeviceFrameAnchor {
            tick: ProjectBeatTick {
                index: 40,
                pace_ns: 2_000,
            },
            device_frame_sequence: 9,
        },
    );
    let board = on_a_presenters_pictures.written_onto_the_board(board);
    assert_eq!(
        ProjectBeatAsItIsDriven::read_off_the_board(&board),
        on_a_presenters_pictures
    );
}

#[test]
fn a_clock_naming_no_source_is_driven_by_its_timer_from_pace_time_zero() {
    let published = ProjectClock::starting_at(ProjectClockSpec::real(), 0).published();
    assert_eq!(
        ProjectBeatAsItIsDriven::read_off_the_board(&published),
        ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(ProjectBeat::DEFAULT)
    );
}

#[test]
fn the_first_frame_anchors_the_beat_on_the_tick_after_the_timers_and_the_next_count_from_it() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    let epoch_on_the_timer = beat.driven.epoch;
    let capture_ns = 10 * SIXTIETH_NS + 3_000_000;
    let now_ns = capture_ns + 2_000_000;

    let first = beat.written_and_published(frame(40, capture_ns), now_ns);
    assert_eq!(
        first,
        DeviceFrameTick::AnchorsTheBeat(DeviceFrameAnchor {
            tick: ProjectBeatTick {
                index: 11,
                pace_ns: capture_ns,
            },
            device_frame_sequence: 40,
        })
    );
    assert!(beat.driven.is_driven_by_device_frames());
    assert_eq!(beat.driven.epoch, epoch_on_the_timer.next());

    let second =
        beat.written_and_published(frame(41, capture_ns + 16_000_000), now_ns + 16_000_000);
    assert_eq!(
        second,
        DeviceFrameTick::CountedFromItsAnchor(ProjectBeatTick {
            index: 12,
            pace_ns: capture_ns + 16_000_000,
        })
    );
    assert_eq!(beat.newest_published().index, 12);
    let DrivenBy::DeviceFrames { recent, .. } = beat.driven.driven_by else {
        unreachable!()
    };
    assert_eq!(recent[0].index, 11);
}

/// A frame lands after the beat's timer passed the tick its capture fell on: it is written on
/// the tick after the one the timer stands on when it lands, never on one the timer reached.
///
/// Fail-without-fix: decide the tick at the frame's capture, as the frame proposed before, and
/// it is written on a tick the timer reached, which nodes on the timer may have run.
#[test]
fn a_frame_landing_after_the_timer_passed_its_capture_is_written_after_the_timers_tick() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    let capture_ns = 6 * SIXTIETH_NS + 1_000;
    let lands_ns = 9 * SIXTIETH_NS + 1_000;
    let timers_tick_when_it_lands = beat.driven.current_tick_index(lands_ns);

    let landed = beat.written_and_published(frame(0, capture_ns), lands_ns);
    assert_eq!(landed.tick().index, timers_tick_when_it_lands + 1);
    assert_eq!(beat.newest_published(), landed.tick());
}

#[test]
fn a_frame_the_device_dropped_is_a_tick_skipped_and_counted() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    let anchor = beat.written_and_published(frame(0, 100), 100).tick();
    let written_before = beat.newest_written;
    let after_a_gap = beat.written_and_published(frame(3, 200), 200);
    assert_eq!(after_a_gap.tick().index, anchor.index + 3);
    assert_eq!(
        ticks_a_device_frame_passes_over(written_before, after_a_gap),
        2
    );
}

#[test]
fn a_tick_keeps_its_frames_capture_but_never_falls_before_the_newest_written() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    beat.written_and_published(frame(0, 1_000), 1_000);
    let early = beat.written_and_published(frame(1, 900), 1_100);
    assert_eq!(early.tick().pace_ns, 1_001);
}

/// A device that starts its sequence again at 0, after a run anchored at 0, counts a tick
/// already published: the frame anchors the beat again past the newest.
///
/// Fail-without-fix: take a counted tick no later than the newest published, and the restarted
/// frame is written on the anchor's tick again.
#[test]
fn a_device_that_starts_again_at_sequence_zero_anchors_the_beat_past_its_newest_tick() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    for sequence in 0..3 {
        beat.written_and_published(frame(sequence, 100 + sequence as i64 * 100), 400);
    }
    let newest_before = beat.newest_published();
    let epoch_before = beat.driven.epoch;

    let restarted = beat.written_and_published(frame(0, 500), 500);
    assert_eq!(
        restarted,
        DeviceFrameTick::AnchorsTheBeat(DeviceFrameAnchor {
            tick: ProjectBeatTick {
                index: newest_before.index + 1,
                pace_ns: 500,
            },
            device_frame_sequence: 0,
        })
    );
    assert_eq!(beat.driven.epoch, epoch_before.next());
    let next = beat.written_and_published(frame(1, 600), 600);
    assert_eq!(next.tick().index, newest_before.index + 2);
}

#[test]
fn a_device_whose_sequence_falls_behind_its_anchor_anchors_the_beat_past_its_newest_tick() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    beat.written_and_published(frame(500, 100), 100);
    let newest_before = beat.written_and_published(frame(501, 200), 200).tick();
    let restarted = beat.written_and_published(frame(7, 300), 300);
    assert!(matches!(restarted, DeviceFrameTick::AnchorsTheBeat(_)));
    assert_eq!(restarted.tick().index, newest_before.index + 1);
}

#[test]
fn a_silent_source_hands_the_beat_to_its_timer_after_its_last_tick_and_its_next_frame_takes_it_back()
 {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    let last_tick = beat
        .written_and_published(frame(0, SIXTIETH_NS), SIXTIETH_NS)
        .tick();
    let silent_since_ns = SIXTIETH_NS + 5 * SIXTIETH_NS;

    let on_the_timer = beat
        .driven
        .handed_to_its_timer_after_its_source_fell_silent(beat.newest_written, silent_since_ns)
        .expect("device frames drive it");
    assert!(!on_the_timer.is_driven_by_device_frames());
    assert_eq!(on_the_timer.epoch, beat.driven.epoch.next());
    assert_eq!(
        on_the_timer.current_tick_index(silent_since_ns),
        last_tick.index + 1
    );
    assert_eq!(
        on_the_timer.current_tick_index(silent_since_ns + 3 * SIXTIETH_NS),
        last_tick.index + 4
    );
    beat.driven = on_the_timer;

    let back_ns = silent_since_ns + 10 * SIXTIETH_NS;
    let back = beat.written_and_published(frame(9, back_ns), back_ns);
    assert!(matches!(back, DeviceFrameTick::AnchorsTheBeat(_)));
    assert_eq!(back.tick().index, last_tick.index + 12);
    assert!(beat.driven.is_driven_by_device_frames());
}

#[test]
fn the_timer_takes_over_after_the_newest_tick_written_when_it_is_later_than_the_newest_published() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    beat.written_and_published(frame(0, 100), 100);
    let written_not_published = ProjectBeatTick {
        index: beat.newest_published().index + 1,
        pace_ns: 200,
    };
    let on_the_timer = beat
        .driven
        .handed_to_its_timer_after_its_source_fell_silent(Some(written_not_published), 150)
        .expect("device frames drive it");
    assert_eq!(
        on_the_timer.anchored_beat().anchor.tick_index,
        written_not_published.index + 1
    );
    assert_eq!(on_the_timer.anchored_beat().anchor.pace_ns, 201);
}

#[test]
fn a_tick_of_a_device_frame_reads_its_capture_and_an_older_one_steps_back_by_the_period() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    for (sequence, capture_ns) in [(0, 1_000), (1, 17_000_000), (2, 33_500_000)] {
        beat.written_and_published(frame(sequence, capture_ns), capture_ns);
    }
    let newest = beat.newest_published().index;
    assert_eq!(beat.driven.pace_ns_of_tick(newest), 33_500_000);
    assert_eq!(beat.driven.pace_ns_of_tick(newest - 1), 17_000_000);
    assert_eq!(beat.driven.pace_ns_of_tick(newest - 2), 1_000);
    assert_eq!(
        beat.driven.pace_ns_of_tick(newest - 12),
        33_500_000 - 12 * SIXTIETH_NS
    );
}

#[test]
fn a_tick_published_or_older_is_never_published_again() {
    let mut beat = BeatAFrameWasWrittenOn::of_a_clock_naming_a_camera();
    beat.written_and_published(frame(0, 100), 100);
    let newest = beat.written_and_published(frame(1, 200), 200).tick();
    assert_eq!(
        beat.driven
            .with_the_tick_of_a_device_frame_published(newest),
        None
    );
}

#[test]
fn a_source_may_fall_silent_four_periods_or_four_of_its_longest_recent_intervals() {
    let mut captures = DeviceFrameCapturesOfABeatSource::default();
    assert_eq!(
        captures.silence_bound_ns(ProjectBeat::DEFAULT),
        4 * SIXTIETH_NS
    );
    for capture_ns in [0, 10_000_000, 20_000_000] {
        captures.note_a_frame_captured_at(capture_ns);
    }
    assert_eq!(
        captures.silence_bound_ns(ProjectBeat::DEFAULT),
        4 * SIXTIETH_NS
    );
    captures.note_a_frame_captured_at(20_000_000 + 66_000_000);
    assert_eq!(
        captures.silence_bound_ns(ProjectBeat::DEFAULT),
        4 * 66_000_000
    );
    for frame_index in 1..=8 {
        captures.note_a_frame_captured_at(86_000_000 + frame_index * 10_000_000);
    }
    assert_eq!(
        captures.silence_bound_ns(ProjectBeat::DEFAULT),
        4 * SIXTIETH_NS,
        "the bound looks at the latest intervals only"
    );
}

#[test]
fn a_beat_source_names_the_node_whose_name_casts_as_its_own() {
    let cast = BeatSourceNameCast::of("Front Camera");
    assert!(cast.names_the_node("Front Camera"));
    assert!(cast.names_the_node("front-camera"));
    assert!(!cast.names_the_node("back camera"));
}
