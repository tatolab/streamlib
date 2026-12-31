// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfAMeasuredWireOnTheWire, MeasuredWireOnTheWire, ProjectClockSpec,
    WireCountsOfOneSecondOnTheWire,
};

use streamlib_ipc_types::{ContentReadAtOneMoment, ContentReadOnOneLink};

use super::wires_of_one_second::{WiresListed, ages_when_read_ms};
use super::*;

const SECOND: u64 = NANOSECONDS_IN_A_SECOND;

fn a_wire(link: usize) -> MeasuredWireOnTheWire {
    let end = |node: &str, port: &str| EndOfAMeasuredWireOnTheWire {
        node_id: format!("{node}-{link}"),
        node: node.to_owned(),
        comp: Some("main".to_owned()),
        port: port.to_owned(),
    };
    MeasuredWireOnTheWire {
        link: format!("L{link}"),
        made: 7,
        source: end("Camera", "video"),
        target: end("Blur", "image"),
    }
}

/// `wire_count` wires, each sent `sent` messages, all of them read.
fn wires_each_sent(wire_count: usize, sent: u64) -> MeasuredOfOneSecond {
    let wires = WiresOfOneSecond {
        listed: WiresListed {
            counted: (0..wire_count).map(a_wire).collect(),
            worked_out_at_each_read: Vec::new(),
        },
        counts: WireCountsOfOneSecondOnTheWire {
            wire_list: 0,
            sent: vec![sent; wire_count],
            read: vec![sent; wire_count],
            passed_over: vec![0; wire_count],
            dropped: vec![0; wire_count],
            age_of_the_last_read_ms: Some(vec![Some(16.7); wire_count]),
            age_of_the_oldest_read_ms: Some(vec![Some(33.4); wire_count]),
        },
    };
    MeasuredOfOneSecond {
        wires,
        ..MeasuredOfOneSecond::default()
    }
}

/// What a viewer last sent `last_sent` is sent of the project loaded as `project_tag`.
fn sent_since(
    live: &LivePerformanceOfOneProject,
    last_sent: Option<LivePerformanceLastSent>,
    project_tag: LoadedProjectTag,
) -> Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)> {
    live.measured_since(last_sent, "live", project_tag)
}

fn sent_on_the_first_wire(measured: &LivePerformanceMeasuredOnTheWire) -> Vec<u64> {
    measured
        .seconds
        .iter()
        .map(|second| second.wires.sent[0])
        .collect()
}

fn wire_lists_of(measured: &LivePerformanceMeasuredOnTheWire) -> Vec<u64> {
    measured
        .wire_lists
        .iter()
        .map(|list| list.wire_list)
        .collect()
}

#[test]
fn a_viewer_is_sent_the_last_minute_at_once_then_each_second_alone() {
    let tag = LoadedProjectTag::next_in_this_process().unwrap();
    let live = LivePerformanceOfOneProject::default();
    assert!(sent_since(&live, None, tag).is_none());
    for second in 1..=70 {
        live.keep(second * SECOND, wires_each_sent(1, second));
    }

    let (minute, last_sent) = sent_since(&live, None, tag).expect("a minute was measured");
    assert!(minute.starts_over);
    assert_eq!(
        sent_on_the_first_wire(&minute),
        (11..=70).collect::<Vec<_>>()
    );
    assert_eq!(wire_lists_of(&minute), [1]);
    assert_eq!(minute.seconds[0].measured_at_us, 11_000_000);
    assert!(sent_since(&live, Some(last_sent), tag).is_none());

    live.keep(71 * SECOND, wires_each_sent(1, 71));
    let (one, last_sent) = sent_since(&live, Some(last_sent), tag).unwrap();
    assert!(!one.starts_over);
    assert_eq!(sent_on_the_first_wire(&one), [71]);
    assert_eq!(wire_lists_of(&one), [0; 0], "the list was sent already");

    live.keep(72 * SECOND, wires_each_sent(1, 72));
    live.keep(73 * SECOND, wires_each_sent(1, 73));
    let (two, _) = sent_since(&live, Some(last_sent), tag).unwrap();
    assert_eq!(sent_on_the_first_wire(&two), [72, 73], "one was missed");
}

