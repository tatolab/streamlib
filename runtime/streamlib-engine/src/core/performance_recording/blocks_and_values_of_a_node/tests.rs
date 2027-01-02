// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::execution::continuous_schedule::run_on_a_tick;
use crate::core::performance_recording::tests::{
    KeepsNothing, SliceOfAFile, a_project_clock_on_a_board_its_helpers_read, beat_tick,
    recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::performance_recording::{
    PerformanceRecorderOfOneProject, TakesTheBlocksAndValuesOfARow,
};
use crate::iceoryx2::a_loss_count_board_and_its_helpers_writer_for_this_test_process;

const A_MILLISECOND: Duration = Duration::from_millis(1);

/// What a node of `row` in this process marks while its project is recorded.
struct MarksOfARow<'recorder> {
    blocks_and_values: BlocksAndValuesOfANode,
    project_clock: ProjectClock,
    goes_to: TakesTheBlocksAndValuesOfARow<'recorder>,
}

impl<'recorder> MarksOfARow<'recorder> {
    fn of(recorder: &'recorder PerformanceRecorderOfOneProject, node: &str) -> Self {
        Self {
            blocks_and_values: BlocksAndValuesOfANode::default(),
            project_clock: ProjectClock::starting_now(ProjectClockSpec::real()),
            goes_to: TakesTheBlocksAndValuesOfARow {
                recorder,
                row: recorder.row_of_the_node(&node.into(), None, node),
            },
        }
    }

    fn begin(&self, name: &str, async_task: Option<u64>) -> BlockUnderWay {
        std::thread::sleep(A_MILLISECOND);
        self.blocks_and_values.begin_a_block(
            name.into(),
            WhoseBlockItIs::TheNodesOwnCode,
            async_task,
            &self.project_clock,
            &self.goes_to,
            self.goes_to.recorder.a_recording_is_under_way(),
        )
    }

    fn finish(&self, block: BlockUnderWay, raised: bool) {
        std::thread::sleep(A_MILLISECOND);
        self.blocks_and_values
            .finish_a_block(block, raised, &self.goes_to);
    }

    fn report(&self, name: &str, value: f64) {
        self.blocks_and_values.report_a_value(
            name,
            value,
            &self.project_clock,
            &self.goes_to,
            self.goes_to.recorder.a_recording_is_under_way(),
        );
    }
}

/// The slices of the file of a recording during which the node "find" marked `marked`.
fn a_recording_of(marked: impl FnOnce(&MarksOfARow<'_>)) -> Vec<SliceOfAFile> {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    marked(&MarksOfARow::of(&recorder, "find"));
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert_eq!(saved.events_lost, 0);
    slices_of_the_file_at(&saved.path)
}

fn the_slice<'slices>(slices: &'slices [SliceOfAFile], name: &str) -> &'slices SliceOfAFile {
    let named: Vec<_> = slices.iter().filter(|slice| slice.name == name).collect();
    assert_eq!(named.len(), 1, "one slice is named {name}: {slices:#?}");
    named[0]
}

fn is_inside(inner: &SliceOfAFile, outer: &SliceOfAFile) -> bool {
    outer.began_at_ns < inner.began_at_ns
        && inner.began_at_ns + inner.lasts_ns <= outer.began_at_ns + outer.lasts_ns
}

#[test]
fn a_block_inside_another_is_drawn_inside_it_with_its_tick_and_one_that_raised_is_marked() {
    let slices = a_recording_of(|marks| {
        run_on_a_tick(beat_tick(7), || {
            let outer = marks.begin("find people", None);
            let inner = marks.begin("run the model", None);
            marks.finish(inner, true);
            marks.finish(outer, false);
        });
        marks.report("people", 2.0);
        marks.report("people", 0.5);
        marks.report("people", f64::NAN);
    });

    let (outer, inner) = (
        the_slice(&slices, "find people"),
        the_slice(&slices, "run the model"),
    );
    assert!(is_inside(inner, outer), "{inner:?} in {outer:?}");
    for block in [outer, inner] {
        assert_eq!(block.track_name, "blocks");
        assert_eq!(block.under_the_track.as_deref(), Some("find"));
        assert_eq!(block.fact("tick"), Some("7"));
        assert_eq!(block.fact("thread_processor_time_ns").is_some(), cfg!(unix));
    }
    assert_eq!(
        (outer.fact("raised"), inner.fact("raised")),
        (None, Some("1"))
    );
    let people: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "people")
        .collect();
    assert_eq!(
        people
            .iter()
            .map(|value| (value.name.as_str(), value.under_the_track.as_deref()))
            .collect::<Vec<_>>(),
        [("2", Some("values")), ("0.5", Some("values"))],
        "a value that is not a number is left out"
    );
}

