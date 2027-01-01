// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::*;
use crate::core::performance_recording::WhatARecordingIsOf;
use crate::core::performance_recording::blocks_and_values_of_a_node::HowABlockEnded;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, beat, counted_passes, lasting, passes_of,
};
use crate::core::performance_recording::saved_performance_recordings::tests::a_recording_made_of;
use crate::core::performance_recording::tests::{recordings_saved_in, the_show};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

/// Four ticks of a node, `run_ns` of each its run and the step `sort` in it, 20 its passes after.
fn four_ticks(run_ns: u64) -> Vec<FinishedEventOfARecording> {
    (0..4)
        .flat_map(|tick| {
            let began_ns = tick * 1_000;
            let on = || beat(tick as i64);
            [
                a_run(0, on(), began_ns, began_ns + run_ns),
                a_block_or_value(
                    "sort",
                    on(),
                    began_ns + 10,
                    lasting(run_ns - 20, HowABlockEnded::Finished),
                ),
                passes_of(0, on(), &[(began_ns + run_ns, 20)]),
            ]
        })
        .collect()
}

/// The recording of `events` whose first node has the id and name `named`.
fn a_recording_naming_its_node(
    events: &[FinishedEventOfARecording],
    (id, name): (&str, &str),
) -> RecordingInMemory {
    let mut recording = a_recording_of(events, 5_000);
    let node = recording
        .rows
        .iter_mut()
        .find(|row| row.kind == KindOfARecordedRow::Node)
        .unwrap();
    let name_before = std::mem::replace(&mut node.name, name.to_owned());
    node.node_id = Some(id.to_owned());
    for its_runs in &mut recording.names {
        if *its_runs == name_before {
            *its_runs = name.to_owned();
        }
    }
    recording
}

fn compared(
    a: &RecordingInMemory,
    b: &RecordingInMemory,
) -> (ComparedPictures, Vec<ComparedTimesOfRecordedBlocks>) {
    let nodes = NodesOfTwoRecordings::of(a, b);
    let (times, more) = times_compared(a, b, &nodes, 100).unwrap();
    assert!(!more);
    (pictures_compared(a, b, &nodes), times)
}

#[test]
fn a_recording_compared_with_itself_has_no_difference_in_any_row() {
    let recording = a_recording_of(&four_ticks(100), 5_000);
    let (pictures, times) = compared(&recording, &recording);
    assert_eq!(
        (
            pictures.per_second_difference,
            pictures.median_gap_ns_difference,
            pictures.ninety_ninth_gap_ns_difference
        ),
        (Some(0.0), Some(0), Some(0))
    );
    assert_eq!(pictures.a, pictures.b);
    assert_eq!(times.len(), 3, "{times:?}");
    for row in times {
        assert!(row.a.is_some() && row.a == row.b, "{row:?}");
        assert_eq!(row.median_lasted_ns_difference, Some(0), "{row:?}");
        assert_eq!(row.ninety_ninth_lasted_ns_difference, Some(0), "{row:?}");
    }
}

#[test]
fn a_pass_that_runs_several_times_on_a_tick_compares_by_what_a_tick_of_it_took() {
    let a_long_and_a_short_one = |long_ns: u64, short_ns: u64| {
        let ticks: Vec<_> = (0..4)
            .flat_map(|tick| {
                let began_ns = tick * 1_000;
                let on = || beat(tick as i64);
                let passes = [(began_ns + 100, long_ns), (began_ns + 500, short_ns)];
                [
                    a_run(0, on(), began_ns, began_ns + 100),
                    passes_of(0, on(), &passes),
                ]
            })
            .collect();
        a_recording_of(&ticks, 5_000)
    };
    let (_, times) = compared(
        &a_long_and_a_short_one(300, 5),
        &a_long_and_a_short_one(150, 20),
    );
    let passes = times
        .iter()
        .find(|row| row.kind == KindOfARecordedRow::GraphicsPasses)
        .unwrap();
    let (a, b) = (passes.a.unwrap(), passes.b.unwrap());
    assert_eq!((a.block_count, a.lasted_ns_in_all), (8, 1_220));
    assert_eq!((a.median_lasted_ns, a.longest_lasted_ns), (305, 305));
    assert_eq!((b.median_lasted_ns, b.ninety_ninth_lasted_ns), (170, 170));
    assert_eq!(passes.median_lasted_ns_difference, Some(-135));
}