/// Mental-revert: send only the latest list, and the seconds before a wire was added are read
/// against wires they do not hold.
#[test]
fn every_list_a_second_names_is_sent_once_and_let_go_of_with_its_last_second() {
    let tag = LoadedProjectTag::next_in_this_process().unwrap();
    let live = LivePerformanceOfOneProject::default();
    live.keep(SECOND, wires_each_sent(1, 1));
    let (_, last_sent) = sent_since(&live, None, tag).unwrap();
    live.keep(2 * SECOND, wires_each_sent(2, 2));

    let (added_to, _) = sent_since(&live, Some(last_sent), tag).unwrap();
    assert_eq!(wire_lists_of(&added_to), [2]);
    assert_eq!(added_to.wire_lists[0].counted.len(), 2);
    let (both, _) = sent_since(&live, None, tag).unwrap();
    assert_eq!(wire_lists_of(&both), [1, 2]);
    assert_eq!(
        both.seconds
            .iter()
            .map(|second| second.wires.wire_list)
            .collect::<Vec<_>>(),
        [1, 2]
    );

    for second in 3..=61 {
        live.keep(second * SECOND, wires_each_sent(2, second));
    }
    let (a_minute_later, _) = sent_since(&live, None, tag).unwrap();
    assert_eq!(wire_lists_of(&a_minute_later), [2]);
}

#[test]
fn a_viewer_of_a_project_loaded_again_starts_over() {
    let earlier = LivePerformanceOfOneProject::default();
    earlier.keep(SECOND, wires_each_sent(1, 100));
    let (_, last_sent) = sent_since(
        &earlier,
        None,
        LoadedProjectTag::next_in_this_process().unwrap(),
    )
    .unwrap();
    let loaded_again = LivePerformanceOfOneProject::default();
    loaded_again.keep(5 * SECOND, wires_each_sent(1, 3));
    let (measured, _) = sent_since(
        &loaded_again,
        Some(last_sent),
        LoadedProjectTag::next_in_this_process().unwrap(),
    )
    .unwrap();
    assert!(measured.starts_over);
    assert_eq!(wire_lists_of(&measured), [1]);
    assert_eq!(sent_on_the_first_wire(&measured), [3]);
}

/// A second of a graph as large as the largest sample, its counts those of ten minutes at 60 a
/// second.
#[test]
fn a_second_of_214_wires_is_about_five_kilobytes() {
    let tag = LoadedProjectTag::next_in_this_process().unwrap();
    let live = LivePerformanceOfOneProject::default();
    live.keep(SECOND, wires_each_sent(214, 36_000));
    let (_, last_sent) = sent_since(&live, None, tag).unwrap();
    live.keep(2 * SECOND, wires_each_sent(214, 36_060));
    let (one, _) = sent_since(&live, Some(last_sent), tag).unwrap();
    let bytes = serde_json::to_string(&one).unwrap().len();
    assert!((4_000..6_500).contains(&bytes), "{bytes} bytes");
}

/// The clock starts at machine second 10 with project time 0.
#[test]
fn content_is_as_old_as_project_time_passed_from_its_stamp_to_its_read() {
    const MS: i64 = 1_000_000;
    let started_at = 10 * SECOND as i64;
    let clock = ProjectClock::starting_at(ProjectClockSpec::default(), started_at);
    let read_by = |reads: &[(i64, i64)]| {
        let mut content_read = ContentReadOnOneLink::default();
        for &(read_at_ms, age_ms) in reads {
            let read_at_ns = started_at + read_at_ms * MS;
            content_read.note(ContentReadAtOneMoment {
                read_at_monotonic_ns: read_at_ns as u64,
                content_time_ns: clock.project_time_ns_at(read_at_ns) - age_ms * MS,
            });
        }
        content_read
    };
    let one = read_by(&[(1_100, 250), (1_600, 17), (2_050, 900)]);
    let other = read_by(&[(1_700, 40)]);
    let ages = |second_end| ages_when_read_ms([&one, &other].into_iter(), second_end, &clock);
    assert_eq!(ages(12 * SECOND), (Some(40.0), Some(250.0)));
    assert_eq!(ages(13 * SECOND), (Some(900.0), Some(900.0)));
    assert_eq!(ages(14 * SECOND), (None, None));
}

/// Mental-revert: look only at whether time is held now, and content read before a hold that has
/// just ended is given an age the hold took off it.
#[test]
fn no_content_ages_while_time_is_held_nor_in_the_second_it_is_carried_on_in() {
    let started_at = 10 * SECOND as i64;
    let at = |second: i64| started_at + second * SECOND as i64;
    let live = LivePerformanceOfOneProject::default();
    let clock = ProjectClock::starting_at(ProjectClockSpec::default(), started_at);
    let ages = |clock: &ProjectClock| live.clock_content_aged_on(clock).is_some();
    assert!(ages(&clock));
    clock.hold_where_it_stands_at(at(1));
    assert!(!ages(&clock));
    clock.carry_on_from_where_it_was_held_at(at(3));
    assert!(!ages(&clock));
    assert!(ages(&clock));
    clock.hold_where_it_stands_at(at(4));
    clock.carry_on_from_where_it_was_held_at(at(5));
    assert!(!ages(&clock), "held and carried on between two seconds");

    let slowed = ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 1,
        },
        started_at,
    );
    assert!(
        LivePerformanceOfOneProject::default()
            .clock_content_aged_on(&slowed)
            .is_none()
    );
}
