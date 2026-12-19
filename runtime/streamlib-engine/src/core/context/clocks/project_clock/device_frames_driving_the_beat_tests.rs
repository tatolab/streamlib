// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

use std::convert::Infallible;
use std::time::Duration;

use super::*;
use crate::core::context::{BeatTickPublishedAfter, DrivenBy, ProjectBeat, ProjectClockSpec};
use crate::core::execution::continuous_schedule::{
    WhatTheTickCounts, beat_tick_of_the_run_in_progress,
};

const SIXTIETH_NS: i64 = 16_666_667;
/// The machine time the clocks of these tests start at, long before the machine's own now, so a
/// test decides each frame's machine time itself; a real clock's pace time is the machine's time.
const STARTS_AT_MACHINE_NS: i64 = 0;
const THE_CAMERAS_NODE_RUN_ID: &str = "camera-node-run";

fn a_clock_naming_a_camera() -> ProjectClock {
    let project_clock = ProjectClock::starting_at(
        ProjectClockSpec::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source: Some(ProjectBeatSource::Node("camera".to_string())),
        },
        STARTS_AT_MACHINE_NS,
    );
    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_CAMERAS_NODE_RUN_ID));
    project_clock
}

fn machine_ns_at_pace(pace_ns: i64) -> i64 {
    pace_ns
}

/// The beat tick the camera writes the frame of `sequence` on, captured at pace time
/// `capture_pace_ns` and landing at pace time `lands_pace_ns`.
fn written_by(
    project_clock: &ProjectClock,
    node_run_id: &str,
    sequence: u64,
    capture_pace_ns: i64,
    lands_pace_ns: i64,
) -> Option<i64> {
    let Ok(tick) = project_clock.write_on_a_device_frame_when(
        node_run_id,
        sequence,
        machine_ns_at_pace(capture_pace_ns),
        || machine_ns_at_pace(lands_pace_ns),
        || Ok::<_, Infallible>(beat_tick_of_the_run_in_progress()),
    );
    tick
}

/// Publish the tick of every frame reported, as the coordinator does.
fn publish_the_ticks_reported(project_clock: &ProjectClock) {
    let mut reports = Vec::new();
    project_clock.take_the_device_frame_reports_waiting_up_to(Duration::ZERO, &mut reports);
    for report in reports {
        project_clock.publish_the_tick_of_a_device_frame(report);
    }
}

fn newest_published(project_clock: &ProjectClock) -> Option<i64> {
    match project_clock.beat_as_it_is_driven().driven_by {
        DrivenBy::DeviceFrames { newest, .. } => Some(newest.index),
        DrivenBy::ItsTimer { .. } => None,
    }
}

/// A frame captured on one tick of the timer lands three ticks later: its tick is decided as it
/// lands, with the clock held, so it is the tick after the timer's then, and the tick published
/// is that same tick.
///
/// Fail-without-fix: decide the frame's tick from when it was captured, and it is written on a
/// tick the timer had reached by the time it landed, one a node on the timer may have run.
#[test]
fn a_frame_is_written_after_the_tick_the_timer_stands_on_when_it_lands() {
    let project_clock = a_clock_naming_a_camera();
    let lands_pace_ns = 9 * SIXTIETH_NS + 1_000;
    let timers_tick_when_it_lands = project_clock
        .beat_as_it_is_driven()
        .current_tick_index(lands_pace_ns);

    let stamp = written_by(
        &project_clock,
        THE_CAMERAS_NODE_RUN_ID,
        0,
        6 * SIXTIETH_NS + 1_000,
        lands_pace_ns,
    )
    .expect("the frame is written on a tick of the beat");
    assert_eq!(stamp, timers_tick_when_it_lands + 1);

    publish_the_ticks_reported(&project_clock);
    assert_eq!(newest_published(&project_clock), Some(stamp));
}