/// Blocks a recording cannot nest: two async tasks' that overlap on one thread, and two on one
/// thread where the outer finishes first.
#[test]
fn blocks_that_overlap_are_each_on_a_track_of_their_own() {
    #[derive(Default)]
    struct Lanes(Mutex<Vec<(String, u32, Option<u64>)>>);
    impl TakesTheBlocksAndValuesOfANode for Lanes {
        fn take(&self, _: u32, name: &Arc<str>, finished: FinishedBlockOrValue) {
            let BlockOrValue::Block {
                lane,
                thread_processor_time_ns,
                ..
            } = finished.what
            else {
                panic!("a block")
            };
            self.0
                .lock()
                .push((name.to_string(), lane, thread_processor_time_ns));
        }
    }
    let node = BlocksAndValuesOfANode::default();
    let clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let lanes = Lanes::default();
    let begin = |name: &'static str, task| {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        node.begin_a_block(name.into(), whose, task, &clock, &lanes, true)
    };

    let first_task = begin("first task", Some(1));
    let second_task = begin("second task", Some(2));
    node.finish_a_block(first_task, false, &lanes);
    node.finish_a_block(second_task, false, &lanes);
    let outer = begin("outer", None);
    let inner = begin("inner", None);
    node.finish_a_block(outer, false, &lanes);
    node.finish_a_block(inner, false, &lanes);
    std::thread::sleep(A_MILLISECOND);
    let after = begin("after", None);
    node.finish_a_block(after, false, &lanes);

    let taken = std::mem::take(&mut *lanes.0.lock());
    let lane_of = |name: &str| taken.iter().find(|block| block.0 == name).unwrap().1;
    assert_ne!(lane_of("first task"), lane_of("second task"));
    assert_ne!(lane_of("outer"), lane_of("inner"));
    assert_eq!(lane_of("after"), 0, "a lane given back is used again");
    for (name, _, processor_time_ns) in &taken {
        assert!(
            !name.ends_with("task") || processor_time_ns.is_none(),
            "a task shares its thread, so its processor time is not known"
        );
    }
}

/// On a clock too coarse to tell them apart, a block inside another still finishes no later than
/// it, and the next one on the lane begins no earlier than either finished.
#[test]
fn blocks_within_one_reading_of_the_clock_still_nest_and_follow_each_other_on_one_lane() {
    let mut lanes = NamesLanesAndPlaces::default();
    let runs_on = WhatRunsABlock::AsyncTask(1);
    let whose = WhoseBlockItIs::TheNodesOwnCode;
    let now_ns = 5_000;
    let mut last_finished_at_ns = 0;
    for pair in 0..10 {
        let (outer, inner) = (2 * pair, 2 * pair + 1);
        let (lane, outer_began_at_ns) = lanes.lane_of_a_block_begun(outer, runs_on, now_ns);
        let (inner_lane, inner_began_at_ns) = lanes.lane_of_a_block_begun(inner, runs_on, now_ns);
        assert_eq!((lane, inner_lane), (0, 0));
        assert!(last_finished_at_ns <= outer_began_at_ns && outer_began_at_ns < inner_began_at_ns);
        let mut finished_at_ns = |block, began_at_ns| {
            lanes
                .lane_of_the_block_finished(block, whose, runs_on, began_at_ns, now_ns)
                .finished_at_ns
        };
        let inner_finished_at_ns = finished_at_ns(inner, inner_began_at_ns);
        let outer_finished_at_ns = finished_at_ns(outer, outer_began_at_ns);
        assert!(
            inner_began_at_ns <= inner_finished_at_ns
                && inner_finished_at_ns <= outer_finished_at_ns
        );
        last_finished_at_ns = outer_finished_at_ns;
    }
}

