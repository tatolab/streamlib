// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfAMeasuredWireOnTheWire, HowAMeasuredNodeRunsOnTheWire, MeasuredWireOnTheWire,
    NameANodeGaveOnTheWire, ProjectClockSpec, WireCountsOfOneSecondOnTheWire,
};

use streamlib_ipc_types::{ContentReadAtOneMoment, ContentReadOnOneLink};

use super::wires_of_one_second::{WiresListed, ages_when_read_ms};
use super::*;
use crate::core::context::{GpuTimeOfAPass, PassListGpuTimes};
use crate::core::execution::ProcessExecution;
use crate::core::graph::{
    GraphNodeWithComponents, NodeLossCounts, NodeMetrics, NodeRunId,
    NodeTimingsReportedInThisProcess,
};
use crate::core::performance_recording::MeasuredNodeRun;
use crate::core::performance_recording::tests::KeepsNothing;
use crate::core::test_support::{add_mock_input_only, add_mock_output_only};
use crate::iceoryx2::{
    HelperPlacedNodeLossCounts, a_loss_count_board_and_its_helpers_writer_for_this_test_process,
};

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
        carries: None,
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

fn measured_by(graph: &mut Graph, node: &NodeRunId, metrics: NodeMetrics) {
    let node = graph.traversal_mut().v(node).first_mut();
    node.expect("the node is held").insert(metrics);
}

/// Has `node` run in this process as `execution`; what its runs are counted on.
fn run_in_this_process(
    graph: &mut Graph,
    node: &NodeRunId,
    execution: ProcessExecution,
) -> Arc<NodeTimingsReportedInThisProcess> {
    let timings = Arc::<NodeTimingsReportedInThisProcess>::default();
    let metrics = NodeMetrics {
        execution: Some(execution),
        timings_reported_in_this_process: Some(Arc::clone(&timings)),
        ..NodeMetrics::default()
    };
    measured_by(graph, node, metrics);
    timings
}

/// Fail-without-fix: send zeros for a node that paces itself, and a camera reads as one that did
/// nothing; send a mean, and one slow run in sixty is half a millisecond.
#[test]
fn a_node_is_measured_by_its_runs_and_one_with_none_of_its_own_is_said_to_have_none() {
    let mut graph = Graph::new();
    let camera: NodeRunId = add_mock_output_only(&mut graph).into();
    let blur: NodeRunId = add_mock_input_only(&mut graph).into();
    let not_started: NodeRunId = add_mock_input_only(&mut graph).into();
    run_in_this_process(&mut graph, &camera, ProcessExecution::Manual);
    let timings = run_in_this_process(&mut graph, &blur, ProcessExecution::Reactive);
    for run in 0..60 {
        let elapsed_us = if run == 30 { 24_000 } else { 100 };
        timings.count_a_run(&MeasuredNodeRun::that_ended_at(
            5 * SECOND + run * 16_000_000,
            elapsed_us * 1_000,
        ));
    }

    let nodes = NodesOfOneSecond::read_off(&graph, 6 * SECOND + 40_000_000);

    let of = |node: &NodeRunId| {
        let held = graph.traversal().v(node).first();
        let node_uuid = held.expect("the node is held").node_uuid.to_string();
        nodes
            .listed
            .0
            .iter()
            .position(|listed| listed.node_id == node_uuid)
            .map(|place| (nodes.listed.0[place].runs, place))
            .expect("each node is listed")
    };
    let (how_the_blur_runs, blur) = of(&blur);
    assert_eq!(
        how_the_blur_runs,
        HowAMeasuredNodeRunsOnTheWire::OnEachTickOrMessage
    );
    assert_eq!(nodes.did.runs[blur], Some(60));
    assert_eq!(nodes.did.longest_ms[blur], Some(24.0));
    let median = nodes.did.median_ms[blur].unwrap();
    assert!((0.094..=0.106).contains(&median), "{median} ms");
    assert_eq!(nodes.did.ticks_skipped[blur], Some(60));
    assert_eq!(nodes.did.graphics_ms[blur], None);
    for (node, how_it_runs) in [
        (&camera, HowAMeasuredNodeRunsOnTheWire::OnItsOwn),
        (&not_started, HowAMeasuredNodeRunsOnTheWire::NotStarted),
    ] {
        let (runs, place) = of(node);
        assert_eq!(runs, how_it_runs);
        assert_eq!(nodes.did.runs[place], None);
        assert_eq!(nodes.did.longest_ms[place], None);
        assert_eq!(nodes.did.ticks_skipped[place], None);
    }
}

/// Fail-without-fix: read the runs of the process the graph is in alone, and no Python node, each
/// in a process of its own, has any.
#[test]
fn a_node_in_a_process_of_its_own_is_measured_by_the_runs_its_helper_counts() {
    let mut graph = Graph::new();
    let node: NodeRunId = add_mock_input_only(&mut graph).into();
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let helper_placed = HelperPlacedNodeLossCounts::default();
    helper_placed.hold_the_board_of_this_spawn(board);
    measured_by(
        &mut graph,
        &node,
        NodeMetrics {
            loss_counts: NodeLossCounts::CountedInItsHelperProcess(Arc::new(helper_placed)),
            execution: Some(ProcessExecution::Reactive),
            ..NodeMetrics::default()
        },
    );
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::default());
    writer.record_a_run_of_its_node(&project_clock, false, || ());
    writer.record_a_run_of_its_node(&project_clock, true, || ());
    let ran_by_ns = crate::core::media_clock::MediaClock::now().as_nanos() as u64;

    let runs: u64 = [ran_by_ns, ran_by_ns + SECOND]
        .iter()
        .filter_map(|measured_at_ns| {
            NodesOfOneSecond::read_off(&graph, *measured_at_ns).did.runs[0]
        })
        .sum();
    assert_eq!(runs, 2, "whether or not the project is recorded");
}

