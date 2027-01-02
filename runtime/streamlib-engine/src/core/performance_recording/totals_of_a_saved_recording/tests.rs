// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::{
    BlockOrValue, HowABlockEnded,
};
use crate::core::performance_recording::finished_engine_work::EngineWork;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, beat, counted_passes, engine_work, lasting,
    messages_lost, passes_of,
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

fn on_a_lane(lane: u32, name: &str, from_ns: u64, elapsed_ns: u64) -> FinishedEventOfARecording {
    let block = BlockOrValue::Block {
        elapsed_ns,
        thread_processor_time_ns: None,
        ended: HowABlockEnded::Finished,
        lane,
        request: None,
    };
    a_block_or_value(name, beat(3), from_ns, block)
}

#[test]
fn steps_that_ran_at_the_same_time_take_what_they_share_from_their_run_once() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            a_run(0, beat(4), 20_000, 25_000),
            on_a_lane(0, "decode", 0, 6_000),
            on_a_lane(1, "decode", 3_000, 6_000),
        ],
        100_000,
    );
    let totals = totals(&recording, 0, 100_000);
    let runs = named(&totals, "stage/node 0");
    assert_eq!(runs.lasted_ns_in_all, 15_000);
    assert_eq!(runs.lasted_ns_outside_of_those_inside, 6_000);
    let decode = named(&totals, "decode");
    assert_eq!((decode.block_count, decode.lasted_ns_in_all), (2, 12_000));
    assert_eq!(totals.len(), 2, "one step on two threads is one total");
}

/// Fail-without-fix: what is inside of two steps running side by side is taken off once for both,
/// so their own time is overstated.
#[test]
fn what_is_inside_of_two_steps_at_the_same_time_is_taken_off_each() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            on_a_lane(0, "decode", 1_000, 8_000),
            on_a_lane(0, "sub", 2_000, 6_000),
            on_a_lane(1, "decode", 1_000, 8_000),
            on_a_lane(1, "sub", 2_000, 6_000),
        ],
        20_000,
    );
    let totals = totals(&recording, 0, 20_000);
    let decode = named(&totals, "decode");
    assert_eq!(
        (
            decode.lasted_ns_in_all,
            decode.lasted_ns_outside_of_those_inside
        ),
        (16_000, 4_000)
    );
    let run = named(&totals, "stage/node 0");
    assert_eq!(run.lasted_ns_outside_of_those_inside, 2_000);
}

#[test]
fn steps_that_take_longer_in_all_than_their_run_are_answered_after_it() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            on_a_lane(0, "decode", 0, 9_000),
            on_a_lane(1, "decode", 0, 9_000),
        ],
        100_000,
    );
    let totals = totals(&recording, 0, 100_000);
    let names: Vec<_> = totals.iter().map(|total| &*total.name).collect();
    assert_eq!(names, ["stage/node 0", "decode"]);
    assert_eq!(totals[1].inside_of, Some(0));
    assert_eq!(totals[0].lasted_ns_outside_of_those_inside, 1_000);
}

#[test]
fn a_step_inside_another_of_its_name_is_a_total_of_its_own() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            on_a_lane(0, "blur", 1_000, 5_000),
            on_a_lane(0, "blur", 2_000, 1_000),
        ],
        100_000,
    );
    let totals = totals(&recording, 0, 100_000);
    let of_each: Vec<_> = totals
        .iter()
        .map(|total| (total.lasted_ns_outside_of_those_inside, total.inside_of))
        .collect();
    assert_eq!(of_each, [(5_000, None), (4_000, Some(0)), (1_000, Some(1))]);
}

#[test]
fn only_a_step_that_ends_with_its_run_is_inside_of_it() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            on_a_lane(0, "rounded up", 9_000, 1_500),
            on_a_lane(1, "outlasts", 9_000, 3_000),
        ],
        100_000,
    );
    let totals = totals(&recording, 0, 100_000);
    assert_eq!(named(&totals, "rounded up").inside_of, Some(0));
    assert_eq!(named(&totals, "outlasts").inside_of, None);
    let runs = named(&totals, "stage/node 0");
    assert_eq!(runs.lasted_ns_outside_of_those_inside, 9_000);
}

