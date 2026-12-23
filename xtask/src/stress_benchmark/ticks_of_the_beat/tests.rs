// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::baseline::tests::measured;
use crate::stress_benchmark::records::frame_program_ticks::VersionOfAnImport;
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
        node_run_id: node.to_owned(),
        host_ns: tick_ns(beat_tick),
        program_id: 1,
        beat_tick: Some(beat_tick),
        answered_after_us: 900,
        queue_submissions_of_the_device: 0,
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
    let mut records = FrameProgramTickRecords::default();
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
    count_every_line(&mut records);
    records
}

/// Have the device's count at each answer be the submissions the log has a line of by then.
fn count_every_line(records: &mut FrameProgramTickRecords) {
    records
        .submissions
        .sort_by_key(|submission| submission.host_ns);
    for answer in &mut records.answered {
        let made_by_then = records
            .submissions
            .iter()
            .filter(|submission| submission.host_ns <= answer.host_ns);
        answer.queue_submissions_of_the_device = made_by_then.count() as u64;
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
        .find(|answer| answer.node_run_id == node && answer.beat_tick == Some(beat_tick))
        .unwrap()
}

fn read(records: &FrameProgramTickRecords) -> TicksOfTheBeatReading {
    TicksOfTheBeatReading::of(records, &window(), BEAT_INTERVAL_MS).unwrap()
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
    let refusal = TicksOfTheBeatReading::of(records, &window(), BEAT_INTERVAL_MS)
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
    assert_eq!(reading.queue_submissions.in_no_line, 0);
    assert_eq!(reading.claims_on_each_version.versions, 9);
    assert_eq!(reading.claims_on_each_version.claims, 9);
    let tick_3 = &reading.ticks[2];
    assert_eq!(tick_3.beat_tick, 3);
    assert_eq!(tick_3.queue_submissions_on_the_beat, 1);
    assert_eq!(
        tick_3.queue_submissions_off_the_beat,
        BTreeMap::from([(MASK.to_owned(), 1)])
    );
    // A heading, and a line for each tick.
    assert_eq!(reading.table().lines().count(), 40);
}

/// Tick 3, on which the mask submits too, with `more` on top of its shared submission.
fn trace_with_more_on_the_mask_s_tick(more: &[QueueSubmissionRecord]) -> FrameProgramTickRecords {
    let mut records = trace_of_a_run_that_holds();
    records.submissions.extend_from_slice(more);
    count_every_line(&mut records);
    records
}

#[test]
fn a_mask_s_tick_of_three_submissions_two_of_them_the_beat_s_holds_and_names_the_third() {
    let records = trace_with_more_on_the_mask_s_tick(&[submission(3, 3, &[(COMPOSITOR, Some(3))])]);

    let reading = read(&records);

    assert_eq!(not_held_in(&reading), Vec::<&str>::new());
    assert_eq!(reading.queue_submissions.worst_tick.beat_tick, 3);
    assert_eq!(reading.queue_submissions.worst_tick.queue_submissions(), 2);
    let [submissions, ..] = reading.claims();
    for said in [
        "not those of nodes off the beat",
        "tick 3, took 2, 0 of them unnamed, beside those off the beat: mask 1;",
    ] {
        assert!(submissions.line.contains(said), "{}", submissions.line);
    }
}

#[test]
fn a_third_submission_of_the_beat_s_or_of_nobody_s_fails_the_claim_on_its_tick() {
    let second = submission(3, 3, &[(COMPOSITOR, Some(3))]);
    for (third, unnamed) in [
        (submission(3, 4, &[(RENDER, Some(3))]), 0),
        // Carrying a node's work off the beat too, it counts for the beat.
        (submission(3, 4, &[(MASK, None), (RENDER, Some(3))]), 0),
        // Submitted late, among the next tick's: still its own tick's.
        (submission(4, 3, &[(RENDER, Some(3))]), 0),
        (submission(3, 4, &[]), 1),
    ] {
        let reading = read(&trace_with_more_on_the_mask_s_tick(&[
            second.clone(),
            third,
        ]));

        assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
        let submissions = &reading.queue_submissions;
        assert_eq!(submissions.ticks_past_the_most, [3]);
        assert_eq!(submissions.worst_tick.queue_submissions(), 3);
        assert_eq!(
            submissions.worst_tick.queue_submissions_naming_nobody,
            unnamed
        );
        let [submissions, ..] = reading.claims();
        let said = format!("took 3, {unnamed} of them unnamed");
        assert!(submissions.line.contains(&said), "{}", submissions.line);
    }
}

#[test]
fn submissions_the_device_counted_and_the_log_has_no_line_of_fail_the_claim() {
    let mut records = trace_of_a_run_that_holds();
    for answer in &mut records.answered {
        if answer.beat_tick >= Some(20) {
            answer.queue_submissions_of_the_device += 4;
        }
    }

    let reading = read(&records);

    assert_eq!(not_held_in(&reading), [SUBMISSIONS]);
    assert_eq!(reading.queue_submissions.in_no_line, 4);
}

#[test]
fn a_tick_is_held_by_a_wait_a_late_answer_an_unfinished_mask_or_not_running() {
    // Neither tick is the first to read its mask.
    let holding: [(&str, fn(&mut FrameProgramTickRecords)); 4] = [
        ("blocked", |records| {
            records.waits.push(FrameProgramTickWaitRecord {
                node_run_id: COMPOSITOR.to_owned(),
                host_ns: tick_ns(9) + 1,
                waited_ms: 3.0,
            });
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

#[test]
fn the_worst_tick_held_is_the_slowest_answered_of_those_held() {
    let mut records = trace_of_a_run_that_holds();
    for (beat_tick, waited_ms, answered_after_us) in [(8, 9.0, 10_000), (12, 1.0, 12_000)] {
        records.waits.push(FrameProgramTickWaitRecord {
            node_run_id: COMPOSITOR.to_owned(),
            host_ns: tick_ns(beat_tick) + 1,
            waited_ms,
        });
        tick_of(&mut records, COMPOSITOR, beat_tick).answered_after_us = answered_after_us;
    }
    // Slower than either, and not held.
    tick_of(&mut records, COMPOSITOR, 16).answered_after_us = 15_000;

    let held = read(&records).held;

    assert_eq!(held.ticks_held, [8, 12]);
    assert_eq!(held.worst_tick.beat_tick, 12);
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
        .retain(|answer| answer.node_run_id != RENDER || answer.beat_tick != Some(17));
    assert_refused_naming(&records, &["lacks tick 17", RENDER]);

    let mut records = trace_of_a_run_that_holds();
    for submission in &mut records.submissions {
        submission
            .carries
            .retain(|(node, beat_tick)| node != COMPOSITOR || *beat_tick != Some(18));
    }
    assert_refused_naming(&records, &["queue submission of tick 18", COMPOSITOR]);
}

#[test]
fn ticks_that_stop_before_the_window_does_are_refused() {
    let mut records = trace_of_a_run_that_holds();
    records
        .answered
        .retain(|answer| answer.node_run_id != COMPOSITOR || answer.beat_tick < Some(30));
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
        measurement.ticks_of_the_beat = Some(read(records));
        StressProjectOutcome::Measured(measurement)
    };
    let holding = trace_of_a_run_that_holds();
    let failing = trace_with_more_on_the_mask_s_tick(&[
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
        "tick 3, took 3, 0 of them unnamed, beside those off the beat: mask 1;",
    ] {
        assert!(summary.contains(shown), "{summary}");
    }
    assert!(!summary.contains("run 2, no tick held"), "{summary}");
    assert!(!summary.contains("run 3"), "{summary}");
}
