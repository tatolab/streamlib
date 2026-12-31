// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, MARK_OF_A_BLOCK_THAT_RAISED, MARK_OF_A_POINT,
};

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::{
    BlockOrValue, HowABlockEnded,
};
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, beat, lasting, messages_lost,
};
use crate::core::performance_recording::tests::{recordings_saved_in, the_show};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

/// The arrays of an answer, taken off its bytes one after another as a client does.
struct ArraysOfAnAnswer<'a> {
    unread: &'a [u8],
    count: usize,
}

impl ArraysOfAnAnswer<'_> {
    fn next_array<Number, const BYTES: usize>(
        &mut self,
        number_of: impl Fn([u8; BYTES]) -> Number,
    ) -> Vec<Number> {
        let (array, rest) = self.unread.split_at(self.count * BYTES);
        self.unread = rest;
        let (numbers, _) = array.as_chunks();
        numbers.iter().map(|bytes| number_of(*bytes)).collect()
    }

    fn all_are_read(self) {
        assert_eq!(self.unread, [0_u8; 0]);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct BlockAnswered<'a> {
    row: &'a str,
    name: &'a str,
    from_ns: f64,
    lasted_ns: f64,
    tick: Option<f64>,
    stands_for: u32,
    messages: u32,
    depth: u16,
    marks: u8,
}

fn blocks_answered(stretch: &StretchOfARecording) -> Vec<BlockAnswered<'_>> {
    let mut arrays = ArraysOfAnAnswer {
        unread: &stretch.blocks,
        count: stretch.block_count as usize,
    };
    let began = arrays.next_array(f64::from_le_bytes);
    let lasted = arrays.next_array(f64::from_le_bytes);
    let tick = arrays.next_array(f64::from_le_bytes);
    let row = arrays.next_array(u32::from_le_bytes);
    let name = arrays.next_array(u32::from_le_bytes);
    let stands_for = arrays.next_array(u32::from_le_bytes);
    let messages = arrays.next_array(u32::from_le_bytes);
    let beat_epoch = arrays.next_array(u32::from_le_bytes);
    let depth = arrays.next_array(u16::from_le_bytes);
    let tick_counts = arrays.next_array(u8::from_le_bytes);
    let marks = arrays.next_array(u8::from_le_bytes);
    arrays.all_are_read();
    (0..stretch.block_count as usize)
        .map(|at| {
            let is_on_a_tick = !tick[at].is_nan();
            assert_eq!(
                (tick_counts[at], beat_epoch[at]),
                if is_on_a_tick { (1, 2) } else { (0, 0) }
            );
            BlockAnswered {
                row: &stretch.rows[row[at] as usize].name,
                name: &stretch.names[name[at] as usize],
                from_ns: began[at],
                lasted_ns: lasted[at],
                tick: is_on_a_tick.then_some(tick[at]),
                stands_for: stands_for[at],
                messages: messages[at],
                depth: depth[at],
                marks: marks[at],
            }
        })
        .collect()
}

/// Each line's `[after_ns, lowest, highest, last]` and how many numbers it is.
fn lines_answered(stretch: &StretchOfARecording) -> Vec<([f64; 4], u32)> {
    let mut arrays = ArraysOfAnAnswer {
        unread: &stretch.lines,
        count: stretch.line_count as usize,
    };
    let numbers: [Vec<f64>; 4] = std::array::from_fn(|_| arrays.next_array(f64::from_le_bytes));
    let row = arrays.next_array(u32::from_le_bytes);
    let stands_for = arrays.next_array(u32::from_le_bytes);
    arrays.all_are_read();
    (0..stretch.line_count as usize)
        .map(|at| {
            let kind = stretch.rows[row[at] as usize].kind;
            assert_eq!(kind, KindOfARecordedRow::Value);
            (
                std::array::from_fn(|which| numbers[which][at]),
                stands_for[at],
            )
        })
        .collect()
}