#[test]
fn a_name_is_recorded_as_clean_text_that_fits_whatever_a_node_gave() {
    let recorded = |name: &str| name_as_recorded(name.into()).into_owned();
    assert_eq!(recorded("find people"), "find people");
    assert_eq!(recorded(""), "unnamed");
    assert_eq!(recorded("\0"), "unnamed");
    assert_eq!(recorded("a\0b"), "ab");
    assert_eq!(recorded(&format!("{}é", "x".repeat(63))), "x".repeat(63));
    assert_eq!(recorded(&"y".repeat(10_000)), "y".repeat(64));
}

#[test]
fn names_past_the_most_a_node_may_use_share_one_that_counts_what_was_reported() {
    let slices = a_recording_of(|marks| {
        for name in 0..NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS {
            marks.report(&format!("value {name}"), 1.0);
        }
        marks.report("one too many", 70.0);
        marks.report("another", 80.0);
        marks.report("value 3", 5.0);
    });
    let on = |track: &str| -> Vec<&str> {
        slices
            .iter()
            .filter(|slice| slice.track_name == track)
            .map(|slice| slice.name.as_str())
            .collect()
    };
    assert_eq!(on(OTHER_NAMES), ["1", "2"]);
    assert_eq!(on("value 3"), ["1", "5"]);
    assert!(on("one too many").is_empty());
}

/// A helper's blocks reach the recording with their names, one it died in drawn up to then.
#[test]
fn a_helpers_blocks_and_values_are_recorded_and_the_one_it_died_in_is_marked() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let (project_clock, _clock_board) = a_project_clock_on_a_board_its_helpers_read();
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"find".into(), None, "find");
    let (board, writer, helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorder.take_the_work_of_the_node_off(row, &board);
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let begin = |name: &'static str| {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        writer.begin_a_block_of_its_node(name.into(), whose, None, &*project_clock, true)
    };

    let outer = begin("find people");
    std::thread::sleep(A_MILLISECOND);
    let inner = begin("run the model");
    writer.finish_a_block_of_its_node(inner, true, &*project_clock);
    writer.write_a_value_of_its_node("people", 2.5, &*project_clock, true);
    let _never_finished = begin("crash");
    std::thread::sleep(A_MILLISECOND);
    drop(outer);
    drop((writer, helper_node));
    board.note_its_helper_ended();
    std::thread::sleep(100 * A_MILLISECOND);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();

    assert_eq!((saved.events_recorded, saved.events_lost), (4, 0));
    let slices = slices_of_the_file_at(&saved.path);
    let (outer, inner, crash) = (
        the_slice(&slices, "find people"),
        the_slice(&slices, "run the model"),
        the_slice(&slices, "crash"),
    );
    assert_eq!(inner.fact("raised"), Some("1"));
    assert_eq!(inner.fact("its_process_died"), None);
    for died_in in [outer, crash] {
        assert_eq!(died_in.fact("its_process_died"), Some("1"));
        assert_eq!(died_in.under_the_track.as_deref(), Some("find"));
        assert!(
            (1_000_000..100_000_000).contains(&died_in.lasts_ns),
            "drawn up to when the helper ended, not to when the recording did: {died_in:?}"
        );
    }
    assert_eq!(the_slice(&slices, "2.5").track_name, "people");

    let next = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let next = recordings.stop_the_recording(&next.recording_id).unwrap();
    assert_eq!(
        (next.events_recorded, next.events_lost),
        (0, 0),
        "what the helper died in is in one recording alone"
    );
}

