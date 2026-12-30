// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::HowABlockEnded;
use crate::core::performance_recording::finished_engine_work::EngineWork;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, beat, engine_work, lasting, messages_lost, passes_of,
};

/// Two runs of a node with a `sort` in each, an `upload` in the second's, and a step after both.
fn two_runs_and_their_steps() -> RecordingInMemory {
    let step = |name, from_ns, took_ns| {
        a_block_or_value(
            name,
            beat(3),
            from_ns,
            lasting(took_ns, HowABlockEnded::Finished),
        )
    };
    a_recording_of(
        &[
            a_run(0, beat(3), 0, 100),
            a_run(0, beat(4), 200, 500),
            step("sort", 10, 40),
            step("sort", 210, 200),
            step("upload", 220, 50),
            step("load", 600, 300),
            passes_of(0, beat(3), &[(100, 30)]),
            engine_work(EngineWork::WaitOnTheGraphicsCard, 60, 10),
            messages_lost(4, 40),
        ],
        1_000,
    )
}

fn totals(recording: &RecordingInMemory, from_ns: u64, to_ns: u64) -> Vec<TotalOfRecordedBlocks> {
    let part = PartOfARecording::of(recording, Some(from_ns), Some(to_ns)).unwrap();
    totals_in(recording, part, 100).totals
}

fn named<'a>(totals: &'a [TotalOfRecordedBlocks], name: &str) -> &'a TotalOfRecordedBlocks {
    totals
        .iter()
        .find(|total| total.name == name)
        .unwrap_or_else(|| panic!("{name} is among {totals:?}"))
}

#[test]
fn a_step_is_inside_of_its_run_and_what_contains_others_has_its_own_time_apart() {
    let totals = totals(&two_runs_and_their_steps(), 0, 1_000);
    let of = |name| {
        let total = named(&totals, name);
        (
            total.block_count,
            total.lasted_ns_in_all,
            total.lasted_ns_outside_of_those_inside,
            total.inside_of.map(|around| &*totals[around as usize].name),
        )
    };
    assert_eq!(of("stage/node 0"), (2, 400, 160, None));
    assert_eq!(of("sort"), (2, 240, 190, Some("stage/node 0")));
    assert_eq!(of("upload"), (1, 50, 50, Some("sort")));
    assert_eq!(
        of("load"),
        (1, 300, 300, None),
        "it ran while its node did not"
    );
    let kinds: Vec<_> = totals.iter().map(|total| total.kind).collect();
    assert_eq!(
        kinds,
        [
            KindOfARecordedRow::Node,
            KindOfARecordedRow::Blocks,
            KindOfARecordedRow::Blocks,
            KindOfARecordedRow::Blocks,
            KindOfARecordedRow::GraphicsPasses,
            KindOfARecordedRow::Waits,
        ],
        "the longest in all first, and no message"
    );
    let sort = named(&totals, "sort");
    assert_eq!((sort.median_lasted_ns, sort.longest_lasted_ns), (40, 200));
    assert_eq!(sort.node.as_deref(), Some("stage/node 0"));
}

#[test]
fn only_the_time_on_the_stretch_is_totaled_and_blocks_only_touching_it_are_left_out() {
    let totals = totals(&two_runs_and_their_steps(), 100, 300);
    let runs = named(&totals, "stage/node 0");
    assert_eq!((runs.block_count, runs.lasted_ns_in_all), (1, 100));
    assert_eq!((runs.median_lasted_ns, runs.longest_lasted_ns), (300, 300));
    assert_eq!(runs.lasted_ns_outside_of_those_inside, 10);
    assert_eq!(named(&totals, "sort").lasted_ns_in_all, 90);
    assert_eq!(named(&totals, "upload").lasted_ns_in_all, 50);
    assert!(totals.iter().all(|total| total.name != "load"));
}

#[test]
fn the_ones_that_took_the_longest_are_answered_with_those_around_them() {
    let recording = two_runs_and_their_steps();
    let part = PartOfARecording::of(&recording, None, None).unwrap();
    let answer = totals_in(&recording, part, 3);
    let names: Vec<_> = answer.totals.iter().map(|total| &*total.name).collect();
    assert_eq!(names, ["stage/node 0", "load", "sort"]);
    assert!(answer.more);
    assert_eq!(answer.totals[2].inside_of, Some(0));
}