#[test]
fn blocks_thinner_than_a_pixel_are_one_named_for_the_longest() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(1), 100, 110),
            a_run(0, beat(2), 120, 160),
            a_run(0, beat(3), 170, 175),
            // As long as a pixel, so by itself.
            a_run(0, beat(4), 180, 280),
            a_run(0, beat(5), 290, 295),
            a_block_or_value("quick", beat(2), 121, lasting(2, HowABlockEnded::Finished)),
            a_block_or_value("spike", beat(2), 125, lasting(9, HowABlockEnded::Finished)),
            a_block_or_value("raises", beat(2), 140, lasting(1, HowABlockEnded::Raised)),
        ],
        1_000,
    );
    let drawn = stretch_in(
        &recording,
        StretchAskedFor {
            pixels: Some(10),
            ..StretchAskedFor::default()
        },
    )
    .unwrap();

    assert_eq!((drawn.from_ns, drawn.to_ns), (0, 1_000));
    let run = |from_ns, lasted_ns, tick, stands_for| BlockAnswered {
        row: "stage/node 0",
        name: "stage/node 0",
        from_ns,
        lasted_ns,
        tick: Some(tick),
        stands_for,
        messages: 0,
        depth: 0,
        marks: 0,
    };
    assert_eq!(
        blocks_answered(&drawn),
        [
            run(100.0, 75.0, 2.0, 3),
            run(180.0, 100.0, 4.0, 1),
            run(290.0, 5.0, 5.0, 1),
            BlockAnswered {
                row: "blocks",
                name: "spike",
                from_ns: 121.0,
                lasted_ns: 20.0,
                tick: Some(2.0),
                stands_for: 3,
                messages: 0,
                depth: 0,
                marks: MARK_OF_A_BLOCK_THAT_RAISED,
            },
        ]
    );
}

#[test]
fn messages_lost_in_one_pixel_are_counted_together() {
    let recording = a_recording_of(
        &[
            messages_lost(4, 10),
            messages_lost(3, 20),
            messages_lost(1, 150),
        ],
        1_000,
    );
    let drawn = stretch_in(
        &recording,
        StretchAskedFor {
            pixels: Some(10),
            ..StretchAskedFor::default()
        },
    )
    .unwrap();
    let counted: Vec<_> = blocks_answered(&drawn)
        .iter()
        .map(|block| (block.messages, block.stands_for, block.marks))
        .collect();
    assert_eq!(counted, [(7, 2, MARK_OF_A_POINT), (1, 1, MARK_OF_A_POINT)]);
}

#[test]
fn a_tick_is_answered_with_each_of_its_blocks_by_itself() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(1), 0, 10),
            a_run(0, beat(2), 20, 30),
            a_block_or_value("around", beat(2), 21, lasting(5, HowABlockEnded::Finished)),
            a_block_or_value("inside", beat(2), 22, lasting(1, HowABlockEnded::Finished)),
            a_block_or_value("on none", None, 22, lasting(1, HowABlockEnded::Finished)),
            a_block_or_value("tokens", beat(2), 23, BlockOrValue::Value(1.0)),
            a_run(1, beat(2), 32, 33),
        ],
        1_000,
    );
    let of_the_tick = stretch_in(
        &recording,
        StretchAskedFor {
            tick: Some(2),
            ..StretchAskedFor::default()
        },
    )
    .unwrap();
    let rows_names_and_depths: Vec<_> = blocks_answered(&of_the_tick)
        .into_iter()
        .inspect(|block| assert_eq!((block.tick, block.stands_for), (Some(2.0), 1)))
        .map(|block| (block.row.to_owned(), block.name.to_owned(), block.depth))
        .collect();
    assert_eq!(
        rows_names_and_depths,
        [
            ("stage/node 0", "stage/node 0", 0),
            ("blocks", "around", 0),
            ("blocks", "inside", 1),
            ("stage/node 1", "stage/node 1", 0),
        ]
        .map(|(row, name, depth)| (row.to_owned(), name.to_owned(), depth))
    );
    assert_eq!(of_the_tick.line_count, 0);
}