/// The node ran on two rows, as one made anew while it is recorded does, and finished last on the
/// second.
#[test]
fn a_node_on_two_rows_of_one_recording_compares_as_itself() {
    let runs: Vec<_> = (0..8)
        .map(|tick| {
            let began_ns = tick as u64 * 1_000 * (1 + tick as u64 / 4);
            a_run(u32::from(tick >= 3), beat(tick), began_ns, began_ns + 100)
        })
        .collect();
    let recording = a_recording_of(&runs, 20_000);
    let (pictures, times) = compared(&recording, &recording);
    assert_eq!(pictures.a, pictures.b);
    assert_eq!(pictures.a.unwrap().picture_count, 5);
    assert_eq!(times.len(), 1, "both rows are one node's: {times:?}");
}

#[test]
fn a_renamed_node_is_the_same_by_its_id_and_a_replaced_one_by_its_name() {
    let a = a_recording_naming_its_node(&four_ticks(100), ("one", "stage/render"));
    for (id, name) in [("one", "stage/renamed"), ("another", "stage/render")] {
        let b = a_recording_naming_its_node(&four_ticks(160), (id, name));
        let (pictures, times) = compared(&a, &b);
        let rows: Vec<_> = times
            .iter()
            .map(|row| {
                (
                    &*row.name,
                    row.node.as_deref(),
                    row.inside_of,
                    row.median_lasted_ns_difference,
                )
            })
            .collect();
        let node = Some("stage/render");
        assert_eq!(rows[0], ("stage/render", node, None, Some(60)));
        assert_eq!(rows[1], ("sort", node, Some(0), Some(60)));
        assert_eq!(rows[2].3, Some(0), "its passes took as long");
        assert_eq!(rows.len(), 3);
        assert_eq!(pictures.b.unwrap().node, name);
    }
}

#[test]
fn a_node_a_step_and_a_pass_in_only_one_are_answered_with_the_other_side_empty() {
    let a = a_recording_naming_its_node(&four_ticks(100), ("one", "stage/render"));
    let b = a_recording_naming_its_node(
        &[a_run(0, beat(0), 0, 100), a_run(0, beat(1), 1_000, 1_300)],
        ("another", "stage/titles"),
    );
    let (pictures, times) = compared(&a, &b);
    let rows: Vec<_> = times
        .iter()
        .map(|row| {
            assert_eq!(row.median_lasted_ns_difference, None);
            assert_eq!(row.ninety_ninth_lasted_ns_difference, None);
            (&*row.name, row.a.is_some(), row.b.is_some())
        })
        .collect();
    assert_eq!(
        rows[..3],
        [
            ("stage/render", true, false),
            ("stage/titles", false, true),
            ("sort", true, false),
        ]
    );
    assert_eq!(rows.len(), 4, "and the passes of the first: {rows:?}");
    let titles = times[1].b.unwrap();
    assert_eq!(
        (
            titles.block_count,
            titles.lasted_ns_in_all,
            titles.median_lasted_ns,
            titles.ninety_ninth_lasted_ns,
            titles.longest_lasted_ns
        ),
        (2, 400, 100, 300, 300)
    );
    assert_eq!(
        pictures.b.unwrap().node,
        "stage/titles",
        "the first's node is not in the second, so its own last node stands for it"
    );
}

#[test]
fn the_pictures_a_second_and_the_gaps_between_them_are_compared() {
    let at = |finished: &[u64]| {
        let runs: Vec<_> = (0..)
            .zip(finished)
            .map(|(tick, at_ns)| a_run(0, beat(tick), at_ns - 10, *at_ns))
            .collect();
        a_recording_of(&runs, 200_000_000)
    };
    let a = at(&[10_000_000, 20_000_000, 30_000_000, 40_000_000]);
    let b = at(&[10_000_000, 20_000_000, 60_000_000, 110_000_000]);
    let (pictures, _) = compared(&a, &b);
    let (of_a, of_b) = (pictures.a.unwrap(), pictures.b.unwrap());
    assert_eq!((of_a.picture_count, of_a.per_second), (4, 100.0));
    assert_eq!((of_a.row, of_b.row), (1, 1), "the row of the node in each");
    assert_eq!((of_b.picture_count, of_b.per_second), (4, 30.0));
    assert_eq!(pictures.per_second_difference, Some(-70.0));
    assert_eq!(
        (of_b.median_gap_ns, of_b.longest_gap_ns),
        (40_000_000, 50_000_000)
    );
    assert_eq!(pictures.median_gap_ns_difference, Some(30_000_000));
    assert_eq!(pictures.ninety_ninth_gap_ns_difference, Some(40_000_000));
}

#[test]
fn a_recording_with_fewer_than_two_pictures_has_none_to_compare() {
    let one = a_recording_of(&[a_run(0, beat(0), 0, 100)], 5_000);
    let (pictures, _) = compared(&a_recording_of(&four_ticks(100), 5_000), &one);
    assert!(pictures.a.is_some());
    assert_eq!(pictures.b, None);
    assert_eq!(pictures.per_second_difference, None);
}

