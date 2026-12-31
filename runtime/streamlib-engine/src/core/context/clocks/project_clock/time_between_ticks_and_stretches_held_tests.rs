// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{ProjectBeat, ProjectClock, ProjectClockSpec};

fn milliseconds_between_ticks(spec: ProjectClockSpec) -> Option<f64> {
    ProjectClock::starting_at(spec, 0)
        .machine_ns_between_ticks()
        .map(|ns| (ns / 1_000.0).round() / 1_000.0)
}

#[test]
fn a_tick_is_as_long_as_the_clock_makes_it_and_a_clock_that_keeps_no_real_time_has_none() {
    let at_24 = ProjectClockSpec::Real {
        beat: ProjectBeat::new(24, 1).unwrap(),
        beat_source: None,
    };
    assert_eq!(
        milliseconds_between_ticks(ProjectClockSpec::real()),
        Some(16.667)
    );
    assert_eq!(milliseconds_between_ticks(at_24), Some(41.667));
    let scaled = |scale| ProjectClockSpec::Scaled {
        scale,
        step_ns: 10_000_000,
    };
    assert_eq!(milliseconds_between_ticks(scaled(0.5)), Some(33.333));
    assert_eq!(
        milliseconds_between_ticks(scaled(2.0)),
        None,
        "faster than real time"
    );
    let stepped = |pace| ProjectClockSpec::Stepped {
        step_ns: 10_000_000,
        pace,
        stop_after_steps: None,
    };
    assert_eq!(milliseconds_between_ticks(stepped(None)), None);
    assert_eq!(milliseconds_between_ticks(stepped(Some(0.5))), Some(20.0));
    assert_eq!(milliseconds_between_ticks(stepped(Some(4.0))), None);
}

#[test]
fn a_moment_is_held_from_each_hold_until_the_project_carried_on() {
    let clock = ProjectClock::starting_at(ProjectClockSpec::real(), 0);
    clock.hold_where_it_stands_at(100);
    clock.hold_where_it_stands_at(150);
    clock.carry_on_from_where_it_was_held_at(200);
    clock.hold_where_it_stands_at(300);
    let held_at = |machine_ns| clock.was_held_at(machine_ns);
    assert_eq!(
        [99, 100, 199, 200, 299, 300, 9_000].map(held_at),
        [false, true, true, false, false, true, true]
    );
}