/// Through a dropped frame, a device that starts its sequence again, a fall into silence and the
/// frames coming back, every tick the coordinator publishes is the tick its frame was written on,
/// and only the frames the device dropped are counted passed over.
///
/// Fail-without-fix: have the coordinator decide where a frame anchors the beat as it takes the
/// frame's report in, raised past the timer it reads then, and the tick it publishes is not the
/// one the frame was written on.
#[test]
fn every_tick_published_is_the_tick_its_frame_was_written_on() {
    let project_clock = a_clock_naming_a_camera();
    let mut pace_ns = 3 * SIXTIETH_NS;
    let mut stamps = Vec::new();
    let mut write_and_publish = |sequence: u64, pace_ns: i64| {
        let stamp = written_by(
            &project_clock,
            THE_CAMERAS_NODE_RUN_ID,
            sequence,
            pace_ns,
            pace_ns,
        )
        .expect("the frame is written on a tick of the beat");
        publish_the_ticks_reported(&project_clock);
        assert_eq!(
            newest_published(&project_clock),
            Some(stamp),
            "the frame of sequence {sequence} at pace {pace_ns}"
        );
        stamps.push(stamp);
    };
    for sequence in [100, 101, 102, 105, 106, 0, 1] {
        write_and_publish(sequence, pace_ns);
        pace_ns += SIXTIETH_NS;
    }

    let silent_until_ns = pace_ns + 10 * SIXTIETH_NS;
    {
        let writes_held_off = project_clock.hold_off_device_frame_writes();
        assert!(
            project_clock.hand_the_beat_to_its_timer_after_its_source_fell_silent(
                &writes_held_off,
                silent_until_ns
            )
        );
    }
    pace_ns = silent_until_ns + 3 * SIXTIETH_NS;
    for sequence in [2, 3] {
        write_and_publish(sequence, pace_ns);
        pace_ns += SIXTIETH_NS;
    }

    assert!(
        stamps.windows(2).all(|pair| pair[0] < pair[1]),
        "ticks only rise: {stamps:?}"
    );
    assert_eq!(
        project_clock.published().beat_ticks_the_source_skipped,
        2,
        "the two frames the device dropped are counted, an anchor passes over none"
    );
}

/// The clock's beat source resolves to no node in this process, then to the camera, then, the
/// camera renamed, to another: the camera's frames drive the beat only while it resolves to the
/// camera, and the timer drives it otherwise.
///
/// Fail-without-fix: decide once, as the node is set up, whether it drives the beat, and a
/// node renamed away from the name keeps driving it.
#[test]
fn only_the_node_the_beat_source_resolves_to_now_drives_the_beat() {
    let project_clock = a_clock_naming_a_camera();
    project_clock.note_the_node_its_beat_source_resolves_to(None);
    assert_eq!(
        written_by(&project_clock, THE_CAMERAS_NODE_RUN_ID, 0, 100, 100),
        None
    );
    publish_the_ticks_reported(&project_clock);
    assert!(
        !project_clock
            .beat_as_it_is_driven()
            .is_driven_by_device_frames()
    );

    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_CAMERAS_NODE_RUN_ID));
    let stamp = written_by(&project_clock, THE_CAMERAS_NODE_RUN_ID, 1, 200, 200);
    publish_the_ticks_reported(&project_clock);
    assert_eq!(newest_published(&project_clock), stamp);

    project_clock.note_the_node_its_beat_source_resolves_to(Some("another-node-run"));
    assert_eq!(
        written_by(&project_clock, THE_CAMERAS_NODE_RUN_ID, 2, 300, 300),
        None
    );
    publish_the_ticks_reported(&project_clock);
    assert_eq!(newest_published(&project_clock), stamp);
}

#[test]
fn a_clock_naming_no_beat_source_writes_each_frame_as_it_is() {
    let project_clock = ProjectClock::starting_at(ProjectClockSpec::real(), STARTS_AT_MACHINE_NS);
    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_CAMERAS_NODE_RUN_ID));
    assert_eq!(
        written_by(&project_clock, THE_CAMERAS_NODE_RUN_ID, 0, 100, 100),
        None
    );
    assert!(
        !project_clock
            .beat_as_it_is_driven()
            .is_driven_by_device_frames()
    );
}

#[test]
fn a_wait_for_a_tick_wakes_on_the_tick_published_and_ends_once_the_timer_drives_the_beat() {
    let project_clock = a_clock_naming_a_camera();
    let stamp = written_by(&project_clock, THE_CAMERAS_NODE_RUN_ID, 0, 100, 100)
        .expect("the frame is written on a tick of the beat");
    publish_the_ticks_reported(&project_clock);
    assert_eq!(
        project_clock.wait_for_a_beat_tick_published_after(Some(stamp - 1), Duration::ZERO),
        BeatTickPublishedAfter::Published(ProjectBeatTick {
            index: stamp,
            pace_ns: 100
        })
    );
    assert_eq!(
        project_clock.wait_for_a_beat_tick_published_after(Some(stamp), Duration::ZERO),
        BeatTickPublishedAfter::NoneYet
    );
    {
        let writes_held_off = project_clock.hold_off_device_frame_writes();
        project_clock
            .hand_the_beat_to_its_timer_after_its_source_fell_silent(&writes_held_off, 500);
    }
    assert_eq!(
        project_clock.wait_for_a_beat_tick_published_after(Some(stamp), Duration::ZERO),
        BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat
    );
}

