// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_real_clock_reads_the_machine_clock_itself() {
    let clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let before = machine_monotonic_now_ns();
    let project_now = clock.now_ns();
    let after = machine_monotonic_now_ns();
    assert!(before <= project_now && project_now <= after);
    assert_eq!(clock.reading().mode, "real");
    assert_eq!(clock.reading().scale, 1.0);
}

#[test]
fn a_scaled_clock_starts_at_the_machine_clock_and_runs_at_its_scale() {
    let started_at = 1_000_000_000;
    let clock = ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS,
        },
        started_at,
    );
    assert_eq!(clock.project_time_ns_at(started_at), started_at);
    assert_eq!(
        clock.project_time_ns_at(started_at + 2_000_000),
        started_at + 1_000_000
    );
    assert_eq!(clock.reading().mode, "scaled");
    assert_eq!(clock.reading().scale, 0.5);
}

#[test]
fn a_published_clock_reads_the_same_in_any_process() {
    let started_at = 5_000;
    let clock = ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.25,
            step_ns: 10,
        },
        started_at,
    );
    let published = clock.published();
    assert_eq!(
        project_time_ns_on_a_published_clock(&published, started_at + 4_000),
        clock.project_time_ns_at(started_at + 4_000)
    );
    assert_eq!(
        project_clock_reading_of_a_published_clock(&published),
        clock.reading()
    );
}

#[test]
fn a_stepped_clock_reads_its_open_steps_time() {
    let mut published = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: None,
            stop_after_steps: None,
        },
        7_000,
    )
    .published();
    published.step_index = 3;
    assert_eq!(
        project_time_ns_on_a_published_clock(&published, i64::MAX),
        7_300
    );
}

#[test]
fn a_stepped_clock_reads_no_open_step_on_its_board_until_the_first_opens() {
    let project_clock = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: None,
            stop_after_steps: None,
        },
        7_000,
    );
    assert_eq!(
        project_clock_reading_of_a_published_clock(&project_clock.published()).step_index,
        None
    );
    assert_eq!(project_clock.open_the_waiting_step_at(7_000), Some(0));
    assert_eq!(
        project_clock_reading_of_a_published_clock(&project_clock.published()).step_index,
        Some(0)
    );
}

#[test]
fn a_step_opens_to_a_deeper_node_only_once_its_wave_opens() {
    let project_clock = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: None,
            stop_after_steps: None,
        },
        7_000,
    );
    assert_eq!(project_clock.open_the_waiting_step_at(7_000), Some(0));
    assert_eq!(
        project_clock.wait_for_a_step_opened_to_depth_after(None, || 0, Duration::ZERO),
        Some(0)
    );
    assert_eq!(
        project_clock.wait_for_a_step_opened_to_depth_after(None, || 1, Duration::ZERO),
        None
    );
    assert_eq!(
        step_open_to_depth_on_a_published_clock(&project_clock.published(), 1),
        None
    );

    assert!(project_clock.open_the_waves_of_the_step_to(0, 1));
    assert_eq!(
        project_clock.wait_for_a_step_opened_to_depth_after(None, || 1, Duration::ZERO),
        Some(0)
    );
    assert_eq!(
        step_open_to_depth_on_a_published_clock(&project_clock.published(), 1),
        Some(0)
    );
    assert_eq!(
        project_clock.wait_for_a_step_opened_to_depth_after(None, || 2, Duration::ZERO),
        None
    );
}

#[test]
fn the_next_step_opens_at_the_first_wave_again() {
    let project_clock = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: None,
            stop_after_steps: None,
        },
        7_000,
    );
    assert_eq!(project_clock.open_the_waiting_step_at(7_000), Some(0));
    assert!(project_clock.open_the_waves_of_the_step_to(0, 3));
    assert!(project_clock.open_the_step_after(0));
    assert_eq!(project_clock.published().wave_open, 0);
    assert_eq!(
        project_clock.wait_for_a_step_opened_to_depth_after(Some(0), || 1, Duration::ZERO),
        None
    );
    assert!(
        !project_clock.open_the_waves_of_the_step_to(0, 1),
        "a wave of a step no longer open opens nothing"
    );
}

