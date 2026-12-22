// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    BeatAsAPresenterFindsIt, ProjectBeatSource,
};

use super::*;
use crate::core::context::{DrivenBy, ProjectBeat, ProjectClockSpec};
use crate::core::execution::continuous_schedule::{TicksOfANodesRuns, WhatTheTickCounts};

const SIXTIETH_NS: i64 = 16_666_667;
/// One refresh of a 144 Hz display.
const REFRESH_NS: i64 = 6_944_444;
/// How far the presenter's clock runs behind the machine's.
const MACHINE_LESS_PRESENTER_NS: i64 = 5_000_000_000;
/// The soonest a report arrives after it is sent.
const SOONEST_ARRIVAL_NS: i64 = 200_000;

fn a_clock_naming_a_presenter() -> ProjectClock {
    a_clock_with_its_beat_from(Some(ProjectBeatSource::Presenter))
}

fn a_clock_with_its_beat_from(beat_source: Option<ProjectBeatSource>) -> ProjectClock {
    ProjectClock::starting_at(
        ProjectClockSpec::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source,
        },
        0,
    )
}

/// The machine time the presentation of `sequence` was shown at.
fn shown_at_machine_ns(sequence: u64) -> i64 {
    60 * SIXTIETH_NS + i64::try_from(sequence).expect("a small sequence") * REFRESH_NS
}

/// Report the presentation of `sequence`, sent a little after it was shown and arriving
/// `later_ns` later than the soonest a report does.
fn report(
    project_clock: &ProjectClock,
    presenter: &str,
    sequence: u64,
    later_ns: i64,
) -> BeatAsAPresenterFindsIt {
    let shown = shown_at_machine_ns(sequence);
    let sent = shown + 300_000;
    project_clock.take_a_presentation_reported_when(
        presenter,
        PresentationReported {
            sequence,
            presented_at_ns: shown - MACHINE_LESS_PRESENTER_NS,
            sent_at_ns: sent - MACHINE_LESS_PRESENTER_NS,
        },
        sent + SOONEST_ARRIVAL_NS + later_ns,
        || sent + SOONEST_ARRIVAL_NS + later_ns,
    )
}

/// Publish the tick of every presentation reported, as the coordinator does: each, in turn.
fn ticks_published(project_clock: &ProjectClock) -> Vec<ProjectBeatTick> {
    let mut reports = Vec::new();
    project_clock.take_the_device_frame_reports_waiting_up_to(Duration::ZERO, &mut reports);
    reports
        .into_iter()
        .filter(|report| project_clock.publish_the_tick_of_a_device_frame(*report))
        .map(|report| report.frame_tick.tick())
        .collect()
}

/// A project at 60/1 shown on a 144 Hz display ticks at 144 Hz, each tick at the time its
/// picture was shown however late its report arrived, and a node's `dt` is the time between two.
///
/// Fail-without-fix: count `dt` by the beat's period, as on a camera's frames, and motion runs
/// 2.4 times too fast; read the presenter's clock off each report alone, and a late report moves
/// its tick by as much as it was late.
#[test]
fn a_projects_beat_runs_at_its_displays_rate_and_in_phase_with_it() {
    let project_clock = a_clock_naming_a_presenter();
    let mut ticks = Vec::new();
    for sequence in 0..144 {
        let late_ns = if sequence % 5 == 3 { 4_000_000 } else { 0 };
        assert_eq!(
            report(&project_clock, "viewer", sequence, late_ns),
            BeatAsAPresenterFindsIt::DrivenByThisPresenter
        );
        ticks.extend(ticks_published(&project_clock));
    }

    assert_eq!(ticks.len(), 144);
    let first = ticks[0].index;
    let mut a_nodes_runs = TicksOfANodesRuns::on_the_beat_as_it_is_driven(
        WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames,
        &project_clock.beat_as_it_is_driven(),
    );
    for (sequence, tick) in (0_u64..).zip(&ticks).skip(1) {
        assert_eq!(tick.index, first + i64::try_from(sequence).unwrap());
        assert_eq!(
            tick.pace_ns - shown_at_machine_ns(sequence),
            SOONEST_ARRIVAL_NS,
            "the tick of presentation {sequence} is in phase with it"
        );
        let run = a_nodes_runs.of_a_run_due(tick.index, tick.pace_ns, 0);
        if sequence > 1 {
            assert_eq!(run.dt_ns, REFRESH_NS);
        }
    }
    assert_eq!(project_clock.published().beat_ticks_the_source_skipped, 0);
}

/// Refreshes the presenter missed are ticks skipped, and counted.
///
/// Fail-without-fix: count each report as the tick after the last, and none is skipped.
#[test]
fn the_presentations_a_presenter_missed_are_ticks_skipped_and_counted() {
    let project_clock = a_clock_naming_a_presenter();
    for sequence in [7, 8, 11] {
        report(&project_clock, "viewer", sequence, 0);
    }
    let ticks = ticks_published(&project_clock);
    let first = ticks[0].index;
    assert_eq!(
        ticks.iter().map(|tick| tick.index).collect::<Vec<_>>(),
        [first, first + 1, first + 4]
    );
    assert_eq!(project_clock.published().beat_ticks_the_source_skipped, 2);
}