/// Fail-without-fix: leave the list as it was when a node times a step for the first time, and the
/// columns after it are those of other steps; let go of a value with its second, and a node that
/// reports one as it changes shows none.
#[test]
fn each_step_a_node_times_and_its_last_values_are_sent_in_the_order_of_their_list() {
    let mut graph = Graph::new();
    let node: NodeRunId = add_mock_input_only(&mut graph).into();
    let timings = run_in_this_process(&mut graph, &node, ProcessExecution::Reactive);
    let node_id = graph.traversal().v(&node).first().unwrap().node_uuid;
    let marks = &timings.blocks_and_values;
    let spend = |name: &str, ms: f64, at_ns: u64| {
        marks
            .add_a_time_the_node_reports(name, ms, at_ns, &KeepsNothing)
            .unwrap();
    };
    let clock = ProjectClock::starting_now(ProjectClockSpec::default());
    let live = LivePerformanceOfOneProject::default();
    let keep = |second: u64| {
        let measured_at_ns = second * SECOND + 40_000_000;
        live.keep(
            measured_at_ns,
            MeasuredOfOneSecond {
                steps_and_values: StepsAndValuesOfOneSecond::read_off(&graph, measured_at_ns),
                ..MeasuredOfOneSecond::default()
            },
        );
    };

    marks.report_a_value("people", 3.0, &clock, &KeepsNothing, false);
    for (ms, at_ms) in [(2.0, 0), (2.0, 300), (8.0, 700)] {
        spend("run the model", ms, 5 * SECOND + at_ms * 1_000_000);
    }
    keep(6);
    spend("read the badge", 1.5, 6 * SECOND);
    keep(7);

    let tag = LoadedProjectTag::next_in_this_process().unwrap();
    let (measured, _) = sent_since(&live, None, tag).unwrap();
    let names = |of: &[NameANodeGaveOnTheWire]| -> Vec<String> {
        assert!(of.iter().all(|name| name.node_id == node_id.to_string()));
        of.iter().map(|name| name.name.clone()).collect()
    };
    let [first, second] = &measured.step_and_value_lists[..] else {
        panic!("a step was added once: {measured:?}");
    };
    assert_eq!(names(&first.steps), ["run the model"]);
    assert_eq!(names(&second.steps), ["run the model", "read the badge"]);
    assert_eq!(names(&second.values), ["people"]);
    let [sixth, seventh] = [0, 1].map(|second| &measured.seconds[second].steps_and_values);
    assert_eq!((sixth.step_and_value_list, sixth.times[0]), (1, 3));
    assert_eq!((sixth.longest_ms[0], sixth.total_ms[0]), (Some(8.0), 12.0));
    assert_eq!(sixth.own_ms, sixth.total_ms);
    let median_ms = sixth.median_ms[0].unwrap();
    assert!((1.88..=2.12).contains(&median_ms), "{median_ms}");
    assert_eq!(
        (seventh.step_and_value_list, &seventh.times[..]),
        (2, &[0, 1][..])
    );
    assert_eq!(seventh.median_ms[0], None);
    assert_eq!(
        (&sixth.last_value[..], &seventh.last_value[..]),
        (&[3.0][..], &[3.0][..])
    );
}

/// Mental-revert: leave the passes to `graph`, and a client that shows them reads the whole graph
/// again each second.
#[test]
fn each_graphics_pass_of_a_node_is_sent_with_its_time() {
    let mut graph = Graph::new();
    let node: NodeRunId = add_mock_input_only(&mut graph).into();
    let metrics = NodeMetrics::default();
    let of_a_pass = |place, name: &str, ms| GpuTimeOfAPass {
        place,
        name: name.to_owned(),
        time: Duration::from_millis(ms),
    };
    metrics.graphics_time.note_a_completed_list(
        None,
        &PassListGpuTimes {
            gpu_time_of_each_pass: Some(vec![of_a_pass(0, "shadow", 2), of_a_pass(1, "color", 5)]),
            gpu_execution: Some(Duration::from_millis(7)),
        },
    );
    measured_by(&mut graph, &node, metrics);

    let measured_at_ns = MediaClock::now().as_nanos() as u64;
    let read = StepsAndValuesOfOneSecond::read_off(&graph, measured_at_ns);

    let names: Vec<_> = read
        .listed
        .graphics_passes
        .iter()
        .map(|pass| &pass.name[..])
        .collect();
    assert_eq!(names, ["shadow", "color"]);
    assert_eq!(read.came_to.graphics_pass_average_ms, [2.0, 5.0]);
    let ten_seconds_on = StepsAndValuesOfOneSecond::read_off(&graph, measured_at_ns + 11 * SECOND);
    assert!(ten_seconds_on.listed.graphics_passes.is_empty());
}

/// Mental-revert: send the total, and a second in which no tick was skipped reads as one that
/// skipped all there ever were.
#[test]
fn the_ticks_skipped_for_the_graphics_card_are_those_of_the_second() {
    let tag = LoadedProjectTag::next_in_this_process().unwrap();
    let live = LivePerformanceOfOneProject::default();
    for (second, skipped_so_far) in [(1, 0), (2, 7), (3, 7)] {
        live.keep(
            second * SECOND,
            MeasuredOfOneSecond {
                ticks_skipped_for_the_graphics_card_so_far: skipped_so_far,
                ..MeasuredOfOneSecond::default()
            },
        );
    }
    let (measured, _) = sent_since(&live, None, tag).unwrap();
    let skipped: Vec<u64> = measured
        .seconds
        .iter()
        .map(|second| second.ticks_skipped_for_the_graphics_card)
        .collect();
    assert_eq!(skipped, [0, 7, 0]);
}
