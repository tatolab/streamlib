// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::baseline::tests::measured;
use crate::stress_benchmark::records::frame_program_ticks::{
    FRAME_PROGRAM_TICK_OP, VersionOfAnImport,
};
use crate::stress_benchmark::results::{MeasuredOn, StressBenchmarkResults, StressProjectOutcome};

const MS: u64 = 1_000_000;
const BEAT_INTERVAL_MS: f64 = 1000.0 / 60.0;
const TICKS: i64 = 40;
const TICKS_OF_EACH_MASK: i64 = 4;
const RENDER: &str = "scene render";
const COMPOSITOR: &str = "compositor";
const SOURCE: &str = "test pattern";
const MASK: &str = "mask";
const THE_MASK_S_IMPORT: u64 = 2;

/// What a test does to the trace of a run that holds.
type ChangeToTheTrace = fn(&mut FrameProgramTickRecords);

const SUBMISSIONS: &str = "at most 2 queue submissions a tick";
const HELD: &str = "no tick held";
const CLAIMED_ONCE: &str = "each of the slower node's frames claimed once";

fn tick_ns(beat_tick: i64) -> u64 {
    u64::try_from(beat_tick).unwrap() * 16 * MS
}

fn window() -> MeasuredWindow {
    MeasuredWindow::new(tick_ns(1), tick_ns(TICKS)).unwrap()
}

fn answered(node: &str, beat_tick: i64) -> FrameProgramTickAnsweredRecord {
    FrameProgramTickAnsweredRecord {
        node: node.to_owned(),
        host_ns: tick_ns(beat_tick),
        program_id: 1,
        beat_tick: Some(beat_tick),
        answered_after_us: 900,
        outcome: "Submitted".to_owned(),
        imported_versions_claimed: vec![its_own_input(node, beat_tick)],
        // The picture before it on the beat is written by the submission the tick is in.
        imported_versions_still_written: vec![its_own_input(node, beat_tick)],
    }
}

fn its_own_input(node: &str, beat_tick: i64) -> VersionOfAnImport {
    VersionOfAnImport {
        import: 0,
        surface_id: format!("{node}'s own input#{beat_tick}"),
    }
}

fn mask_read_on(beat_tick: i64) -> VersionOfAnImport {
    VersionOfAnImport {
        import: THE_MASK_S_IMPORT,
        surface_id: format!("mask#{}", beat_tick / TICKS_OF_EACH_MASK),
    }
}

/// A submission on `beat_tick`, `after_ms` past its answers, of the work of `carries`.
fn submission(
    beat_tick: i64,
    after_ms: u64,
    carries: &[(&str, Option<i64>)],
) -> QueueSubmissionRecord {
    QueueSubmissionRecord {
        host_ns: tick_ns(beat_tick) + after_ms * MS,
        number: 0,
        carries: carries
            .iter()
            .map(|(node, beat_tick)| ((*node).to_owned(), *beat_tick))
            .collect(),
    }
}

/// A run each tick of which is answered, then goes to the queue in one shared submission; a test
/// pattern submits on every other tick, and on one tick of four between those a mask the
/// compositor reads for four ticks and claims on the first of them.
fn trace_of_a_run_that_holds() -> FrameProgramTickRecords {
    let mut records = FrameProgramTickRecords {
        started: [RENDER, COMPOSITOR, SOURCE, MASK]
            .map(|node| HelperProcessStartedRecord {
                node: node.to_owned(),
                host_ns: 0,
                node_type: node.to_owned(),
            })
            .to_vec(),
        ..FrameProgramTickRecords::default()
    };
    for beat_tick in 0..TICKS {
        records.answered.push(answered(RENDER, beat_tick));
        let mut composited = answered(COMPOSITOR, beat_tick);
        if beat_tick % TICKS_OF_EACH_MASK == 0 {
            composited
                .imported_versions_claimed
                .push(mask_read_on(beat_tick));
        }
        records.answered.push(composited);
        let on_the_tick = Some(beat_tick);
        let shared = [(RENDER, on_the_tick), (COMPOSITOR, on_the_tick)];
        records.submissions.push(submission(beat_tick, 2, &shared));
        if beat_tick % 2 == 0 {
            records
                .submissions
                .push(submission(beat_tick, 5, &[(SOURCE, None)]));
        } else if beat_tick % TICKS_OF_EACH_MASK == 3 {
            records
                .submissions
                .push(submission(beat_tick, 5, &[(MASK, None)]));
        }
    }
    number_in_order(&mut records);
    records
}