#[test]
fn the_spec_reads_and_writes_the_graph_documents_clock_key() {
    let read = |json: serde_json::Value| serde_json::from_value::<ProjectClockSpec>(json);
    assert_eq!(
        read(serde_json::json!({"mode": "real"})).unwrap(),
        ProjectClockSpec::real()
    );
    assert_eq!(
        read(serde_json::json!({"mode": "scaled", "scale": 0.5})).unwrap(),
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS
        }
    );
    assert_eq!(
        read(serde_json::json!({"mode": "stepped", "step_ns": 10})).unwrap(),
        ProjectClockSpec::Stepped {
            step_ns: 10,
            pace: None,
            stop_after_steps: None
        }
    );
    assert!(read(serde_json::json!({"mode": "scaled", "scale": 0.5, "speed": 2})).is_err());
    assert!(read(serde_json::json!({"mode": "warped"})).is_err());
    assert_eq!(
        serde_json::to_value(ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 20
        })
        .unwrap(),
        serde_json::json!({"mode": "scaled", "scale": 0.5, "step_ns": 20})
    );
}

#[test]
fn a_spec_this_runtime_cannot_run_is_refused_naming_the_project() {
    let refusal = |spec: ProjectClockSpec| {
        refuse_a_project_clock_this_runtime_cannot_run(&spec, "rig")
            .unwrap_err()
            .to_string()
    };
    assert!(
        refusal(ProjectClockSpec::Scaled {
            scale: 0.0,
            step_ns: 1
        })
        .contains("`rig`")
    );
    assert!(
        refusal(ProjectClockSpec::Scaled {
            scale: f64::NAN,
            step_ns: 1
        })
        .contains("finite")
    );
    assert!(
        refusal(ProjectClockSpec::Stepped {
            step_ns: 0,
            pace: None,
            stop_after_steps: None
        })
        .contains("a step of 0 ns")
    );
    assert!(
        refusal(ProjectClockSpec::Stepped {
            step_ns: 1,
            pace: Some(-1.0),
            stop_after_steps: None
        })
        .contains("paced at -1")
    );
    assert!(
        refusal(ProjectClockSpec::Stepped {
            step_ns: 1,
            pace: None,
            stop_after_steps: Some(0)
        })
        .contains("after 0 steps")
    );
    refuse_a_project_clock_this_runtime_cannot_run(
        &ProjectClockSpec::Stepped {
            step_ns: 1,
            pace: Some(2.0),
            stop_after_steps: Some(1),
        },
        "rig",
    )
    .unwrap();
    refuse_a_project_clock_this_runtime_cannot_run(&ProjectClockSpec::real(), "rig").unwrap();
    refuse_a_project_clock_this_runtime_cannot_run(
        &ProjectClockSpec::Scaled {
            scale: 1.0,
            step_ns: 1,
        },
        "rig",
    )
    .unwrap();
    refuse_a_project_clock_this_runtime_cannot_run(
        &ProjectClockSpec::Scaled {
            scale: 8.0,
            step_ns: 1,
        },
        "rig",
    )
    .unwrap();
}

fn a_half_speed_clock_started_at(machine_now_ns: i64) -> ProjectClock {
    ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS,
        },
        machine_now_ns,
    )
}

#[test]
fn a_rescale_carries_project_time_on_from_where_it_stands() {
    let clock = a_half_speed_clock_started_at(1_000);
    clock
        .rescale_at("warped", 0.25, 5_000)
        .expect("a scaled clock rescales");

    assert_eq!(clock.project_time_ns_at(5_000), 3_000);
    assert_eq!(clock.project_time_ns_at(9_000), 4_000);
    assert_eq!(clock.reading().scale, 0.25);
    assert_eq!(
        clock.spec(),
        ProjectClockSpec::Scaled {
            scale: 0.25,
            step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS
        }
    );
}

