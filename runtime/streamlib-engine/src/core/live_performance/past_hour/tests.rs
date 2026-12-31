// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_ipc_types::{RunOfANodeToCount, RunsOfANodeBySecondBoardEntry};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    HowAMeasuredNodeRunsOnTheWire, MeasuredNodeOnTheWire, MeasuredWireOnTheWire,
    NameANodeGaveOnTheWire,
};

use super::*;
use crate::core::performance_recording::{PictureFinishedLately, PicturesFinishedLately};

const SECOND: u64 = NANOSECONDS_IN_A_SECOND;
const MS: u64 = 1_000_000;

/// The hour begins on a whole ten seconds.
const BEGAN_NS: u64 = 5_000 * SECOND;
/// The clock time of the machine's monotonic zero.
const UNIX_MS_AT_ZERO: u64 = 1_800_000_000_000;

fn node(number: u128) -> Uuid {
    Uuid::from_u128(number)
}

/// The runs of a node in the second that ends at `second_end_ns`, each as long as `took_ms` says.
fn runs_of(second_end_ns: u64, took_ms: &[u64]) -> RunsOfANodeInOneSecond {
    let mut by_second = RunsOfANodeBySecondBoardEntry::default();
    for took_ms in took_ms {
        by_second.count(&RunOfANodeToCount {
            finished_at_monotonic_ns: second_end_ns - SECOND / 2,
            elapsed_ns: took_ms * MS,
            processor_time_ns: Some(MS),
            ticks_skipped: 1,
        });
    }
    by_second
        .in_the_second_that_ended_at(second_end_ns)
        .copied()
        .unwrap_or_default()
}

#[derive(Default)]
struct Second(MeasuredOfOneSecond);

impl Second {
    fn with_a_node(mut self, number: u128, runs: Option<RunsOfANodeInOneSecond>) -> Self {
        let nodes = &mut self.0.nodes;
        nodes.listed.0.push(MeasuredNodeOnTheWire {
            node_id: node(number).to_string(),
            node: format!("node {number}"),
            comp: Some("main".to_owned()),
            runs: HowAMeasuredNodeRunsOnTheWire::OnEachTickOrMessage,
        });
        nodes.runs.push((node(number), runs));
        nodes.did.graphics_ms.push(runs.map(|_| 2.0));
        self
    }

    fn with_a_wire(mut self, link: &str, made: u64, sent: u64, age_ms: Option<f64>) -> Self {
        let end = |node: &str| EndOfAMeasuredWireOnTheWire {
            node_id: node.to_owned(),
            node: node.to_owned(),
            comp: None,
            port: "video".to_owned(),
        };
        let wires = &mut self.0.wires;
        wires.listed.counted.push(MeasuredWireOnTheWire {
            link: link.to_owned(),
            made,
            carries: None,
            source: end("camera"),
            target: end("blur"),
        });
        let counts = &mut wires.counts;
        counts.sent.push(sent);
        counts.read.push(sent);
        counts.passed_over.push(0);
        counts.dropped.push(0);
        counts.age_of_the_last_read_ms = Some(vec![age_ms]);
        counts.age_of_the_oldest_read_ms = Some(vec![age_ms.map(|age| age * 2.0)]);
        self
    }
}

/// An hour kept of a project whose second number `of` ends at [`BEGAN_NS`] and as many seconds.
#[derive(Default)]
struct HourKept {
    past_hour: PastHourOfOneProject,
    recorder: PerformanceRecorderOfOneProject,
}

impl HourKept {
    fn count(&self, second_ends_at_ns: u64, second: &Second) {
        let monotonic_ns = second_ends_at_ns + 70 * MS;
        self.past_hour.count(
            MomentOfAMeasurement {
                monotonic_ns,
                unix_ms: UNIX_MS_AT_ZERO + monotonic_ns / MS,
            },
            &second.0,
            &self.recorder,
        );
    }

    fn read(&self, now_ns: u64, nodes: &[Uuid], links: &[&str]) -> ReadPastHourToolResult {
        let links: Vec<_> = links.iter().map(|link| (*link).to_owned()).collect();
        self.past_hour.read(now_ns, nodes, &links)
    }
}