/// Number the submissions in the order they were made in, as the device does.
fn number_in_order(records: &mut FrameProgramTickRecords) {
    records
        .submissions
        .sort_by_key(|submission| submission.host_ns);
    for (submission, number) in records.submissions.iter_mut().zip(1..) {
        submission.number = number;
    }
}

/// [`trace_of_a_run_that_holds`] with `more` submitted too. On tick 3 the mask submits as well.
fn trace_with(more: &[QueueSubmissionRecord]) -> FrameProgramTickRecords {
    let mut records = trace_of_a_run_that_holds();
    records.submissions.extend_from_slice(more);
    number_in_order(&mut records);
    records
}

/// The types of the nodes the made-up run's stress project names off the beat.
fn off_the_beat() -> Vec<String> {
    [SOURCE, MASK].map(str::to_owned).to_vec()
}

/// A wait of `node` for `op`, `after_ms` past the answers of `beat_tick`.
fn wait(node: &str, op: &str, beat_tick: i64, after_ms: u64, waited_ms: f64) -> HostWaitRecord {
    HostWaitRecord {
        node: node.to_owned(),
        host_ns: tick_ns(beat_tick) + after_ms * MS,
        op: op.to_owned(),
        waited_ms,
    }
}

fn tick_of<'records>(
    records: &'records mut FrameProgramTickRecords,
    node: &str,
    beat_tick: i64,
) -> &'records mut FrameProgramTickAnsweredRecord {
    records
        .answered
        .iter_mut()
        .find(|answer| answer.node == node && answer.beat_tick == Some(beat_tick))
        .unwrap()
}

fn read(records: &FrameProgramTickRecords) -> TicksOfTheBeatReading {
    TicksOfTheBeatReading::of(records, &off_the_beat(), &window(), BEAT_INTERVAL_MS).unwrap()
}

fn not_held_in(reading: &TicksOfTheBeatReading) -> Vec<String> {
    reading
        .claims()
        .into_iter()
        .filter(|claim| !claim.holds)
        .map(|claim| claim.claim)
        .collect()
}

#[track_caller]
fn assert_refused_naming(records: &FrameProgramTickRecords, named: &[&str]) {
    let refusal = TicksOfTheBeatReading::of(records, &off_the_beat(), &window(), BEAT_INTERVAL_MS)
        .unwrap_err()
        .to_string();
    for named in named {
        assert!(refusal.contains(named), "{refusal}");
    }
}

#[test]
fn a_run_of_one_shared_submission_a_tick_over_a_mask_claimed_once_holds_every_claim() {
    let reading = read(&trace_of_a_run_that_holds());

    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    assert_eq!((reading.first_tick, reading.last_tick), (1, TICKS - 1));
    assert_eq!(
        reading.slower_imports,
        [SlowerImport {
            reader: COMPOSITOR.to_owned(),
            program_id: 1,
            import: THE_MASK_S_IMPORT,
        }]
    );
    assert_eq!(
        reading.queue_submissions.ticks_by_queue_submissions,
        BTreeMap::from([(1, 39)])
    );
    assert_eq!(reading.claims_on_each_version.versions, 9);
    assert_eq!(reading.claims_on_each_version.claims, 9);
    let tick_3 = &reading.ticks[2];
    assert_eq!(tick_3.beat_tick, 3);
    assert_eq!(tick_3.queue_submissions_naming_the_tick, 1);
    assert_eq!(
        tick_3.queue_submissions_off_the_beat,
        BTreeMap::from([(MASK.to_owned(), 1)])
    );
    // A heading, and a line for each tick.
    assert_eq!(reading.table().lines().count(), 40);
}