#[test]
fn a_rescale_is_refused_on_a_clock_that_does_not_scale_or_past_what_runs() {
    let real = ProjectClock::starting_at(ProjectClockSpec::real(), 0);
    let refusal = real.rescale_at("on-the-wall", 0.5, 10).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("`on-the-wall` runs on a real clock")
    );

    let scaled = a_half_speed_clock_started_at(0);
    for refused_scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(scaled.rescale_at("warped", refused_scale, 10).is_err());
    }
    assert_eq!(scaled.reading().scale, 0.5);
    assert_eq!(scaled.project_time_ns_at(10), 5);
}

#[test]
fn a_project_deadline_converts_to_the_machine_time_the_clock_reaches_it() {
    let clock = a_half_speed_clock_started_at(1_000);
    assert_eq!(clock.machine_time_ns_reaching(1_500, 1_000), 2_000);
    clock
        .rescale_at("warped", 0.25, 2_000)
        .expect("a scaled clock rescales");
    assert_eq!(clock.machine_time_ns_reaching(1_750, 2_000), 3_000);

    let real = ProjectClock::starting_at(ProjectClockSpec::real(), 0);
    assert_eq!(real.machine_time_ns_reaching(700, 500), 700);
}

fn a_clock_at_four_times_real_time_started_at(machine_now_ns: i64) -> ProjectClock {
    ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 4.0,
            step_ns: 100,
        },
        machine_now_ns,
    )
}

#[test]
fn a_scaled_clock_above_real_time_runs_in_steps_paced_at_its_scale() {
    let clock = a_clock_at_four_times_real_time_started_at(1_000);
    assert!(clock.runs_behind_the_step_barrier());
    assert_eq!(clock.project_time_ns_at(9_000), 1_000);
    assert_eq!(clock.reading().step_ns, Some(100));
    assert_eq!(clock.reading().step_index, None);
    assert_eq!(clock.step_open_behind_the_barrier(), None);

    assert_eq!(clock.open_the_waiting_step_at(5_000), Some(0));
    assert_eq!(clock.open_the_waiting_step_at(5_000), None);
    assert_eq!(clock.project_time_ns_at(9_000), 1_000);
    assert!(clock.open_the_step_after_at(0, 5_000));
    assert!(!clock.open_the_step_after_at(0, 5_000));
    assert_eq!(clock.project_time_ns_at(9_000), 1_100);
    assert_eq!(clock.reading().step_index, Some(1));
    assert_eq!(clock.step_open_behind_the_barrier(), Some(1));
    assert_eq!(clock.machine_time_ns_the_step_opens(2), Some(5_050));
    assert_eq!(
        clock.wait_for_a_step_opened_after(Some(0), Duration::ZERO),
        Some(1)
    );
}

#[test]
fn crossing_real_time_live_moves_the_clock_in_and_out_of_steps_at_its_project_time() {
    let clock = ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 100,
        },
        1_000,
    );
    assert!(!clock.runs_behind_the_step_barrier());
    assert_eq!(clock.machine_time_ns_the_step_opens(0), None);

    let reading = clock.rescale_at("warped", 4.0, 3_000).unwrap();
    assert_eq!(reading.step_ns, Some(100));
    assert!(clock.runs_behind_the_step_barrier());
    assert_eq!(clock.project_time_ns_at(3_000), 2_000);
    assert_eq!(clock.project_time_ns_at(90_000), 2_000);
    assert_eq!(clock.open_the_waiting_step_at(3_000), Some(0));
    assert!(clock.open_the_step_after_at(0, 3_000));
    assert_eq!(clock.project_time_ns_at(3_000), 2_100);
    assert_eq!(clock.machine_time_ns_the_step_opens(2), Some(3_050));

    let reading = clock.rescale_at("warped", 0.5, 4_000).unwrap();
    assert_eq!((reading.step_ns, reading.step_index), (None, None));
    assert!(!clock.runs_behind_the_step_barrier());
    assert_eq!(clock.project_time_ns_at(4_000), 2_100);
    assert_eq!(clock.project_time_ns_at(6_000), 3_100);
    assert_eq!(clock.step_open_behind_the_barrier(), None);
    assert!(!clock.open_the_step_after_at(1, 6_000));
    assert_eq!(clock.open_the_waiting_step_at(6_000), None);
    assert_eq!(
        clock.wait_for_a_step_opened_after(Some(1), Duration::from_secs(5)),
        None
    );

    clock.rescale_at("warped", 2.0, 6_000).unwrap();
    assert_eq!(clock.project_time_ns_at(6_000), 3_100);
    assert_eq!(clock.open_the_waiting_step_at(6_000), Some(2));
    assert_eq!(clock.project_time_ns_at(6_000), 3_100);
    assert!(clock.open_the_step_after_at(2, 6_000));
    assert_eq!(clock.project_time_ns_at(6_000), 3_200);
}