#[test]
fn a_node_is_told_by_a_point_every_ten_seconds() {
    let hour = HourKept::default();
    for second in 1..=25 {
        let ends_at_ns = BEGAN_NS + second * SECOND;
        let took_ms: &[u64] = if second == 14 {
            &[4, 4, 40]
        } else {
            &[4, 4, 4]
        };
        hour.count(
            ends_at_ns,
            &Second::default().with_a_node(1, Some(runs_of(ends_at_ns, took_ms))),
        );
    }

    let read = hour.read(BEGAN_NS + 25 * SECOND, &[node(1), node(2)], &[]);
    assert_eq!(
        read.points,
        PointsOfThePastHourOnTheWire {
            ended_at_us: vec![5_010_000_000, 5_020_000_000],
            ended_at_unix_ms: vec![UNIX_MS_AT_ZERO + 5_010_000, UNIX_MS_AT_ZERO + 5_020_000],
            seconds_measured: vec![10, 10],
            ticks_skipped_for_the_graphics_card: vec![0, 0],
        },
        "the ten seconds under way are not told of yet"
    );
    assert_eq!(read.nodes.len(), 1, "one never seen is left out");
    let did = &read.nodes[0];
    assert_eq!(
        (did.node.as_str(), did.comp.as_deref()),
        ("node 1", Some("main"))
    );
    assert_eq!(did.runs, [Some(30), Some(30)]);
    assert_eq!(did.longest_ms, [Some(4.0), Some(40.0)]);
    let median = did.median_ms[1].expect("a median");
    assert!((3.7..=4.3).contains(&median), "{median}");
    let of_99 = did.ninety_ninth_percentile_ms[1].expect("a percentile");
    assert!((37.0..=40.0).contains(&of_99), "{of_99}");
    assert_eq!(did.processor_ms_a_second, [Some(3.0), Some(3.0)]);
    assert_eq!(did.graphics_ms_a_second, [Some(2.0), Some(2.0)]);
    assert_eq!(did.ticks_skipped, [Some(30), Some(30)]);
}

#[test]
fn a_stretch_the_project_was_stopped_in_has_no_point() {
    let hour = HourKept::default();
    let counted_at = |second: u64| {
        let ends_at_ns = BEGAN_NS + second * SECOND;
        hour.count(
            ends_at_ns,
            &Second::default().with_a_node(1, Some(runs_of(ends_at_ns, &[5]))),
        );
    };
    (1..=13).for_each(counted_at);
    (48..=50).for_each(counted_at);

    let read = hour.read(BEGAN_NS + 50 * SECOND, &[node(1)], &[]);
    assert_eq!(
        read.points.ended_at_us,
        [5_010_000_000, 5_020_000_000, 5_050_000_000]
    );
    assert_eq!(read.points.seconds_measured, [10, 3, 3]);
    assert_eq!(
        read.points.ended_at_unix_ms[1],
        UNIX_MS_AT_ZERO + 5_020_000,
        "labeled by when it ended, not by when the next was measured"
    );
    assert_eq!(read.nodes[0].runs, [Some(10), Some(3), Some(3)]);
    assert_eq!(read.nodes[0].processor_ms_a_second[1], Some(1.0));
}

#[test]
fn a_node_that_was_not_there_is_null_and_one_that_ran_nothing_is_not() {
    let hour = HourKept::default();
    for second in 1..=30 {
        let ends_at_ns = BEGAN_NS + second * SECOND;
        let the_second = Second::default().with_a_node(1, Some(runs_of(ends_at_ns, &[])));
        let the_second = if (11..=20).contains(&second) {
            the_second.with_a_node(2, Some(runs_of(ends_at_ns, &[1])))
        } else {
            the_second
        };
        hour.count(ends_at_ns, &the_second.with_a_node(3, None));
    }
    let read = hour.read(BEGAN_NS + 30 * SECOND, &[node(1), node(2), node(3)], &[]);
    assert_eq!(
        read.nodes.len(),
        2,
        "one that never had anything to time is left out"
    );
    assert_eq!(read.nodes[0].runs, [Some(0); 3]);
    assert_eq!(read.nodes[0].median_ms, [None; 3]);
    assert_eq!(read.nodes[1].runs, [None, Some(10), None]);
}

