// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::baseline::tests::measured;
use crate::stress_benchmark::records::frame_program_ticks::ImportedVersionClaimed;
use crate::stress_benchmark::results::{MeasuredOn, StressBenchmarkResults, StressProjectOutcome};

const MS: u64 = 1_000_000;
const BEAT_INTERVAL_MS: f64 = 1000.0 / 60.0;
const TICKS: i64 = 40;
const TICKS_OF_EACH_MASK: i64 = 4;
const RENDER: &str = "scene render";
const COMPOSITOR: &str = "compositor";
const THE_MASK_S_IMPORT: u64 = 2;

fn tick_ns(beat_tick: i64) -> u64 {
    u64::try_from(beat_tick).unwrap() * 16 * MS
}

/// Every measured tick but the first, which only the ticks after it are counted from.
fn window() -> MeasuredWindow {
    MeasuredWindow::new(tick_ns(1), tick_ns(TICKS)).unwrap()
}

fn answered(node: &str, beat_tick: i64, submissions: u64) -> FrameProgramTickAnsweredRecord {
    FrameProgramTickAnsweredRecord {
        node_run_id: node.to_owned(),
        host_ns: tick_ns(beat_tick),
        program_id: 1,
        beat_tick: Some(beat_tick),
        answered_after_us: 900,
        queue_submissions_of_the_device: submissions,
        imported_versions_claimed: vec![ImportedVersionClaimed {
            import: 0,
            surface_id: format!("{node}'s own input#{beat_tick}"),
        }],
    }
}

fn mask_read_on(beat_tick: i64) -> ImportedVersionClaimed {
    ImportedVersionClaimed {
        import: THE_MASK_S_IMPORT,
        surface_id: format!("mask#{}", beat_tick / TICKS_OF_EACH_MASK),
    }
}

/// A run whose ticks each took one shared submission and a test pattern's own, over a mask the
/// compositor reads for four ticks each and claims on the first of them.
fn trace_of_a_run_that_holds() -> FrameProgramTickRecords {
    let mut records = FrameProgramTickRecords {
        answered: Vec::new(),
        collections: Vec::new(),
        waits: Vec::new(),
    };
    let mut submissions = 100;
    for beat_tick in 0..TICKS {
        submissions += 2;
        if beat_tick % TICKS_OF_EACH_MASK == 0 {
            submissions += 1;
        }
        records
            .answered
            .push(answered(RENDER, beat_tick, submissions));
        let mut composited = answered(COMPOSITOR, beat_tick, submissions);
        if beat_tick % TICKS_OF_EACH_MASK == 0 {
            composited
                .imported_versions_claimed
                .push(mask_read_on(beat_tick));
        }
        records.answered.push(composited);
        records.collections.push(FrameProgramCollectionRecord {
            host_ns: tick_ns(beat_tick),
            members: vec![RENDER.to_owned(), COMPOSITOR.to_owned()],
            beat_ticks: vec![beat_tick],
        });
    }
    records
}

fn compositor_s_tick(
    records: &mut FrameProgramTickRecords,
    beat_tick: i64,
) -> &mut FrameProgramTickAnsweredRecord {
    records
        .answered
        .iter_mut()
        .find(|answer| answer.node_run_id == COMPOSITOR && answer.beat_tick == Some(beat_tick))
        .unwrap()
}

/// Have the device make `more` submissions on `beat_tick`.
fn submit_more_on(records: &mut FrameProgramTickRecords, beat_tick: i64, more: u64) {
    for answer in &mut records.answered {
        if answer.beat_tick >= Some(beat_tick) {
            answer.queue_submissions_of_the_device += more;
        }
    }
}

fn read(records: &FrameProgramTickRecords) -> TicksOfTheBeatReading {
    TicksOfTheBeatReading::of(records, &window(), BEAT_INTERVAL_MS).unwrap()
}

fn refusal_of(records: &FrameProgramTickRecords) -> String {
    TicksOfTheBeatReading::of(records, &window(), BEAT_INTERVAL_MS)
        .unwrap_err()
        .to_string()
}

#[test]
fn a_run_of_two_submissions_a_tick_over_a_mask_claimed_once_holds_every_claim() {
    let reading = read(&trace_of_a_run_that_holds());

    assert_eq!(reading.claims_that_do_not_hold(), Vec::<&str>::new());
    assert_eq!((reading.first_tick, reading.last_tick), (1, TICKS - 1));
    assert_eq!(reading.slower_import.reader, COMPOSITOR);
    assert_eq!(reading.slower_import.import, THE_MASK_S_IMPORT);
    assert_eq!(
        reading.queue_submissions.ticks_by_queue_submissions,
        BTreeMap::from([(2, 39)])
    );
    assert_eq!(reading.claims_on_each_version.versions, 9);
    assert_eq!(reading.claims_on_each_version.claims, 9);
    // The mask's own submission is the one taken off, on the tick it fell on.
    let mask_s_tick = &reading.ticks[3];
    assert_eq!(mask_s_tick.beat_tick, 4);
    assert_eq!(mask_s_tick.queue_submissions_of_the_device, 3);
    assert_eq!(mask_s_tick.queue_submissions_of_the_slower_node, 1);
}

#[test]
fn a_tick_that_took_a_third_submission_fails_the_claim_by_its_number() {
    let mut records = trace_of_a_run_that_holds();
    submit_more_on(&mut records, 10, 1);

    let reading = read(&records);

    assert_eq!(
        reading.claims_that_do_not_hold(),
        ["the queue submissions of each tick"]
    );
    assert_eq!(reading.queue_submissions.ticks_past_the_most.len(), 1);
    assert_eq!(reading.queue_submissions.worst_tick.queue_submissions, 3);
}