#[test]
fn a_rescale_above_real_time_keeps_the_open_step_and_paces_the_next_at_the_new_scale() {
    let clock = a_clock_at_four_times_real_time_started_at(0);
    assert_eq!(clock.open_the_waiting_step_at(0), Some(0));
    assert!(clock.open_the_step_after_at(0, 0));
    clock.rescale_at("warped", 2.0, 1_000).unwrap();
    assert_eq!(clock.step_open_behind_the_barrier(), Some(1));
    assert_eq!(clock.project_time_ns_at(1_000), 100);
    assert_eq!(clock.machine_time_ns_the_step_opens(2), Some(1_050));
}

#[test]
fn a_paced_stepped_clocks_steps_open_no_earlier_than_their_share_of_real_time() {
    let stepped_at = |pace: Option<f64>| {
        ProjectClock::starting_at(
            ProjectClockSpec::Stepped {
                step_ns: 10_000_000,
                pace,
                stop_after_steps: None,
            },
            0,
        )
    };
    let paced_at_twice_real_time = stepped_at(Some(2.0));
    assert_eq!(
        paced_at_twice_real_time.open_the_waiting_step_at(1_000),
        Some(0)
    );
    assert_eq!(
        paced_at_twice_real_time.machine_time_ns_the_step_opens(4),
        Some(20_001_000)
    );
    let unpaced = stepped_at(None);
    assert_eq!(unpaced.open_the_waiting_step_at(1_000), Some(0));
    assert_eq!(unpaced.machine_time_ns_the_step_opens(4), None);
}

#[test]
fn a_scaled_clock_that_falls_behind_its_pace_slows_rather_than_bursting() {
    let clock = a_clock_at_four_times_real_time_started_at(0);
    assert_eq!(clock.open_the_waiting_step_at(0), Some(0));
    assert!(clock.open_the_step_after_at(0, 1_000));
    assert_eq!(clock.machine_time_ns_the_step_opens(2), Some(1_025));

    let stepped = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: Some(4.0),
            stop_after_steps: None,
        },
        0,
    );
    assert_eq!(stepped.open_the_waiting_step_at(0), Some(0));
    assert!(stepped.open_the_step_after_at(0, 1_000));
    assert_eq!(stepped.machine_time_ns_the_step_opens(2), Some(50));
}

#[test]
fn no_node_is_admitted_while_the_clock_steps() {
    let clock = ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 100,
        },
        0,
    );
    let mut admitted = false;
    assert!(clock.admit_unless_it_steps(|| admitted = true));
    assert!(admitted);
    assert!(
        clock
            .rescale_unless_a_node_holds_it_under_real_time("warped", 2.0, || Some(
                "camera".to_owned()
            ))
            .unwrap_err()
            .to_string()
            .contains("`camera`")
    );
    clock.rescale_at("warped", 2.0, 10).unwrap();
    assert!(!clock.admit_unless_it_steps(|| unreachable!("refused while stepping")));
    assert!(clock.wait_until_it_runs_behind_the_step_barrier(Duration::ZERO));
}