#[test]
fn a_mask_s_tick_of_three_submissions_two_of_them_the_beat_s_holds_and_names_the_third() {
    let reading = read(&trace_with(&[submission(3, 3, &[(COMPOSITOR, Some(3))])]));

    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    assert_eq!(reading.queue_submissions.worst_tick.beat_tick, 3);
    assert_eq!(reading.queue_submissions.worst_tick.queue_submissions(), 2);
    let [submissions, ..] = reading.claims();
    for said in [
        "but for those of the types named off the beat (test pattern, mask)",
        "tick 3, took 2: 2 naming it",
        "off the beat: mask 1",
    ] {
        assert!(submissions.line.contains(said), "{}", submissions.line);
    }
}

#[test]
fn a_third_submission_naming_the_tick_fails_the_claim_on_it() {
    let second = submission(3, 3, &[(COMPOSITOR, Some(3))]);
    for third in [
        submission(3, 4, &[(RENDER, Some(3))]),
        // Submitted late, among the next tick's: still its own tick's.
        submission(4, 3, &[(RENDER, Some(3))]),
    ] {
        let reading = read(&trace_with(&[second.clone(), third]));

        assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
        assert_eq!(reading.queue_submissions.ticks_past_the_most, [3]);
        let worst = &reading.queue_submissions.worst_tick;
        assert_eq!(worst.queue_submissions_naming_the_tick, 3);
    }
}

#[test]
fn a_third_submission_naming_no_tick_fails_the_claim_and_is_named_by_its_node() {
    let second = submission(3, 3, &[(COMPOSITOR, Some(3))]);
    for third in [
        // Asked for after the node answered tick 3, and before.
        submission(3, 4, &[(COMPOSITOR, None)]),
        submission(2, 10, &[(COMPOSITOR, None)]),
        // Shared with a node off the beat, it is still the beat's.
        submission(3, 4, &[(MASK, None), (COMPOSITOR, None)]),
    ] {
        let reading = read(&trace_with(&[second.clone(), third]));

        assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
        assert_eq!(reading.queue_submissions.ticks_past_the_most, [3]);
        let [submissions, ..] = reading.claims();
        let said = "took 3: 2 naming it, and naming no tick, so counted against every tick each \
                    can belong to: compositor 1;";
        assert!(submissions.line.contains(said), "{}", submissions.line);
    }
}

#[test]
fn a_submission_naming_no_tick_counts_against_the_ticks_on_both_sides_of_it() {
    // One of a node that answers no tick, and one of nobody.
    for (carries, counted_under) in [(vec![("grade", None)], "grade"), (Vec::new(), "unnamed")] {
        let mut submitted = [3, 4]
            .map(|tick| submission(tick, 3, &[(COMPOSITOR, Some(tick))]))
            .to_vec();
        submitted.push(submission(3, 4, &carries));

        let reading = read(&trace_with(&submitted));

        assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
        assert_eq!(reading.queue_submissions.ticks_past_the_most, [3, 4]);
        let worst = &reading.queue_submissions.worst_tick;
        assert_eq!(
            worst.queue_submissions_naming_no_tick,
            BTreeMap::from([(counted_under.to_owned(), 1)])
        );
    }
}

#[test]
fn numbers_missing_between_two_lines_are_submissions_of_the_ticks_around_them() {
    let mut records = trace_of_a_run_that_holds();
    for submission in &mut records.submissions {
        if submission.host_ns > tick_ns(4) + 2 * MS {
            submission.number += 2;
        }
    }

    let reading = read(&records);

    assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
    assert_eq!(reading.queue_submissions.ticks_past_the_most, [4, 5]);
    let worst = &reading.queue_submissions.worst_tick;
    assert_eq!(
        worst.queue_submissions_naming_no_tick,
        BTreeMap::from([("missing from the log".to_owned(), 2)])
    );
}

