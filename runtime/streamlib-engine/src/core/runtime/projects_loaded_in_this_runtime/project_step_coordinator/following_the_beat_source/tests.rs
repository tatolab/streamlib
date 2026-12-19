// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

use super::super::{BeatSourceResolution, note_the_node_the_beat_source_names};
use super::*;
use crate::core::context::{BeatTickPublishedAfter, ProjectBeat, ProjectClockSpec};
use crate::core::media_clock::MediaClock;

const THE_CAMERAS_NODE_RUN_ID: &str = "run-1";

fn the_camera() -> ProjectBeatSource {
    ProjectBeatSource::Node("camera".to_string())
}

fn a_clock_naming_a_camera() -> ProjectClock {
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::Real {
        beat: ProjectBeat::DEFAULT,
        beat_source: Some(the_camera()),
    });
    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_CAMERAS_NODE_RUN_ID));
    project_clock
}

/// Write the camera's frame of `sequence`, captured now, as the camera does.
fn write_a_frame(project_clock: &ProjectClock, sequence: u64) {
    project_clock.write_on_a_device_frame(
        THE_CAMERAS_NODE_RUN_ID,
        sequence,
        MediaClock::now().as_nanos() as i64,
        || {},
    );
}

fn newest_published(project_clock: &ProjectClock) -> Option<i64> {
    match project_clock.beat_as_it_is_driven().driven_by {
        DrivenBy::DeviceFrames { newest, .. } => Some(newest.index),
        DrivenBy::ItsTimer { .. } => None,
    }
}

/// The coordinator publishes the tick of each frame written, and the next run's wait on the
/// clock wakes on it.
///
/// Fail-without-fix: leave reports untaken, and no tick after the anchor's is ever published.
#[test]
fn each_frame_written_publishes_its_tick() {
    let project_clock = a_clock_naming_a_camera();
    let mut following = FollowingTheBeatSource::default();

    write_a_frame(&project_clock, 10);
    following.follow_for_up_to(&project_clock, Duration::from_millis(50));
    let anchored = newest_published(&project_clock).expect("device frames drive the beat");

    write_a_frame(&project_clock, 11);
    following.follow_for_up_to(&project_clock, Duration::from_millis(50));
    assert!(matches!(
        project_clock.wait_for_a_beat_tick_published_after(Some(anchored), Duration::ZERO),
        BeatTickPublishedAfter::Published(tick) if tick.index == anchored + 1
    ));
}

/// A source silent past its bound hands the beat to its timer, counted once, from the tick after
/// its last; its next frame takes the beat back.
///
/// Fail-without-fix: never check for silence, and the beat stays on the silent source's last
/// tick, no fallback counted.
#[test]
fn a_silent_source_hands_the_beat_to_its_timer_until_its_frames_come_back() {
    let project_clock = a_clock_naming_a_camera();
    let mut following = FollowingTheBeatSource::default();
    write_a_frame(&project_clock, 0);
    following.follow_for_up_to(&project_clock, Duration::from_millis(50));
    let last_tick = newest_published(&project_clock).expect("device frames drive the beat");

    let silence_bound = Duration::from_nanos(
        u64::try_from(4 * ProjectBeat::DEFAULT.period_ns_rounded()).expect("a positive period"),
    );
    std::thread::sleep(silence_bound + Duration::from_millis(20));
    following.follow_for_up_to(&project_clock, Duration::ZERO);

    assert!(
        !project_clock
            .beat_as_it_is_driven()
            .is_driven_by_device_frames()
    );
    assert_eq!(project_clock.published().beat_source_fallbacks, 1);
    assert_eq!(
        project_clock.published().beat_anchor_tick_index,
        last_tick + 1
    );
    following.follow_for_up_to(&project_clock, Duration::ZERO);
    assert_eq!(
        project_clock.published().beat_source_fallbacks,
        1,
        "counted once"
    );

    write_a_frame(&project_clock, 1);
    following.follow_for_up_to(&project_clock, Duration::from_millis(50));
    assert!(newest_published(&project_clock).is_some_and(|newest| newest > last_tick + 1));
}

fn nodes<'node>(
    nodes: &'node [(&'node str, &'node str, bool)],
) -> impl Iterator<Item = (&'node str, &'node str, bool)> {
    nodes.iter().copied()
}

#[test]
fn a_beat_source_resolves_to_the_node_of_its_name_in_this_process() {
    let camera = the_camera();
    assert_eq!(
        BeatSourceResolution::of(None, nodes(&[("run-1", "camera", false)])),
        BeatSourceResolution::NoneNamed
    );
    assert_eq!(
        BeatSourceResolution::of(
            Some(&camera),
            nodes(&[("run-0", "grade", false), ("run-1", "camera", false)])
        ),
        BeatSourceResolution::TheNode {
            node_run_id: "run-1".to_string()
        }
    );
    assert_eq!(
        BeatSourceResolution::of(Some(&camera), nodes(&[("run-0", "grade", false)])),
        BeatSourceResolution::NamesNoNode {
            node_name: "camera".to_string()
        }
    );
}

/// A node placed in a helper process does not drive the beat yet: the source naming it resolves
/// to no node, so it is no root of the beat and the timer drives it.
///
/// Fail-without-fix: resolve a helper-placed node like any other, and it is made a root of the
/// beat its frames never drive.
#[test]
fn a_beat_source_naming_a_node_in_a_helper_process_resolves_to_no_node() {
    let resolved =
        BeatSourceResolution::of(Some(&the_camera()), nodes(&[("run-1", "camera", true)]));
    assert_eq!(
        resolved,
        BeatSourceResolution::NamesANodeInAHelperProcess {
            node_name: "camera".to_string()
        }
    );
    assert_eq!(resolved.node_run_id(), None);
}

/// The coordinator notes each resolution the graph gives, so a node renamed away from the name
/// stops driving the beat, and the one renamed to it starts.
///
/// Fail-without-fix: note the first resolution only, and the renamed node drives the beat on.
#[test]
fn the_coordinator_notes_the_node_the_beat_source_names_each_time_it_changes() {
    let project_clock = a_clock_naming_a_camera();
    let mut resolved_before = None;
    let camera = the_camera();

    note_the_node_the_beat_source_names(
        &project_clock,
        BeatSourceResolution::of(Some(&camera), nodes(&[("run-1", "camera", false)])),
        &mut resolved_before,
    );
    assert!(project_clock.its_beat_source_is_the_node("run-1"));

    note_the_node_the_beat_source_names(
        &project_clock,
        BeatSourceResolution::of(
            Some(&camera),
            nodes(&[("run-1", "camera-old", false), ("run-2", "camera", false)]),
        ),
        &mut resolved_before,
    );
    assert!(!project_clock.its_beat_source_is_the_node("run-1"));
    assert!(project_clock.its_beat_source_is_the_node("run-2"));

    note_the_node_the_beat_source_names(
        &project_clock,
        BeatSourceResolution::of(Some(&camera), nodes(&[("run-1", "camera-old", false)])),
        &mut resolved_before,
    );
    assert!(!project_clock.its_beat_source_is_the_node("run-2"));
    write_a_frame(&project_clock, 0);
    assert!(
        !project_clock
            .beat_as_it_is_driven()
            .is_driven_by_device_frames(),
        "a name that names no node leaves the timer driving the beat"
    );
}