#[test]
fn a_held_scaled_clock_stands_still_while_its_pace_runs_on_and_carries_on_from_where_it_was_held() {
    let clock = a_half_speed_clock_started_at(1_000);
    clock.hold_where_it_stands_at(3_000);
    assert!(clock.is_held());
    assert_eq!(clock.project_time_ns_at(3_000), 2_000);
    assert_eq!(clock.project_time_ns_at(90_000), 2_000);
    assert_eq!(clock.pace_time_ns_at(90_000), 45_500);
    assert_eq!(clock.reading().scale, 0.5);

    clock.carry_on_from_where_it_was_held_at(90_000);
    assert!(!clock.is_held());
    assert_eq!(clock.project_time_ns_at(90_000), 2_000);
    assert_eq!(clock.project_time_ns_at(92_000), 3_000);
    assert_eq!(clock.pace_time_ns_at(92_000), 46_500);
}

#[test]
fn a_rescale_while_held_keeps_project_time_held_and_it_carries_on_at_the_new_scale() {
    let clock = a_half_speed_clock_started_at(0);
    clock.hold_where_it_stands_at(2_000);
    let reading = clock.rescale_at("warped", 0.25, 5_000).unwrap();
    assert_eq!(reading.scale, 0.25);
    assert!(clock.is_held());
    assert_eq!(clock.project_time_ns_at(9_000), 1_000);

    clock.carry_on_from_where_it_was_held_at(10_000);
    assert_eq!(clock.project_time_ns_at(10_000), 1_000);
    assert_eq!(clock.project_time_ns_at(14_000), 2_000);
}

#[test]
fn a_held_clock_behind_the_step_barrier_still_opens_every_step_while_its_project_time_stands() {
    let clock = a_clock_at_four_times_real_time_started_at(0);
    assert_eq!(clock.open_the_waiting_step_at(0), Some(0));
    clock.hold_where_it_stands_at(10);
    assert!(clock.open_the_step_after_at(0, 1_000_000));
    assert!(clock.open_the_step_after_at(1, 1_000_000));
    assert_eq!(clock.step_open_behind_the_barrier(), Some(2));
    assert_eq!(clock.project_time_ns_at(1_000_000), 0);
    assert_eq!(clock.pace_time_ns_at(1_000_000), 200);

    clock.carry_on_from_where_it_was_held_at(1_000_000);
    assert_eq!(clock.project_time_ns_at(1_000_000), 0);
    assert!(clock.open_the_step_after_at(2, 1_000_000));
    assert_eq!(clock.project_time_ns_at(1_000_000), 100);

    let stepped = ProjectClock::starting_at(
        ProjectClockSpec::Stepped {
            step_ns: 100,
            pace: Some(4.0),
            stop_after_steps: None,
        },
        0,
    );
    stepped.hold_where_it_stands_at(0);
    assert_eq!(stepped.open_the_waiting_step_at(0), Some(0));
    assert!(stepped.open_the_step_after_at(0, 5_000));
    assert_eq!(stepped.project_time_ns_at(5_000), 0);
    stepped.carry_on_from_where_it_was_held_at(5_000);
    assert!(stepped.open_the_step_after_at(1, 5_000));
    assert_eq!(stepped.project_time_ns_at(5_000), 100);
}

#[test]
fn a_held_real_time_clock_stands_still_while_the_machine_clock_runs_on_then_runs_behind_it() {
    let clock = ProjectClock::starting_at(ProjectClockSpec::real(), 1_000);
    clock.hold_where_it_stands_at(4_000);
    assert!(clock.is_held());
    assert_eq!(clock.project_time_ns_at(9_000), 4_000);
    assert_eq!(clock.pace_time_ns_at(9_000), 9_000);
    assert_eq!(clock.reading().mode, "real");

    clock.carry_on_from_where_it_was_held_at(10_000);
    assert!(!clock.is_held());
    assert_eq!(clock.project_time_ns_at(10_000), 4_000);
    assert_eq!(clock.project_time_ns_at(10_500), 4_500);
    assert_eq!(clock.pace_time_ns_at(10_500), 10_500);
}