#[test]
fn a_tick_submitted_in_three_collections_fails_the_claim_whatever_the_device_counted() {
    let mut records = trace_of_a_run_that_holds();
    for _ in 0..2 {
        records.collections.push(FrameProgramCollectionRecord {
            host_ns: tick_ns(11),
            members: vec![COMPOSITOR.to_owned()],
            beat_ticks: vec![11],
        });
    }

    let reading = read(&records);

    assert_eq!(reading.queue_submissions.ticks_past_the_most, [11]);
    assert_eq!(reading.queue_submissions.worst_tick.collections, 3);
}

#[test]
fn a_tick_blocked_on_the_gpu_as_it_first_reads_a_mask_was_held() {
    let mut records = trace_of_a_run_that_holds();
    records.waits.push(FrameProgramTickWaitRecord {
        node_run_id: COMPOSITOR.to_owned(),
        host_ns: tick_ns(8) + 1,
        waited_ms: 3.0,
    });

    let reading = read(&records);

    assert_eq!(
        reading.claims_that_do_not_hold(),
        ["no tick held by the slower node"]
    );
    assert_eq!(reading.held_by_the_slower_node.ticks_held, [8]);
    assert_eq!(reading.held_by_the_slower_node.worst_tick.beat_tick, 8);
    assert_eq!(
        reading
            .held_by_the_slower_node
            .worst_tick
            .blocked_on_the_gpu_ms,
        3.0
    );
}

#[test]
fn a_tick_answered_past_the_beat_s_interval_was_held_only_where_it_first_reads_a_mask() {
    let mut records = trace_of_a_run_that_holds();
    compositor_s_tick(&mut records, 9).answered_after_us = 20_000;
    assert!(read(&records).held_by_the_slower_node.holds);

    compositor_s_tick(&mut records, 12).answered_after_us = 20_000;
    assert_eq!(read(&records).held_by_the_slower_node.ticks_held, [12]);
}

#[test]
fn a_mask_claimed_by_each_tick_that_reads_it_fails_the_claim_by_its_version() {
    let mut records = trace_of_a_run_that_holds();
    for beat_tick in [21, 22] {
        compositor_s_tick(&mut records, beat_tick)
            .imported_versions_claimed
            .push(mask_read_on(beat_tick));
    }

    let reading = read(&records);

    assert_eq!(
        reading.claims_that_do_not_hold(),
        ["each version claimed once"]
    );
    let claims = &reading.claims_on_each_version;
    assert_eq!(claims.worst_version, "mask#5");
    assert_eq!(claims.claims_on_the_worst_version, 3);
    assert_eq!(claims.worst_tick, 22);
}

#[test]
fn a_trace_that_lacks_a_tick_is_refused_by_the_node_and_the_tick() {
    let mut records = trace_of_a_run_that_holds();
    records
        .answered
        .retain(|answer| answer.node_run_id != RENDER || answer.beat_tick != Some(17));

    let refusal = refusal_of(&records);

    assert!(refusal.contains("lacks tick 17"), "{refusal}");
    assert!(refusal.contains(RENDER), "{refusal}");
}

#[test]
fn a_trace_that_lacks_a_tick_s_collection_is_refused_by_the_tick() {
    let mut records = trace_of_a_run_that_holds();
    records
        .collections
        .retain(|collection| collection.beat_ticks != [18]);

    let refusal = refusal_of(&records);

    assert!(refusal.contains("the collection tick 18"), "{refusal}");
}

#[test]
fn a_trace_with_no_tick_answered_or_no_slower_node_is_refused() {
    let mut records = trace_of_a_run_that_holds();
    for answer in &mut records.answered {
        answer
            .imported_versions_claimed
            .retain(|claimed| claimed.import != THE_MASK_S_IMPORT);
    }
    assert!(refusal_of(&records).contains("no slower node"));

    records.answered.clear();
    assert!(refusal_of(&records).contains("a frame program's tick is answered"));
}

#[test]
fn the_report_gives_each_claim_a_verdict_and_its_worst_tick() {
    let mut records = trace_of_a_run_that_holds();
    submit_more_on(&mut records, 10, 4);

    let reading = read(&records);
    let lines = reading.report_lines();

    assert!(lines[0].contains("DOES NOT HOLD"), "{}", lines[0]);
    assert!(
        lines[0].contains("the worst, tick 10, took 5"),
        "{}",
        lines[0]
    );
    assert!(lines[1].contains(": holds."), "{}", lines[1]);
    assert!(lines[2].contains(": holds."), "{}", lines[2]);
    // A heading, and a line for each tick.
    assert_eq!(reading.table().lines().count(), 40);
}

#[test]
fn the_results_name_the_stress_project_of_a_claim_that_does_not_hold() {
    let mut records = trace_of_a_run_that_holds();
    submit_more_on(&mut records, 10, 1);
    let mut measurement = measured(Vec::new(), false);
    measurement.ticks_of_the_beat = Some(read(&records));
    let mut results = StressBenchmarkResults::new(MeasuredOn::default());
    results.stress_projects.insert(
        "composited".to_owned(),
        StressProjectOutcome::Measured(measurement),
    );

    assert_eq!(
        results.claims_that_do_not_hold(),
        ["composited: the queue submissions of each tick"]
    );
    let summary = results.markdown_summary(&[]);
    assert!(
        summary.contains("- composited, at most 2 queue submissions a tick: DOES NOT HOLD"),
        "{summary}"
    );
}