#[test]
fn a_shared_submission_off_the_beat_names_every_node_of_it() {
    let reading = read(&trace_with(&[submission(
        5,
        6,
        &[(MASK, None), (SOURCE, None)],
    )]));

    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    let tick_5 = &reading.ticks[4];
    assert_eq!(
        tick_5.queue_submissions_off_the_beat,
        BTreeMap::from([("mask and test pattern".to_owned(), 1)])
    );
}

#[test]
fn a_tick_is_held_by_a_wait_a_late_answer_an_unfinished_mask_or_not_running() {
    // Neither tick is the first to read its mask.
    let holding: [(&str, ChangeToTheTrace); 5] = [
        ("blocked", |records| {
            let blocked = wait(COMPOSITOR, FRAME_PROGRAM_TICK_OP, 9, 1, 3.0);
            records.waits.push(blocked);
        }),
        // Made before the compositor answers tick 9.
        ("blocked in a request of its own", |records| {
            let blocked = wait(COMPOSITOR, "draw_batch", 8, 10, 3.0);
            records.waits.push(blocked);
        }),
        ("late", |records| {
            tick_of(records, COMPOSITOR, 9).answered_after_us = 20_000;
        }),
        ("unfinished", |records| {
            tick_of(records, COMPOSITOR, 9)
                .imported_versions_still_written
                .push(mask_read_on(9));
        }),
        ("dropped", |records| {
            tick_of(records, COMPOSITOR, 9).outcome = "DroppedAtTheFramesInFlightBudget".to_owned();
        }),
    ];
    for (how, hold) in holding {
        let mut records = trace_of_a_run_that_holds();
        hold(&mut records);

        let reading = read(&records);

        assert_eq!(not_held_in(&reading), [HELD], "{how}");
        assert_eq!(reading.held.ticks_held, [9], "{how}");
        assert_eq!(reading.held.worst_tick.beat_tick, 9, "{how}");
    }
}

/// A pattern at 33 ms hands on a little more than one frame for every two ticks.
#[test]
fn a_frame_still_written_by_a_node_at_just_over_half_the_beat_holds_its_tick() {
    let mut records = trace_of_a_run_that_holds();
    let pattern_on = |beat_tick: i64| VersionOfAnImport {
        import: 1,
        surface_id: format!("pattern#{beat_tick}"),
    };
    for beat_tick in (0..TICKS).filter(|tick| tick % 2 == 0 || *tick == 21) {
        tick_of(&mut records, COMPOSITOR, beat_tick)
            .imported_versions_claimed
            .push(pattern_on(beat_tick));
    }
    tick_of(&mut records, COMPOSITOR, 21)
        .imported_versions_still_written
        .push(pattern_on(21));

    let reading = read(&records);

    assert_eq!(reading.slower_imports.len(), 2);
    assert_eq!(not_held_in(&reading), [HELD]);
    assert_eq!(reading.held.ticks_held, [21]);
}

#[test]
fn the_worst_tick_held_is_the_slowest_answered_of_those_held() {
    let mut records = trace_of_a_run_that_holds();
    for (beat_tick, waited_ms, answered_after_us) in [(8, 9.0, 10_000), (12, 1.0, 12_000)] {
        let blocked = wait(COMPOSITOR, FRAME_PROGRAM_TICK_OP, beat_tick, 1, waited_ms);
        records.waits.push(blocked);
        tick_of(&mut records, COMPOSITOR, beat_tick).answered_after_us = answered_after_us;
    }
    // Slower than either, and not held.
    tick_of(&mut records, COMPOSITOR, 16).answered_after_us = 15_000;

    let held = read(&records).held;

    assert_eq!(held.ticks_held, [8, 12]);
    assert_eq!(held.worst_tick.beat_tick, 12);
}