#[test]
fn a_stretch_holds_what_reaches_into_it_and_the_number_that_stands_as_it_begins() {
    let value =
        |at_ns, number| a_block_or_value("tokens", None, at_ns, BlockOrValue::Value(number));
    let recording = a_recording_of(
        &[
            a_run(0, beat(1), 0, 99),
            a_run(0, beat(2), 100, 210),
            a_run(0, beat(3), 299, 400),
            a_run(0, beat(4), 401, 500),
            value(10, 7.0),
            value(150, 5.0),
            value(200, 1.0),
            value(205, 9.0),
            value(209, 3.0),
            value(301, 4.0),
        ],
        1_000,
    );
    let drawn = stretch_in(
        &recording,
        StretchAskedFor {
            from_ns: Some(200),
            to_ns: Some(300),
            pixels: Some(10),
            ..StretchAskedFor::default()
        },
    )
    .unwrap();
    assert_eq!(drawn.recording_lasted_ns, 1_000);
    let ticks: Vec<_> = blocks_answered(&drawn)
        .iter()
        .map(|block| block.tick)
        .collect();
    assert_eq!(ticks, [Some(2.0), Some(3.0)]);
    assert_eq!(
        lines_answered(&drawn),
        [([150.0, 5.0, 5.0, 5.0], 1), ([200.0, 1.0, 9.0, 3.0], 3)]
    );
}

#[test]
fn a_stretch_that_cannot_be_drawn_is_refused_saying_why() {
    let recording = a_recording_of(&[a_run(0, None, 0, 1)], 1_000);
    let refusal = |asked_for| stretch_in(&recording, asked_for).unwrap_err().to_string();
    let backward = refusal(StretchAskedFor {
        from_ns: Some(2_000),
        ..StretchAskedFor::default()
    });
    assert!(backward.contains("ends before it begins"), "{backward}");
    let of_no_width = refusal(StretchAskedFor {
        pixels: Some(0),
        ..StretchAskedFor::default()
    });
    assert!(of_no_width.contains("at least 1 pixel"), "{of_no_width}");
}

#[test]
fn a_recording_damaged_from_a_newer_version_or_gone_is_refused_saying_which() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let recording = started.recording_id.as_str();
    let stretch_or_refusal =
        |recordings: &crate::core::performance_recording::PerformanceRecordingsOfThisRuntime| {
            recordings
                .saved()
                .unwrap()
                .stretch_of(recording, StretchAskedFor::default())
                .map_err(|refusal| refusal.to_string())
        };
    let under_way = stretch_or_refusal(&recordings).unwrap_err();
    assert!(under_way.contains("under way"), "{under_way}");
    let saved = recordings.stop_the_recording(recording).unwrap();
    let whole = std::fs::read(&saved.path).unwrap();

    std::fs::write(&saved.path, &whole[..whole.len() - 1]).unwrap();
    let damaged = stretch_or_refusal(&recordings).unwrap_err();
    assert!(damaged.contains("is damaged"), "{damaged}");
    std::fs::write(&saved.path, &whole).unwrap();
    assert_eq!(stretch_or_refusal(&recordings).unwrap().rows.len(), 1);

    let facts_path = saved
        .path
        .with_file_name(format!("{recording}.recording.json"));
    let facts_kept: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&facts_path).unwrap()).unwrap();
    let mut facts = facts_kept.clone();
    facts["form"] = u32::MAX.into();
    facts["runtime_version"] = "99.0.0".into();
    facts["began_at_unix_ms"] = "said another way".into();
    std::fs::write(&facts_path, facts.to_string()).unwrap();
    let by_an_older_runtime = recordings_saved_in(state_directory.path());
    let newer = stretch_or_refusal(&by_an_older_runtime).unwrap_err();
    assert!(
        newer.contains("newer version") && newer.contains("99.0.0"),
        "{newer}"
    );
    let mut facts = facts_kept;
    facts.as_object_mut().unwrap().remove("form");
    std::fs::write(&facts_path, facts.to_string()).unwrap();
    stretch_or_refusal(&by_an_older_runtime).unwrap();

    by_an_older_runtime
        .saved()
        .unwrap()
        .delete(recording)
        .unwrap();
    let gone = stretch_or_refusal(&by_an_older_runtime).unwrap_err();
    assert!(gone.contains("there is no recording"), "{gone}");
}