fn a_node(id: &str, name: &str, input_values: Value) -> InputValuesOfANodeAsARecordingBegan {
    let Value::Object(input_values) = input_values else {
        panic!("{input_values} is not values by input");
    };
    InputValuesOfANodeAsARecordingBegan {
        node_id: id.to_owned(),
        node: name.to_owned(),
        input_values,
    }
}

#[test]
fn an_input_whose_value_differed_is_listed_with_both_values() {
    let long = "é".repeat(400);
    let a = [
        a_node(
            "one",
            "stage/render",
            json!({ "draw_scale": 1.0, "lights": 3, "bloom": true }),
        ),
        a_node("two", "camera", json!({ "device": "front" })),
    ];
    let b = [
        a_node("three", "titles", json!({ "text": "Hello" })),
        a_node(
            "one",
            "render",
            json!({ "draw_scale": 0.67, "lights": 3, "look": long }),
        ),
    ];
    let compared = input_values_compared(&a, &b, 100);
    let differ = |input: &str, a: Option<&str>, b: Option<&str>| InputValueThatDiffers {
        node: "stage/render".to_owned(),
        input: input.to_owned(),
        a: a.map(str::to_owned),
        b: b.map(str::to_owned),
    };
    let long = format!("\"{}…", "é".repeat(199));
    assert_eq!(
        compared.that_differ,
        [
            differ("draw_scale", Some("1.0"), Some("0.67")),
            differ("bloom", Some("true"), None),
            differ("look", None, Some(&long)),
        ]
    );
    assert_eq!(compared.nodes_only_in_a, ["camera"]);
    assert_eq!(compared.nodes_only_in_b, ["titles"]);
    assert!(!compared.more);
    let cut_short = input_values_compared(&a, &b, 2);
    assert_eq!((cut_short.that_differ.len(), cut_short.more), (2, true));
}

#[test]
fn a_whole_number_is_the_same_value_with_a_fraction_as_without() {
    let of = |values: Value| a_node("one", "render", values);
    let a = of(json!({ "scale": 1, "at": { "x": [0, 2.0] }, "count": 3 }));
    let b = of(json!({ "scale": 1.0, "at": { "x": [0.0, 2] }, "count": 4 }));
    let compared = input_values_compared(&[a], &[b], 100);
    let inputs: Vec<_> = compared.that_differ.iter().map(|one| &*one.input).collect();
    assert_eq!(inputs, ["count"]);
}

#[test]
fn saved_recordings_are_compared_by_the_input_values_they_began_with() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(directory.path());
    let recorded_at = |draw_scale: f64| {
        let what_it_is_of = WhatARecordingIsOf {
            nodes: vec![a_node("one", "render", json!({ "draw_scale": draw_scale }))],
            ..the_show("show")
        };
        a_recording_made_of(&recordings, what_it_is_of)
    };
    let (a, b) = (recorded_at(1.0), recorded_at(0.67));
    let saved = recordings.saved().unwrap();
    let compared = saved.comparison_of(&a, &b, None).unwrap();
    assert_eq!(
        (&compared.a.recording_id, &compared.b.recording_id),
        (&a, &b)
    );
    let differ = compared.input_values.unwrap().that_differ;
    assert_eq!(differ.len(), 1);
    assert_eq!(differ[0].a.as_deref(), Some("1.0"));
    assert_eq!(differ[0].b.as_deref(), Some("0.67"));
    assert_eq!(
        saved.comparison_of(&a, &a, None).unwrap().input_values,
        Some(ComparedInputValues {
            that_differ: vec![],
            nodes_only_in_a: vec![],
            nodes_only_in_b: vec![],
            more: false
        })
    );

    let kept_beside_b = directory.path().join(format!("{b}.input_values.json"));
    std::fs::remove_file(&kept_beside_b).unwrap();
    assert_eq!(
        saved.comparison_of(&a, &b, None).unwrap().input_values,
        None,
        "one recording kept none"
    );
    let kept_beside_a = directory.path().join(format!("{a}.input_values.json"));
    assert!(kept_beside_a.exists());
    saved.delete(&a).unwrap();
    assert!(!kept_beside_a.exists());
    let refusal = saved.comparison_of(&a, &b, None).unwrap_err().to_string();
    assert!(refusal.contains(&a), "{refusal}");
}