#[test]
fn a_wait_on_what_is_already_signaled_or_of_a_node_off_the_beat_holds_no_tick() {
    let mut records = trace_of_a_run_that_holds();
    records.waits = vec![
        wait(COMPOSITOR, FRAME_PROGRAM_TICK_OP, 9, 1, 0.0003),
        wait(MASK, "run_compute_kernel", 9, 1, 5.0),
    ];

    let reading = read(&records);

    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    assert_eq!(reading.ticks[8].longest_wait_on_the_gpu_ms, 0.0003);
}

#[test]
fn a_mask_claimed_again_by_a_later_tick_or_another_node_fails_the_claim_by_its_version() {
    for (node, beat_tick) in [(COMPOSITOR, 22), (RENDER, 20)] {
        let mut records = trace_of_a_run_that_holds();
        tick_of(&mut records, node, beat_tick)
            .imported_versions_claimed
            .push(VersionOfAnImport {
                import: 5,
                ..mask_read_on(beat_tick)
            });

        let reading = read(&records);

        assert_eq!(not_held_in(&reading), [CLAIMED_ONCE]);
        let claims = &reading.claims_on_each_version;
        assert_eq!(claims.versions_claimed_again, ["mask#5"]);
        assert_eq!(claims.claims_on_the_worst_version, 2);
        assert_eq!(claims.worst_tick, beat_tick);
    }
}

#[test]
fn a_trace_that_lacks_a_tick_or_its_submission_is_refused_by_the_node_and_the_tick() {
    let mut records = trace_of_a_run_that_holds();
    records
        .answered
        .retain(|answer| answer.node != RENDER || answer.beat_tick != Some(17));
    assert_refused_naming(&records, &["lacks tick 17", RENDER]);

    let is_shared_on_18 = |submission: &QueueSubmissionRecord| {
        submission
            .carries
            .contains(&(COMPOSITOR.to_owned(), Some(18)))
    };
    let mut records = trace_of_a_run_that_holds();
    records
        .submissions
        .retain(|submission| !is_shared_on_18(submission));
    assert_refused_naming(&records, &["queue submission of tick 18", COMPOSITOR]);

    // With no number missing around it, the tick is shown to have submitted nothing.
    number_in_order(&mut records);
    let reading = read(&records);
    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    assert_eq!(reading.ticks[17].queue_submissions(), 0);
    let [submissions, ..] = reading.claims();
    let said = "ran and submitted nothing";
    assert!(submissions.line.contains(said), "{}", submissions.line);

    records.submissions.clear();
    assert_refused_naming(&records, &["queue submission of tick 1"]);
}

#[test]
fn a_slower_node_that_stops_is_refused_by_its_import_and_the_tick() {
    for (stopped_on, since) in [(20..TICKS, "tick 16"), (12..28, "tick 8")] {
        let mut records = trace_of_a_run_that_holds();
        for answer in &mut records.answered {
            if stopped_on.contains(&answer.beat_tick.unwrap()) {
                answer
                    .imported_versions_claimed
                    .retain(|claimed| claimed.import != THE_MASK_S_IMPORT);
            }
        }
        assert_refused_naming(&records, &["import 2", COMPOSITOR, since, "every 4"]);
    }
}

#[test]
fn ticks_that_stop_before_the_window_does_are_refused() {
    let mut records = trace_of_a_run_that_holds();
    records
        .answered
        .retain(|answer| answer.node != COMPOSITOR || answer.beat_tick < Some(30));
    assert_refused_naming(&records, &["lacks tick 30", COMPOSITOR]);

    records
        .answered
        .retain(|answer| answer.beat_tick < Some(30));
    assert_refused_naming(&records, &["window ends"]);

    let mut records = trace_of_a_run_that_holds();
    records
        .answered
        .retain(|answer| answer.beat_tick > Some(10));
    assert_refused_naming(&records, &["window begins"]);
}

#[test]
fn a_node_answered_off_the_beat_or_a_log_that_dropped_records_is_refused() {
    let mut records = trace_of_a_run_that_holds();
    tick_of(&mut records, RENDER, 14).beat_tick = None;
    assert_refused_naming(&records, &["no tick of the beat", RENDER]);

    let mut records = trace_of_a_run_that_holds();
    records.dropped.push(LogRecordsDroppedRecord {
        host_ns: tick_ns(5),
        dropped: 12,
    });
    assert_refused_naming(&records, &["dropped 12"]);
}