#[test]
fn a_held_clock_publishes_its_held_project_time_to_every_reader() {
    let clock = a_half_speed_clock_started_at(0);
    clock.hold_where_it_stands_at(2_000);
    let published = clock.published();
    assert_eq!(published.time_is_held, 1);
    assert_eq!(
        project_time_ns_on_a_published_clock(&published, 50_000),
        1_000
    );
    assert_eq!(
        pace_time_ns_on_a_published_clock(&published, 50_000),
        25_000
    );

    clock.carry_on_from_where_it_was_held_at(50_000);
    let published = clock.published();
    assert_eq!(published.time_is_held, 0);
    assert_eq!(
        project_time_ns_on_a_published_clock(&published, 52_000),
        2_000
    );
}

/// A tick's project time stands still while project time is held and carries on from there, as
/// the clock's own does, though its pace runs on.
///
/// Fail-without-fix: read a tick's time as its pace time, and Every keeps firing while project
/// time is held.
#[test]
fn a_ticks_project_time_stands_while_project_time_is_held_and_carries_on_from_there() {
    let clock = a_half_speed_clock_started_at(0);
    let project_time_of_the_tick_at = |machine_ns| {
        let published = clock.published();
        let pace_ns = pace_time_ns_on_a_published_clock(&published, machine_ns);
        project_time_ns_at_a_pace_time_on_a_published_clock(&published, pace_ns)
    };
    assert_eq!(project_time_of_the_tick_at(1_000), 500);
    clock.hold_where_it_stands_at(2_000);
    assert_eq!(
        project_time_of_the_tick_at(1_000),
        500,
        "a tick due before the hold keeps its time"
    );
    assert_eq!(project_time_of_the_tick_at(8_000), 1_000);
    assert_eq!(project_time_of_the_tick_at(50_000), 1_000);
    let due_during_the_hold = pace_time_ns_on_a_published_clock(&clock.published(), 49_000);
    clock.carry_on_from_where_it_was_held_at(50_000);
    assert_eq!(
        project_time_ns_at_a_pace_time_on_a_published_clock(
            &clock.published(),
            due_during_the_hold
        ),
        1_000,
        "a tick due during the hold and read after it stays where time was held"
    );
    assert_eq!(project_time_of_the_tick_at(52_000), 2_000);
}

#[test]
fn holding_or_releasing_twice_changes_nothing_the_first_did_not() {
    let clock = a_half_speed_clock_started_at(0);
    clock.hold_where_it_stands_at(2_000);
    clock.hold_where_it_stands_at(8_000);
    assert_eq!(clock.project_time_ns_at(9_000), 1_000);
    clock.carry_on_from_where_it_was_held_at(10_000);
    clock.carry_on_from_where_it_was_held_at(20_000);
    assert_eq!(clock.project_time_ns_at(20_000), 6_000);
}

#[test]
fn a_rescale_reads_the_machine_time_while_no_node_can_read_project_time() {
    let clock = a_half_speed_clock_started_at(1_000);

    clock
        .rescale_when(
            "warped",
            0.25,
            || {
                assert!(
                    clock.published.try_read().is_none(),
                    "a node reading project time now would read it against the scale being \
                     replaced, at a machine time later than the one the rescale lands on"
                );
                5_000
            },
            || None,
        )
        .expect("a scaled clock rescales");

    assert_eq!(clock.project_time_ns_at(5_000), 3_000);
}

#[test]
fn project_time_never_steps_back_in_the_engine_while_its_clock_is_rescaled_slower_and_faster() {
    let clock = ProjectClock::starting_now(ProjectClockSpec::Scaled {
        scale: 0.5,
        step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS,
    });

    assert_project_time_never_steps_back_while(
        || {
            clock
                .rescale("warped", 0.25)
                .expect("a scaled clock rescales");
            clock
                .rescale("warped", 0.5)
                .expect("a scaled clock rescales");
        },
        || clock.now_ns(),
    );
}