/// A helper-placed camera asks for its frame's tick, writes on it, then says it wrote it: the
/// tick is published only after it says so, and is the tick it was told; a node the beat source
/// does not resolve to is told no tick.
///
/// Fail-without-fix: report the frame as its tick is decided, and the coordinator publishes a
/// tick whose frame its helper has not yet written, so a follower runs on it before the frame
/// is there to read.
#[test]
fn a_helpers_frame_is_published_on_the_tick_it_was_told_once_it_says_it_wrote_it() {
    let project_clock = a_clock_naming_a_camera();
    assert_eq!(
        project_clock.decide_the_tick_of_a_device_frame_its_helper_writes(
            "another-node-run",
            0,
            machine_monotonic_now_ns(),
        ),
        None
    );
    let told = project_clock
        .decide_the_tick_of_a_device_frame_its_helper_writes(
            THE_CAMERAS_NODE_RUN_ID,
            7,
            machine_monotonic_now_ns(),
        )
        .expect("the camera drives the beat");
    assert_eq!(told.counts, WhatTheTickCounts::TheProjectsBeat);
    publish_the_ticks_reported(&project_clock);
    assert_ne!(
        newest_published(&project_clock),
        Some(told.index),
        "nothing is published before the helper says it wrote the frame"
    );

    assert!(project_clock.report_the_device_frame_its_helper_wrote(told.index));
    publish_the_ticks_reported(&project_clock);
    assert_eq!(newest_published(&project_clock), Some(told.index));
    assert!(
        !project_clock.report_the_device_frame_its_helper_wrote(told.index),
        "a frame is reported once"
    );

    let next = project_clock
        .decide_the_tick_of_a_device_frame_its_helper_writes(
            THE_CAMERAS_NODE_RUN_ID,
            8,
            machine_monotonic_now_ns(),
        )
        .expect("the camera drives the beat");
    assert_eq!(next.index, told.index + 1);
}

/// The beat is handed to its timer between a helper being told its frame's tick and saying it
/// wrote it: the report is dropped, so the timer goes on driving the beat.
///
/// Fail-without-fix: keep the report waiting through the fallback, and its tick is reported
/// once the source speaks again.
#[test]
fn a_helpers_frame_told_its_tick_before_the_beat_falls_back_to_its_timer_is_not_reported() {
    let project_clock = a_clock_naming_a_camera();
    let told = project_clock
        .decide_the_tick_of_a_device_frame_its_helper_writes(
            THE_CAMERAS_NODE_RUN_ID,
            0,
            machine_monotonic_now_ns(),
        )
        .expect("the camera drives the beat");
    {
        let writes_held_off = project_clock.hold_off_device_frame_writes();
        assert!(
            project_clock.hand_the_beat_to_its_timer_after_its_source_fell_silent(
                &writes_held_off,
                machine_monotonic_now_ns()
            )
        );
    }
    assert!(!project_clock.report_the_device_frame_its_helper_wrote(told.index));
    let mut reports = Vec::new();
    project_clock.take_the_device_frame_reports_waiting_up_to(Duration::ZERO, &mut reports);
    assert!(reports.is_empty());
    assert_eq!(newest_published(&project_clock), None);
}

/// A helper-placed camera is told the tick of a frame it never writes, then writes the next: the
/// tick between is never published, so it is counted as skipped.
///
/// Fail-without-fix: count each published frame's skips against the newest frame decided, and
/// the tick decided but never reported is skipped by every follower yet counted by none.
#[test]
fn a_tick_decided_for_a_frame_never_reported_is_counted_as_skipped() {
    let project_clock = a_clock_naming_a_camera();
    let decide_and_report = |sequence: u64, reported: bool| {
        let told = project_clock
            .decide_the_tick_of_a_device_frame_its_helper_writes(
                THE_CAMERAS_NODE_RUN_ID,
                sequence,
                machine_monotonic_now_ns(),
            )
            .expect("the camera drives the beat");
        if reported {
            assert!(project_clock.report_the_device_frame_its_helper_wrote(told.index));
        }
        publish_the_ticks_reported(&project_clock);
        told
    };
    let first = decide_and_report(7, true);
    let never_written = decide_and_report(8, false);
    let next = decide_and_report(9, true);

    assert_eq!(never_written.index, first.index + 1);
    assert_eq!(next.index, first.index + 2);
    assert_eq!(newest_published(&project_clock), Some(next.index));
    assert_eq!(
        project_clock.published().beat_ticks_the_source_skipped,
        1,
        "the tick of the frame never written is skipped"
    );
}