#[test]
fn a_type_named_off_the_beat_that_is_on_it_or_not_in_the_run_is_refused() {
    let records = trace_of_a_run_that_holds();
    for (named, saying) in [(RENDER, "answered tick 0"), ("depth", "has no node")] {
        let refusal =
            TicksOfTheBeatReading::of(&records, &[named.to_owned()], &window(), BEAT_INTERVAL_MS)
                .unwrap_err()
                .to_string();
        assert!(refusal.contains(named), "{refusal}");
        assert!(refusal.contains(saying), "{refusal}");
    }
}

#[test]
fn a_node_is_named_by_its_type_and_by_its_run_id_too_where_the_run_has_another_of_it() {
    let mut records = FrameProgramTickRecords {
        started: [("P1", RENDER), ("P2", RENDER), ("P3", MASK)]
            .map(|(node, node_type)| HelperProcessStartedRecord {
                node: node.to_owned(),
                host_ns: 0,
                node_type: node_type.to_owned(),
            })
            .to_vec(),
        answered: vec![answered("P1", 1)],
        submissions: vec![submission(
            1,
            2,
            &[("P2", Some(1)), ("P3", None), ("P4", None)],
        )],
        waits: vec![wait("P3", "draw_batch", 1, 1, 1.0)],
        ..FrameProgramTickRecords::default()
    };

    records.name_each_node_by_its_type();

    assert_eq!(records.answered[0].node, "scene render (P1)");
    let carried = records.submissions[0].carries.iter();
    assert_eq!(
        Vec::from_iter(carried.map(|(node, _)| node.as_str())),
        ["scene render (P2)", MASK, "P4"]
    );
    assert_eq!(records.waits[0].node, MASK);
    assert_eq!(
        records.nodes_off_the_beat(&off_the_beat()[1..]).unwrap(),
        std::collections::BTreeSet::from([MASK])
    );
}

#[test]
fn a_trace_with_no_tick_answered_or_no_slower_node_is_refused() {
    let mut records = trace_of_a_run_that_holds();
    for answer in &mut records.answered {
        answer
            .imported_versions_claimed
            .retain(|claimed| claimed.import != THE_MASK_S_IMPORT);
    }
    assert_refused_naming(&records, &["no slower node"]);

    records.answered.clear();
    assert_refused_naming(&records, &["a frame program's tick is answered"]);
}

#[test]
fn the_results_name_each_run_a_claim_does_not_hold_in() {
    let measured_from = |records: &FrameProgramTickRecords| {
        let mut measurement = measured(Vec::new(), false);
        measurement.ticks_of_the_beat = Some(Box::new(read(records)));
        StressProjectOutcome::Measured(measurement)
    };
    let holding = trace_of_a_run_that_holds();
    let failing = trace_with(&[
        submission(3, 3, &[(COMPOSITOR, Some(3))]),
        submission(3, 4, &[(COMPOSITOR, Some(3))]),
    ]);
    let mut results = StressBenchmarkResults::new(MeasuredOn::default());
    results
        .stress_projects
        .insert("composited".to_owned(), measured_from(&holding));
    results.more_runs.insert(
        "composited".to_owned(),
        vec![measured_from(&failing), measured_from(&holding)],
    );

    assert_eq!(
        results.claims_that_do_not_hold(),
        [format!("composited, run 2: {SUBMISSIONS}")]
    );
    let summary = results.markdown_summary(&[]);
    for shown in [
        "- composited, run 1, at most 2 queue submissions a tick: holds.",
        "- composited, run 2, at most 2 queue submissions a tick: DOES NOT HOLD.",
        "tick 3, took 3: 3 naming it",
    ] {
        assert!(summary.contains(shown), "{summary}");
    }
    assert!(!summary.contains("run 2, no tick held"), "{summary}");
    assert!(!summary.contains("run 3"), "{summary}");
}