#[test]
fn a_pass_compares_by_what_the_card_did_in_it_on_a_tick() {
    let twice_on_each_tick = |triangles: u64| {
        let passes: Vec<_> = (0..6)
            .map(|pass| counted_passes(beat(pass as i64 / 2), pass * 100, triangles, 64))
            .collect();
        a_recording_of(&passes, 1_000)
    };
    let (_, times) = compared(&twice_on_each_tick(500), &twice_on_each_tick(30));
    let lighting = times.iter().find(|row| row.name == "lighting").unwrap();
    let [a, b] = [lighting.a, lighting.b].map(|side| side.unwrap().median_graphics_work.unwrap());
    assert_eq!((a.triangles, b.triangles), (Some(1_000), Some(60)));
    assert_eq!(a.draws, Some(2));
    assert_eq!(
        a.picture_width,
        Some(1_920),
        "the size of one picture, not of both together"
    );
}

/// Fail-without-fix: ticks that also drew into a larger picture were told by the runs of theirs over
/// the size of another tick's, five for each pixel, though each ran once.
#[test]
fn pixel_shader_runs_are_told_over_the_pixels_of_the_same_tick() {
    let passes_of_the_sides = |sides: &[(u64, u64)]| {
        let passes: Vec<_> = sides
            .iter()
            .enumerate()
            .map(|(at, (tick, side))| {
                let mut pass = passes_of(0, beat(*tick as i64), &[(at as u64 * 100, 10)]);
                if let FinishedEventOfARecording::GraphicsPasses(pass) = &mut pass {
                    pass.passes[0].name = "lighting".to_owned();
                    pass.passes[0].work_counted = Some(WorkOfAGraphicsPass {
                        draws: Some(1),
                        picture_width: Some(*side),
                        picture_height: Some(*side),
                        pixel_shader_runs: Some(side * side),
                        ..WorkOfAGraphicsPass::default()
                    });
                }
                pass
            })
            .collect();
        a_recording_of(&passes, 1_000)
    };
    let of_one_size = passes_of_the_sides(&[(0, 1_000), (1, 1_000)]);
    let of_two = passes_of_the_sides(&[(0, 1_000), (1, 1_000), (1, 2_000), (2, 1_000), (2, 2_000)]);
    let (_, times) = compared(&of_one_size, &of_two);
    let lighting = times.iter().find(|row| row.name == "lighting").unwrap();
    let runs_of = |side: Option<TimesOfRecordedBlocks>| {
        side.unwrap()
            .median_pixel_shader_runs_for_each_million_pixels
    };
    assert_eq!(
        (runs_of(lighting.a), runs_of(lighting.b)),
        (Some(1_000_000), Some(1_000_000))
    );
}

/// Fail-without-fix: padding by blocks instead of ticks told a pass that builds on every tick, beside
/// another of its name that never does, as one that mostly builds nothing; and uploads that are each
/// a piece of work of their own compared as equal whether there was one or one each tick.
#[test]
fn what_was_built_or_uploaded_now_and_then_is_told_from_what_was_each_tick() {
    let ran = |named: &str, says: &[(i64, Option<u64>)]| {
        let passes: Vec<_> = says
            .iter()
            .enumerate()
            .map(|(at, (tick, bytes_uploaded))| {
                let mut pass = passes_of(0, beat(*tick), &[(at as u64 * 100, 10)]);
                if let FinishedEventOfARecording::GraphicsPasses(pass) = &mut pass {
                    pass.passes[0].name = named.to_owned();
                    pass.passes[0].work_counted = bytes_uploaded.map(|_| WorkOfAGraphicsPass {
                        bytes_uploaded: *bytes_uploaded,
                        ..WorkOfAGraphicsPass::default()
                    });
                }
                pass
            })
            .collect();
        a_recording_of(&passes, 1_000)
    };
    let uploaded = |one: &RecordingInMemory, other: &RecordingInMemory| {
        let (_, times) = compared(one, other);
        let row = times.iter().find(|row| row.name == "copies").unwrap();
        [row.a, row.b].map(|side| {
            let side = side.unwrap();
            [side.median_graphics_work, side.graphics_work_in_all]
                .map(|work| work.unwrap().bytes_uploaded)
        })
    };
    let every_tick = ran(
        "copies",
        &[(0, Some(3)), (0, None), (1, Some(3)), (1, None)],
    );
    let once = ran("copies", &[(0, Some(3)), (1, None), (2, None)]);
    assert_eq!(
        uploaded(&every_tick, &once),
        [[Some(3), Some(6)], [Some(0), Some(3)]]
    );
    let one_piece_of_work = ran("copies", &[(0, Some(3))]);
    assert_eq!(
        uploaded(
            &ran("copies", &[(0, Some(3)), (1, Some(3))]),
            &one_piece_of_work
        ),
        [[Some(3), Some(6)], [Some(3), Some(3)]]
    );
}