/// The camera writes frame 1 on the tick after frame 0's, and the write fails: no tick is
/// published for it, so no node reads a tick whose frame is not there, and frame 2's tick, the
/// next published, passes over it.
///
/// Fail-without-fix: report the frame whatever its write came to, and the failed frame's tick is
/// published with nothing written on it.
#[test]
fn a_failed_device_frame_write_publishes_no_tick() {
    let project_clock = a_clock_naming_a_camera();
    let mut pace_ns = 3 * SIXTIETH_NS;
    let mut write_and_publish = |sequence: u64, outcome: std::result::Result<(), &'static str>| {
        let written = project_clock.write_on_a_device_frame_when(
            THE_CAMERAS_NODE_RUN_ID,
            sequence,
            machine_ns_at_pace(pace_ns),
            || machine_ns_at_pace(pace_ns),
            || {
                let tick = beat_tick_of_the_run_in_progress()
                    .expect("the frame is written on a tick of the beat");
                outcome.map(|()| tick)
            },
        );
        publish_the_ticks_reported(&project_clock);
        pace_ns += SIXTIETH_NS;
        (written, newest_published(&project_clock))
    };
    let (first, published_after_the_first) = write_and_publish(0, Ok(()));
    let first = first.expect("the first frame is written");
    assert_eq!(published_after_the_first, Some(first));

    let (failed, published_after_the_failure) = write_and_publish(1, Err("the write failed"));
    assert_eq!(failed, Err("the write failed"));
    assert_eq!(
        published_after_the_failure,
        Some(first),
        "no tick is published for the frame whose write failed"
    );

    let (next, published_after_the_next) = write_and_publish(2, Ok(()));
    let next = next.expect("the next frame is written");
    assert_eq!(next, first + 2);
    assert_eq!(published_after_the_next, Some(next));
    assert_eq!(
        project_clock.published().beat_ticks_the_source_skipped,
        1,
        "the tick of the frame whose write failed is passed over"
    );
}

/// The beat source resolves to a second camera, whose sequence is far past the first's: its
/// first frame anchors the beat on the tick after the newest written, and its next is counted on
/// from that anchor.
///
/// Fail-without-fix: count the second camera's frames from the first camera's anchor, and its
/// first frame lands hundreds of ticks ahead, every tick between counted skipped.
#[test]
fn a_camera_the_beat_source_comes_to_resolve_to_anchors_the_beat_anew() {
    const THE_SECOND_CAMERAS_NODE_RUN_ID: &str = "second-camera-node-run";
    let project_clock = a_clock_naming_a_camera();
    let mut pace_ns = 3 * SIXTIETH_NS;
    let mut write_and_publish = |node_run_id: &str, sequence: u64| {
        let stamp = written_by(&project_clock, node_run_id, sequence, pace_ns, pace_ns)
            .expect("the frame is written on a tick of the beat");
        publish_the_ticks_reported(&project_clock);
        pace_ns += SIXTIETH_NS;
        stamp
    };
    let _ = write_and_publish(THE_CAMERAS_NODE_RUN_ID, 100);
    let the_first_cameras_last = write_and_publish(THE_CAMERAS_NODE_RUN_ID, 101);

    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_SECOND_CAMERAS_NODE_RUN_ID));
    let the_second_cameras_first = write_and_publish(THE_SECOND_CAMERAS_NODE_RUN_ID, 1000);
    let the_second_cameras_next = write_and_publish(THE_SECOND_CAMERAS_NODE_RUN_ID, 1001);

    assert_eq!(the_second_cameras_first, the_first_cameras_last + 1);
    assert_eq!(the_second_cameras_next, the_second_cameras_first + 1);
    assert_eq!(
        project_clock.published().beat_ticks_the_source_skipped,
        0,
        "no tick is passed over between the two cameras"
    );
}