/// A block is in a recording that holds both its ends, and in no other.
#[test]
fn a_block_under_way_as_a_recording_starts_or_stops_is_left_out_of_it() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let marks = MarksOfARow::of(&recorder, "find");
    let start = || {
        recordings
            .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
            .unwrap()
            .recording_id
    };

    let begun_before = marks.begin("begun before", None);
    std::thread::sleep(A_MILLISECOND);
    let recording = start();
    marks.finish(begun_before, false);
    let whole = marks.begin("whole", None);
    marks.finish(whole, false);
    let still_under_way = marks.begin("still under way", None);
    let saved = recordings.stop_the_recording(&recording).unwrap();
    marks.finish(still_under_way, false);

    assert_eq!((saved.events_recorded, saved.events_lost), (1, 0));
    the_slice(&slices_of_the_file_at(&saved.path), "whole");
}

/// A board keeps a place for each block under way, up to the most it holds; those past it are
/// timed all the same, and a place given back is taken again.
#[test]
fn blocks_under_way_past_the_most_a_board_holds_are_still_timed() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let begin = || {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        writer.begin_a_block_of_its_node("step".into(), whose, None, &project_clock, true)
    };
    for _ in 0..2 {
        let nested = BLOCKS_UNDER_WAY_A_BOARD_HOLDS + 6;
        let mut under_way: Vec<_> = (0..nested).map(|_| begin()).collect();
        assert_eq!(
            board.blocks_under_way().count(),
            BLOCKS_UNDER_WAY_A_BOARD_HOLDS
        );
        let written_before = board.blocks_and_values_written();
        while let Some(innermost) = under_way.pop() {
            writer.finish_a_block_of_its_node(innermost, false, &project_clock);
        }
        assert_eq!(
            board.blocks_and_values_written() - written_before,
            nested as u64
        );
        assert_eq!(board.blocks_under_way().count(), 0);
    }
}

#[test]
fn a_tight_loop_of_blocks_waits_for_nothing_and_those_the_recording_missed_are_counted() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let written = 10_000;
    for _ in 0..written {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        let block =
            writer.begin_a_block_of_its_node("step".into(), whose, None, &project_clock, true);
        writer.finish_a_block_of_its_node(block, false, &project_clock);
    }
    assert_eq!(board.blocks_and_values_written(), written);
    let (mut taken, mut read) = (0, 0);
    let overwritten = board.take_the_blocks_and_values_after(&mut taken, |block| {
        assert_eq!(
            board.name_of_a_block_or_value(block.name_number).as_deref(),
            Some("step")
        );
        read += 1;
    });
    assert_eq!((taken, read + overwritten), (written, written));
    assert!(
        read > 0 && overwritten > 0,
        "{read} read, {overwritten} not"
    );
    assert_eq!(board.blocks_under_way().count(), 0);
}

#[test]
fn a_block_or_value_a_helper_writes_reads_back_as_it_was() {
    let tick = Some(TickOfARecordedRun {
        index: -3,
        counts: WhatARecordedTickCounts::TheProjectsBeat,
        beat_epoch: 2,
    });
    for what in [
        BlockOrValue::Value(-0.25),
        BlockOrValue::Block {
            elapsed_ns: 7,
            thread_processor_time_ns: Some(0),
            ended: HowABlockEnded::Raised,
            lane: 3,
            request: Some(RequestToTheEngine {
                number: 77,
                bytes: 512,
            }),
        },
        BlockOrValue::Block {
            elapsed_ns: 7,
            thread_processor_time_ns: None,
            ended: HowABlockEnded::Finished,
            lane: 0,
            request: None,
        },
    ] {
        for tick in [tick, None] {
            let finished = FinishedBlockOrValue {
                at_ns: 5,
                tick,
                what,
            };
            assert_eq!(
                FinishedBlockOrValue::as_a_helper_wrote_it(&finished.as_a_helper_writes_it(9)),
                finished
            );
        }
    }
}