#[test]
fn a_value_a_node_reports_is_told_by_the_last_of_each_ten_seconds() {
    let hour = HourKept::default();
    for second in 1..=20 {
        // It paces itself, so its values are all there is to tell of it.
        let mut the_second = Second::default().with_a_node(1, None);
        if second > 10 {
            let reported = &mut the_second.0.steps_and_values;
            reported.listed.values.push(NameANodeGaveOnTheWire {
                node_id: node(1).to_string(),
                name: "copies".to_owned(),
            });
            reported.came_to.last_value.push(second as f64 * 98.5);
        }
        hour.count(BEGAN_NS + second * SECOND, &the_second);
    }
    let read = hour.read(BEGAN_NS + 20 * SECOND, &[node(1)], &[]);
    assert_eq!(
        read.nodes[0].values,
        [ValueOverThePastHourOnTheWire {
            name: "copies".to_owned(),
            last_value: vec![None, Some(1_970.0)],
        }]
    );
}

#[test]
fn a_wire_is_told_by_what_was_sent_in_each_ten_seconds_however_often_it_is_made_again() {
    let hour = HourKept::default();
    let count = |second: u64, link: &str, made: u64, sent: u64, age_ms: Option<f64>| {
        hour.count(
            BEGAN_NS + second * SECOND,
            &Second::default().with_a_wire(link, made, sent, age_ms),
        );
    };
    for second in 1..=10 {
        count(second, "L1", 1, second * 60, Some(second as f64));
    }
    // Its reader's process restarted, then the wire was made again under another id.
    for second in 11..=15 {
        count(second, "L1", 1, (second - 10) * 60, None);
    }
    for second in 16..=20 {
        count(second, "L2", 2, (second - 15) * 30, None);
    }

    let read = hour.read(BEGAN_NS + 20 * SECOND, &[], &["L1", "L2"]);
    assert_eq!(read.wires.len(), 1, "it goes by the id it last had");
    let wire = &read.wires[0];
    assert_eq!(wire.link, "L2");
    assert_eq!(wire.sent, [Some(600), Some(450)]);
    assert_eq!(wire.read, wire.sent);
    assert_eq!(wire.median_age_ms, [Some(6.0), None]);
    assert_eq!(wire.longest_age_ms, [Some(20.0), None]);
}

/// As while a commit holds the graph.
#[test]
fn what_was_sent_in_a_second_not_measured_is_counted_in_no_other() {
    let hour = HourKept::default();
    for (second, sent) in [(1, 60), (2, 120), (7, 420), (8, 480), (8, 480), (10, 600)] {
        hour.count(
            BEGAN_NS + second * SECOND,
            &Second::default().with_a_wire("L1", 1, sent, None),
        );
    }
    let read = hour.read(BEGAN_NS + 10 * SECOND, &[], &["L1"]);
    assert_eq!(read.points.seconds_measured, [5]);
    assert_eq!(read.wires[0].sent, [Some(180)]);
}