/// The source camera holds the writes while it writes a frame: a camera the beat source does not
/// resolve to still writes its own.
///
/// Fail-without-fix: hold the writes before asking whether the camera drives the beat, and a
/// camera that does not waits for every frame the source writes.
#[test]
fn a_camera_that_does_not_drive_the_beat_writes_while_the_source_writes() {
    let project_clock = std::sync::Arc::new(a_clock_naming_a_camera());
    let writes_held_by_the_source = project_clock.hold_off_device_frame_writes();
    let (written, written_arrival) = std::sync::mpsc::channel();
    let another_camera = std::thread::spawn({
        let project_clock = std::sync::Arc::clone(&project_clock);
        move || {
            let Ok(tick) = project_clock.write_on_a_device_frame(
                "another-camera-node-run",
                0,
                machine_monotonic_now_ns(),
                || Ok::<_, Infallible>(beat_tick_of_the_run_in_progress()),
            );
            let _ = written.send(tick);
        }
    });
    let written_while_held = written_arrival.recv_timeout(Duration::from_secs(5));
    drop(writes_held_by_the_source);
    another_camera
        .join()
        .expect("the other camera's thread ends");
    assert_eq!(
        written_while_held,
        Ok(None),
        "the other camera wrote its frame, on no tick, while the source held the writes"
    );
}

/// Frame 0 is published, frame 1's write fails, and the device starts its sequence again: the
/// frame that anchors the beat anew passes over frame 1's tick, which is counted skipped.
///
/// Fail-without-fix: count no tick passed over by a frame that anchors the beat, and the tick
/// of the failed write is skipped by every follower yet counted by none.
#[test]
fn a_frame_that_anchors_the_beat_anew_counts_the_ticks_never_published_before_it() {
    let project_clock = a_clock_naming_a_camera();
    let pace_ns = |frame: i64| (3 + frame) * SIXTIETH_NS;
    let first = written_by(
        &project_clock,
        THE_CAMERAS_NODE_RUN_ID,
        0,
        pace_ns(0),
        pace_ns(0),
    )
    .expect("the first frame is written on a tick of the beat");
    publish_the_ticks_reported(&project_clock);
    let failed = project_clock.write_on_a_device_frame_when(
        THE_CAMERAS_NODE_RUN_ID,
        1,
        machine_ns_at_pace(pace_ns(1)),
        || machine_ns_at_pace(pace_ns(1)),
        || Err::<(), _>("the write failed"),
    );
    assert_eq!(failed, Err("the write failed"));
    let anchored_anew = written_by(
        &project_clock,
        THE_CAMERAS_NODE_RUN_ID,
        0,
        pace_ns(2),
        pace_ns(2),
    )
    .expect("the restarted device's frame is written on a tick of the beat");
    publish_the_ticks_reported(&project_clock);

    assert_eq!(anchored_anew, first + 2);
    assert_eq!(newest_published(&project_clock), Some(anchored_anew));
    assert_eq!(
        project_clock.published().beat_ticks_the_source_skipped,
        1,
        "the tick of the failed write is passed over"
    );
}

/// A helper-placed camera is told the tick of a frame it never says it wrote, and the source
/// falls silent: the beat passes to its timer after that tick, which is never published, so it
/// is counted skipped.
///
/// Fail-without-fix: count only the fallback, and the tick decided but never published is
/// skipped by every follower yet counted by none.
#[test]
fn a_tick_decided_but_never_published_when_the_source_falls_silent_is_counted_as_skipped() {
    let project_clock = a_clock_naming_a_camera();
    let tell = |sequence: u64| {
        project_clock
            .decide_the_tick_of_a_device_frame_its_helper_writes(
                THE_CAMERAS_NODE_RUN_ID,
                sequence,
                machine_monotonic_now_ns(),
            )
            .expect("the camera drives the beat")
    };
    let written = tell(0);
    assert!(project_clock.report_the_device_frame_its_helper_wrote(written.index));
    publish_the_ticks_reported(&project_clock);
    let never_written = tell(1);
    publish_the_ticks_reported(&project_clock);
    {
        let writes_held_off = project_clock.hold_off_device_frame_writes();
        assert!(
            project_clock.hand_the_beat_to_its_timer_after_its_source_fell_silent(
                &writes_held_off,
                machine_monotonic_now_ns()
            )
        );
    }

    assert_eq!(never_written.index, written.index + 1);
    let published = project_clock.published();
    assert_eq!(published.beat_source_fallbacks, 1);
    assert_eq!(
        published.beat_ticks_the_source_skipped, 1,
        "the tick decided for the frame never written is skipped"
    );
}