/// Fail-without-fix: say a block took all of its own time, and the step to make faster looks like
/// the one around it; count a node's steps only while it is recorded, and there are none to watch.
#[test]
fn each_name_tells_its_blocks_own_time_recorded_or_not() {
    let node = BlocksAndValuesOfANode::default();
    let thread = ThreadOfThisProcess::this_one();
    let at_ms = |ms: u64| MomentOfAThread {
        at_ns: ms * 1_000_000,
        thread,
        processor_time_ns: None,
    };
    let begin = |name: &'static str, whose, ms| {
        node.begin_a_block_run_by(None, || at_ms(ms), name.into(), whose, None, &KeepsNothing)
    };
    let finish = |block, raised, ms| {
        node.finish_a_block_marked_at(at_ms(ms), block, raised, &KeepsNothing);
    };
    let own = WhoseBlockItIs::TheNodesOwnCode;

    let whole = begin("whole", own, 100);
    let detect = begin("detect", own, 110);
    let model = begin("model", own, 120);
    finish(model, false, 150);
    finish(detect, false, 160);
    let interpreters = begin("garbage collection", WhoseBlockItIs::ItsInterpreter, 170);
    let inside_it = begin("model", own, 172);
    finish(inside_it, false, 173);
    finish(interpreters, false, 180);
    let raises = begin("write", own, 180);
    finish(raises, true, 185);
    finish(whole, false, 200);
    // As two generators read in turn hold theirs open.
    let whole = begin("reads two", own, 300);
    let first = begin("read", own, 301);
    let second = begin("read", own, 305);
    finish(first, false, 390);
    finish(second, false, 395);
    finish(whole, false, 400);

    let own_and_total_ms: Vec<_> = node
        .of_each_name()
        .iter()
        .map(|of_one_name| {
            let blocks = of_one_name.in_the_second_that_ended_at(1_000_000_000);
            (
                of_one_name.name_written().unwrap(),
                blocks.map(|blocks| (blocks.own_ns / 1_000_000, blocks.total_ns / 1_000_000)),
            )
        })
        .collect();
    assert_eq!(
        own_and_total_ms,
        [
            ("whole".to_owned(), Some((44, 100))),
            ("detect".to_owned(), Some((20, 50))),
            ("model".to_owned(), Some((31, 31))),
            ("garbage collection".to_owned(), None),
            ("write".to_owned(), None),
            ("reads two".to_owned(), Some((6, 100))),
            ("read".to_owned(), Some((179, 179))),
        ]
    );
}

/// Fail-without-fix: the first blocks of a second under way are read as all of it, or once left out
/// are never told.
#[test]
fn a_second_under_way_is_told_only_once_it_ended() {
    #[derive(Default)]
    struct Told(Mutex<Vec<BlocksAndValuesOfOneNameBoardEntry>>);
    impl TakesTheBlocksAndValuesOfANode for Told {
        fn take(&self, _: u32, _: &Arc<str>, _: FinishedBlockOrValue) {}
        fn keep_what_one_name_came_to(&self, _: u32, came_to: &BlocksAndValuesOfOneNameBoardEntry) {
            self.0.lock().push(*came_to);
        }
    }
    const SECOND: u64 = 1_000_000_000;
    let node = BlocksAndValuesOfANode::default();
    let told = Told::default();
    let blocks_told_by = |second_end_ns: u64| {
        node.tell_what_each_name_came_to(second_end_ns, &told);
        let newest = told.0.lock().pop()?;
        told.0.lock().clear();
        Some([5, 6].map(|ended| {
            newest
                .in_the_second_that_ended_at(ended * SECOND)
                .map_or(0, |second| second.blocks)
        }))
    };

    let finish_a_block_at = |at_ns| {
        node.add_a_time_the_node_reports("find", 1.0, at_ns, &told)
            .unwrap();
        told.0.lock().clear();
    };
    finish_a_block_at(5 * SECOND - 1);
    finish_a_block_at(5 * SECOND);
    assert_eq!(blocks_told_by(5 * SECOND), Some([1, 0]));
    finish_a_block_at(5 * SECOND + 1);
    assert_eq!(blocks_told_by(6 * SECOND), Some([1, 2]));
    assert_eq!(blocks_told_by(7 * SECOND), None, "nothing came to more");
}