#[test]
fn a_step_of_no_length_is_on_a_stretch_when_its_run_is() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 10_000),
            on_a_lane(0, "begins", 0, 0),
            on_a_lane(0, "ends", 10_000, 0),
        ],
        100_000,
    );
    let names_on = |from_ns, to_ns| {
        let mut names: Vec<_> = totals(&recording, from_ns, to_ns)
            .into_iter()
            .map(|total| (total.name, total.inside_of))
            .collect();
        names.sort();
        names
    };
    assert_eq!(names_on(10_000, 20_000), []);
    assert_eq!(
        names_on(5_000, 20_000),
        [
            ("ends".to_owned(), Some(0)),
            ("stage/node 0".to_owned(), None)
        ]
    );
    assert_eq!(
        names_on(0, 5_000),
        [
            ("begins".to_owned(), Some(0)),
            ("stage/node 0".to_owned(), None)
        ]
    );
}

#[test]
fn passes_of_one_name_are_answered_with_the_middle_one_of_each_count() {
    let recording = a_recording_of(
        &[(100, 7), (200, 90), (300, 8)]
            .map(|(from_ns, triangles)| counted_passes(beat(1), from_ns, triangles, 64)),
        1_000,
    );
    let totals = totals(&recording, 0, 1_000);
    let counted = |name| named(&totals, name).median_graphics_work.unwrap();
    assert_eq!(counted("lighting").triangles, Some(8));
    assert_eq!(counted("lighting").compute_shader_runs, None);
    assert_eq!(counted("particles").compute_shader_runs, Some(64));
}

/// Fail-without-fix: the middle one of uneven uploads, times how many there were, is not what the
/// node uploaded.
#[test]
fn what_uploads_of_one_name_carried_is_added_up() {
    let uploads = [(100, 1_000), (200, 5), (300, 10)].map(|(from_ns, bytes)| {
        let mut upload = passes_of(0, beat(1), &[(from_ns, 10)]);
        if let FinishedEventOfARecording::GraphicsPasses(upload) = &mut upload {
            upload.passes[0].name = "texture upload".to_owned();
            upload.passes[0].work_counted = Some(WorkOfAGraphicsPass {
                bytes_uploaded: Some(bytes),
                ..WorkOfAGraphicsPass::default()
            });
        }
        upload
    });
    let and_a_pass = [&uploads[..], &[counted_passes(beat(1), 400, 7, 64)]].concat();
    let totals = totals(&a_recording_of(&and_a_pass, 1_000), 0, 1_000);
    let uploaded = |name| named(&totals, name).bytes_uploaded_in_all;
    assert_eq!(uploaded("texture upload"), Some(1_015));
    assert_eq!(uploaded("lighting"), None);
}

/// Fail-without-fix: the pass that built once in ten read as building that much each time.
#[test]
fn a_pass_that_built_nothing_counts_as_none_beside_one_that_did() {
    let ten_passes_building_on = |builds_on: fn(u64) -> bool| {
        let passes: Vec<_> = (0..10)
            .map(|at| {
                let mut pass = passes_of(0, beat(at as i64), &[(at * 100, 10)]);
                if let FinishedEventOfARecording::GraphicsPasses(pass) = &mut pass {
                    pass.passes[0].name = "rays' structures".to_owned();
                    pass.passes[0].work_counted = builds_on(at).then(|| WorkOfAGraphicsPass {
                        triangles_built_for_rays: Some(1_200_000),
                        ..WorkOfAGraphicsPass::default()
                    });
                }
                pass
            })
            .collect();
        let totals = totals(&a_recording_of(&passes, 1_000), 0, 1_000);
        let total = named(&totals, "rays' structures");
        [total.median_graphics_work, total.graphics_work_in_all]
            .map(|work| work.and_then(|work| work.triangles_built_for_rays))
    };
    assert_eq!(
        ten_passes_building_on(|_| true),
        [Some(1_200_000), Some(12_000_000)]
    );
    assert_eq!(
        ten_passes_building_on(|at| at == 0),
        [Some(0), Some(1_200_000)]
    );
    assert_eq!(ten_passes_building_on(|_| false), [None, None]);
}