/// The first presentation takes the beat on the tick after the timer's, at a time after it, so
/// no node's `dt` across the change is negative, though the picture was shown before that tick.
///
/// Fail-without-fix: put the tick at the time its picture was shown, and it falls before the
/// timer's tick it follows.
#[test]
fn the_presentation_that_takes_the_beat_is_later_than_the_timers_tick_before_it() {
    let project_clock = a_clock_naming_a_presenter();
    let timers_tick_ns = project_clock.beat_as_it_is_driven().pace_ns_of_tick(100);
    let timers_tick = 100;
    project_clock.take_a_presentation_reported_when(
        "viewer",
        PresentationReported {
            sequence: 1,
            presented_at_ns: 0,
            sent_at_ns: 2_000_000,
        },
        timers_tick_ns + 1_000_000,
        || timers_tick_ns + 1_000_000,
    );
    let taken = ticks_published(&project_clock)[0];
    assert_eq!(taken.index, timers_tick + 1);
    assert!(taken.pace_ns > timers_tick_ns);
}

/// A report that waited on the clock while its timer ticked on takes the beat after the timer's
/// newest tick, not after the one that was newest when it was received.
///
/// Fail-without-fix: decide the tick at the time the report was received, and it is given an
/// index the timer already published.
#[test]
fn a_report_that_waited_on_the_clock_takes_the_beat_after_the_timers_newest_tick() {
    let project_clock = a_clock_naming_a_presenter();
    let pace_ns_of_tick = |index| project_clock.beat_as_it_is_driven().pace_ns_of_tick(index);
    let received_machine_ns = pace_ns_of_tick(100) + 1_000_000;
    let decided_at_machine_ns = pace_ns_of_tick(102) + 1_000_000;
    project_clock.take_a_presentation_reported_when(
        "viewer",
        PresentationReported {
            sequence: 1,
            presented_at_ns: 0,
            sent_at_ns: 2_000_000,
        },
        received_machine_ns,
        || decided_at_machine_ns,
    );
    assert_eq!(ticks_published(&project_clock)[0].index, 103);
}

/// One presenter drives the beat at a time, and a report that comes out of its turn changes
/// nothing. Once the presenter falls silent the timer carries the beat on at the project's rate,
/// and another presenter may take it.
///
/// Fail-without-fix: let any presenter's report count, and two viewers anchor the beat anew on
/// each other's every report.
#[test]
fn one_presenter_drives_the_beat_until_it_falls_silent() {
    let project_clock = a_clock_naming_a_presenter();
    report(&project_clock, "viewer", 0, 0);
    report(&project_clock, "viewer", 1, 0);
    let newest = *ticks_published(&project_clock).last().unwrap();
    assert_eq!(
        report(&project_clock, "another", 2, 0),
        BeatAsAPresenterFindsIt::DrivenByAnotherPresenter
    );
    assert_eq!(
        report(&project_clock, "viewer", 1, 0),
        BeatAsAPresenterFindsIt::DrivenByThisPresenter
    );
    assert_eq!(ticks_published(&project_clock), []);

    let silent_until_ns = newest.pace_ns + 100_000_000;
    assert!(
        project_clock.hand_the_beat_to_its_timer_after_its_source_fell_silent(
            &project_clock.hold_off_device_frame_writes(),
            silent_until_ns,
        )
    );
    let on_the_timer = project_clock.beat_as_it_is_driven();
    assert!(matches!(
        on_the_timer.driven_by,
        DrivenBy::ItsTimer {
            waits_for_its_source: true,
            ..
        }
    ));
    assert_eq!(
        on_the_timer.pace_ns_of_tick(newest.index + 61) - silent_until_ns,
        1_000_000_000,
        "at the project's own rate"
    );

    let sequence = 40;
    assert!(shown_at_machine_ns(sequence) > silent_until_ns);
    assert_eq!(
        report(&project_clock, "another", sequence, 0),
        BeatAsAPresenterFindsIt::DrivenByThisPresenter
    );
    assert!(ticks_published(&project_clock)[0].index > newest.index);
}

/// A clock that names no presenter takes no report.
#[test]
fn a_clock_that_names_no_presenter_is_driven_by_none() {
    for beat_source in [None, Some(ProjectBeatSource::Node("camera".to_string()))] {
        let project_clock = a_clock_with_its_beat_from(beat_source);
        let before = project_clock.published();
        assert_eq!(
            report(&project_clock, "viewer", 0, 0),
            BeatAsAPresenterFindsIt::NotDrivenByPresenters
        );
        assert_eq!(project_clock.published(), before);
        assert_eq!(ticks_published(&project_clock), []);
    }
}