#[test]
fn the_time_between_pictures_is_told_but_across_a_start_or_an_untimed_picture() {
    let mut kept = NodeOverThePastHour::default();
    let recorder = PerformanceRecorderOfOneProject::default();
    let told_so_far = recorder.pictures_finished_since(node(1), None).told_so_far;
    let mut count = |second: u64, finished_at_ms: &[u64], untimed: u32, starts_over: bool| {
        let second = SecondCounted {
            ended_at_ns: second * SECOND,
            follows_the_last: true,
        };
        let pictures = finished_at_ms
            .iter()
            .map(|ms| PictureFinishedLately {
                finished_at_ns: ms * MS,
                tick: None,
            })
            .collect();
        kept.count_the_pictures(
            second,
            PicturesFinishedSince {
                finished: PicturesFinishedLately {
                    pictures,
                    untimed,
                    of_its_first_runs: 0,
                },
                starts_over,
                told_so_far,
            },
        );
        let point = kept.under_way.as_ref().unwrap().as_the_point(1);
        (
            point.pictures,
            kept.under_way.as_ref().unwrap().gaps.times,
            point.longest_gap.told(),
        )
    };
    assert_eq!(count(1, &[100, 116], 0, true), (2, 1, Some(16.0)));
    assert_eq!(count(1, &[150], 0, false), (3, 2, Some(34.0)));
    assert_eq!(count(1, &[900, 950], 1, false), (6, 2, Some(34.0)));
    assert_eq!(count(2, &[1_000, 1_020], 0, false), (8, 3, Some(34.0)));
    assert_eq!(
        count(10, &[1_020, 9_000, 9_010], 0, true),
        (10, 4, Some(34.0))
    );
}

#[test]
fn an_hour_is_kept_and_no_more() {
    let hour = HourKept::default();
    for second in (10..=4_000).step_by(10) {
        let ends_at_ns = BEGAN_NS + second * SECOND;
        let the_second = Second::default().with_a_wire("L1", 1, second, None);
        let the_second = if second <= 100 {
            the_second.with_a_node(1, Some(runs_of(ends_at_ns, &[1])))
        } else {
            the_second.with_a_node(2, Some(runs_of(ends_at_ns, &[1])))
        };
        hour.count(ends_at_ns, &the_second);
    }
    let now_ns = BEGAN_NS + 4_000 * SECOND;
    let read = hour.read(now_ns, &[node(1), node(2)], &["L1"]);
    assert_eq!(read.points.ended_at_us.len(), 360);
    assert_eq!(read.points.ended_at_us[0], 5_410_000_000);
    assert_eq!(read.nodes.len(), 1, "a node gone for an hour is let go of");
    assert_eq!(read.nodes[0].runs, [Some(1); 360]);
    assert_eq!(read.wires[0].sent.len(), 360);

    // Closed in the middle of a point.
    hour.count(
        now_ns + SECOND,
        &Second::default().with_a_wire("L1", 1, 4_001, None),
    );
    let read = hour.read(now_ns + 3_610 * SECOND, &[node(2)], &["L1"]);
    assert_eq!(read.points, PointsOfThePastHourOnTheWire::default());
    let kept = hour.past_hour.kept.lock();
    assert!(kept.nodes.is_empty() && kept.wires.is_empty());
}

/// Of a project with three wires for every two nodes.
#[test]
fn an_hour_of_50_nodes_takes_about_two_megabytes_and_one_of_500_about_22() {
    let hour = HourKept::default();
    for point in 1..=361 {
        let ends_at_ns = BEGAN_NS + point * NANOSECONDS_OF_A_POINT;
        hour.count(
            ends_at_ns,
            &Second::default()
                .with_a_node(1, Some(runs_of(ends_at_ns, &[1])))
                .with_a_wire("L1", 1, point, Some(1.0)),
        );
    }
    let kept = hour.past_hour.kept.lock();
    let of_the_node = size_of::<NodeOverThePastHour>()
        + size_of::<NodeInThePointUnderWay>()
        + kept.nodes[&node(1)].points.0.capacity() * size_of::<(u32, NodeInOnePoint)>();
    let of_the_wire = size_of::<WireOverThePastHour>()
        + size_of::<WireInThePointUnderWay>()
        + kept
            .wires
            .values()
            .next()
            .expect("the wire")
            .points
            .0
            .capacity()
            * size_of::<(u32, WireInOnePoint)>();
    let megabytes_of =
        |nodes: usize| (nodes * of_the_node + nodes * 3 / 2 * of_the_wire) as f64 / 1_000_000.0;
    let (of_50, of_500) = (megabytes_of(50), megabytes_of(500));
    assert!((1.0..2.6).contains(&of_50), "{of_50} MB");
    assert!((10.0..26.0).contains(&of_500), "{of_500} MB");
}
