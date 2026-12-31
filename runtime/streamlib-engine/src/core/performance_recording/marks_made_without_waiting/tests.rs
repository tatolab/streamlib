// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use streamlib_ipc_types::{BlocksAndValuesOfOneNameBoardEntry, BlocksOfOneNameInOneSecond};
use streamlib_runtime_client_contract::local_api_wire_contract::KindOfARecordedRow;

use super::*;
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::execution::continuous_schedule::{WhatTheTickCounts, run_on_a_tick};
use crate::core::live_performance::{NANOSECONDS_IN_A_SECOND, the_end_of_the_second_last_ended_by};
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::recording_read_into_memory::{
    WhereAFileMayStop, read_a_recording_into_memory,
};
use crate::core::performance_recording::tests::{
    KeepsNothing, SliceOfAFile, a_project_clock_on_a_board_its_helpers_read, recordings_saved_in,
    slices_of_the_file_at, the_show,
};
use crate::iceoryx2::{
    HelperProcessLossCountBoardWriter, WhoseBlockItIs,
    a_loss_count_board_and_its_helpers_writer_for_this_test_process,
};

const RECORDED: bool = true;
const A_MILLISECOND: Duration = Duration::from_millis(1);

/// A recording of the node "speaker", which has a process of its own, during which `marked` marked
/// on its board, and where it is kept.
struct SavedRecordingOfTheSpeaker {
    _state_directory: tempfile::TempDir,
    path: std::path::PathBuf,
    events_lost: u64,
}

fn a_saved_recording_of(
    marked: impl FnOnce(&HelperProcessLossCountBoardWriter, &ProjectClock),
) -> SavedRecordingOfTheSpeaker {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let (project_clock, _clock_board) = a_project_clock_on_a_board_its_helpers_read();
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"speaker".into(), None, "speaker");
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorder.take_the_work_of_the_node_off(row, &board);
    writer.start_taking_the_marks_made_without_waiting(ProjectClock::starting_now(
        ProjectClockSpec::real(),
    ));
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    marked(&writer, &project_clock);
    // Longer than its thread lets marks gather.
    std::thread::sleep(100 * A_MILLISECOND);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    SavedRecordingOfTheSpeaker {
        path: saved.path,
        events_lost: saved.events_lost,
        _state_directory: state_directory,
    }
}

/// The slices of [`a_saved_recording_of`] what `marked` marked, none of them lost.
fn a_recording_of(
    marked: impl FnOnce(&HelperProcessLossCountBoardWriter, &ProjectClock),
) -> Vec<SliceOfAFile> {
    let saved = a_saved_recording_of(marked);
    assert_eq!(saved.events_lost, 0);
    slices_of_the_file_at(&saved.path)
}

fn the_slice<'slices>(slices: &'slices [SliceOfAFile], name: &str) -> &'slices SliceOfAFile {
    let named: Vec<_> = slices.iter().filter(|slice| slice.name == name).collect();
    assert_eq!(named.len(), 1, "one slice is named {name}: {slices:#?}");
    named[0]
}

fn is_inside(inner: &SliceOfAFile, outer: &SliceOfAFile) -> bool {
    outer.track_name == inner.track_name
        && outer.began_at_ns < inner.began_at_ns
        && inner.began_at_ns + inner.lasts_ns <= outer.began_at_ns + outer.lasts_ns
}

#[test]
fn blocks_and_a_value_marked_on_a_thread_of_its_own_are_drawn_under_the_node_as_it_made_them() {
    let slices = a_recording_of(|writer, _| {
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let outer = writer.begin_a_block_without_waiting(b"fill the device", true);
                std::thread::sleep(A_MILLISECOND);
                let inner = writer.begin_a_block_without_waiting(b"convert", true);
                writer.write_a_value_without_waiting(b"samples waiting", 480.5, RECORDED);
                writer.write_a_value_without_waiting(b"samples waiting", f64::NAN, RECORDED);
                std::thread::sleep(2 * A_MILLISECOND);
                writer.finish_a_block_without_waiting(inner.unwrap(), true, RECORDED);
                writer.finish_a_block_without_waiting(outer.unwrap(), false, RECORDED);
            });
        });
    });

    let (outer, inner) = (
        the_slice(&slices, "fill the device"),
        the_slice(&slices, "convert"),
    );
    assert!(is_inside(inner, outer), "{inner:?} in {outer:?}");
    for block in [outer, inner] {
        assert_eq!(block.under_the_track.as_deref(), Some("speaker"));
        assert_eq!(block.fact("thread_processor_time_ns").is_some(), cfg!(unix));
    }
    assert!((2_000_000..100_000_000).contains(&inner.lasts_ns));
    assert_eq!(
        (outer.fact("raised"), inner.fact("raised")),
        (None, Some("1"))
    );
    assert_eq!(the_slice(&slices, "480.5").track_name, "samples waiting");
    assert_eq!(
        slices
            .iter()
            .filter(|slice| slice.track_name == "samples waiting")
            .count(),
        1,
        "a value that is not a number is left out"
    );
}

/// A node's Python calls into its native code inside a block of its own.
#[test]
fn a_block_marked_inside_one_begun_any_other_way_on_its_thread_is_drawn_inside_it() {
    let slices = a_recording_of(|writer, project_clock| {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        for _ in 0..20 {
            let outer = writer.begin_a_block_of_its_node(
                "call the module".into(),
                whose,
                None,
                project_clock,
                true,
            );
            std::thread::sleep(A_MILLISECOND);
            let inner = writer.begin_a_block_without_waiting(b"in the module", true);
            writer.finish_a_block_without_waiting(inner.unwrap(), false, RECORDED);
            writer.finish_a_block_of_its_node(outer, false, project_clock);
        }
    });

    let named =
        |name: &str| -> Vec<_> { slices.iter().filter(|slice| slice.name == name).collect() };
    let (outer, inner) = (named("call the module"), named("in the module"));
    assert_eq!((outer.len(), inner.len()), (20, 20));
    for (inner, outer) in inner.into_iter().zip(outer) {
        assert!(is_inside(inner, outer), "{inner:?} in {outer:?}");
    }
}

/// The blocks of `of_each_name` that finished in the second under way or the one before it.
fn blocks_timed(
    of_each_name: &[BlocksAndValuesOfOneNameBoardEntry],
) -> Vec<BlocksOfOneNameInOneSecond> {
    let last_ended_at_ns = the_end_of_the_second_last_ended_by(MediaClock::now().as_nanos() as u64);
    [last_ended_at_ns, last_ended_at_ns + NANOSECONDS_IN_A_SECOND]
        .into_iter()
        .flat_map(|second_end_ns| {
            of_each_name.iter().filter_map(move |of_one_name| {
                of_one_name
                    .in_the_second_that_ended_at(second_end_ns)
                    .copied()
            })
        })
        .collect()
}

#[test]
fn a_block_of_a_project_that_is_not_recorded_is_a_timing_of_the_node_alone() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    writer.start_taking_the_marks_made_without_waiting(ProjectClock::starting_now(
        ProjectClockSpec::real(),
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while blocks_timed(&board.blocks_and_values_of_each_name()).is_empty() {
        assert!(std::time::Instant::now() < deadline, "no block was timed");
        let block = writer.begin_a_block_without_waiting(b"fill the device", false);
        std::thread::sleep(A_MILLISECOND);
        writer.finish_a_block_without_waiting(block.unwrap(), false, RECORDED);
        writer.write_what_each_name_came_to();
    }

    let of_each_name = board.blocks_and_values_of_each_name();
    assert_eq!(
        of_each_name[0].name_written().as_deref(),
        Some("fill the device")
    );
    let timed = blocks_timed(&of_each_name)[0];
    assert!(timed.longest_ns >= 1_000_000, "{timed:?}");
    assert_eq!(board.blocks_and_values_written(), 0);
}

#[test]
fn a_thread_marking_without_pause_keeps_no_other_from_beginning_and_finishing_a_block() {
    let (_board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    writer.start_taking_the_marks_made_without_waiting(ProjectClock::starting_now(
        ProjectClockSpec::real(),
    ));
    let finished = AtomicBool::new(false);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                    writer.write_a_value_without_waiting(b"samples waiting", 480.0, RECORDED);
                }
            });
        }
        for _ in 0..50 {
            let whose = WhoseBlockItIs::TheNodesOwnCode;
            let block = writer.begin_a_block_of_its_node(
                "beside it".into(),
                whose,
                None,
                &project_clock,
                RECORDED,
            );
            writer.finish_a_block_of_its_node(block, false, &project_clock);
        }
        finished.store(true, Ordering::Relaxed);
    });
    assert!(std::time::Instant::now() < deadline);
}

#[test]
fn those_left_out_for_want_of_room_are_counted_lost_in_the_recording() {
    let left_out = Cell::new(0);
    let saved = a_saved_recording_of(|writer, _| {
        for _ in 0..3 * MARKS_THERE_IS_ROOM_FOR {
            let never_finished = writer.begin_a_block_without_waiting(b"step", RECORDED);
            left_out.set(left_out.get() + u64::from(never_finished.is_none()));
        }
    });
    assert!(left_out.get() >= 2 * MARKS_THERE_IS_ROOM_FOR as u64);
    assert_eq!(saved.events_lost, left_out.get());

    let recording = read_a_recording_into_memory(&saved.path, WhereAFileMayStop::AtItsEnd).unwrap();
    let events_lost = recording
        .rows
        .iter()
        .find(|row| row.kind == KindOfARecordedRow::EventsLost)
        .expect("the recording says when events were lost");
    let [stretches] = &events_lost.blocks_by_depth[..] else {
        panic!("no stretch overlaps another: {events_lost:?}");
    };
    assert_eq!(
        stretches
            .iter()
            .map(|stretch| u64::from(stretch.messages))
            .sum::<u64>(),
        left_out.get()
    );
    assert!(stretches.iter().all(|stretch| {
        stretch.lasted_ns > 0 && stretch.ended_after_ns() <= recording.lasted_ns
    }));
}

/// The tick is read where a thread local holds it, which another thread's first touch allocates.
#[test]
fn a_mark_has_the_tick_of_the_run_on_the_thread_that_runs_the_node_alone() {
    let marks = MarksMadeWithoutWaiting::default();
    let tick = TickOfARun {
        index: 7,
        pace_ns: 0,
        dt_ns: 0,
        ticks_skipped: 0,
        counts: WhatTheTickCounts::TheProjectsBeat,
    };
    let tick_of_a_value_reported = || {
        marks.report_a_value(b"samples waiting", 480.0, RECORDED);
        match marks.waiting.pop() {
            Some(Mark::Value { tick, .. }) => tick,
            other => panic!("a value is waiting, not {other:?}"),
        }
    };
    run_on_a_tick(tick, || {
        assert_eq!(tick_of_a_value_reported(), None);
        marks.note_this_thread_runs_the_node();
        assert_eq!(tick_of_a_value_reported(), Some(tick));
    });
    assert_eq!(tick_of_a_value_reported(), None);
}

/// Held here is what the thread taking marks holds, which this same thread could not take again.
#[test]
fn a_mark_is_made_while_others_are_being_taken() {
    let marks = MarksMadeWithoutWaiting::default();
    let _being_taken = marks.under_way.lock();

    let block = marks.begin_a_block(b"fill the device", true).unwrap();
    marks.report_a_value(b"samples waiting", 480.0, RECORDED);
    marks.finish_a_block(block, false, RECORDED);

    assert_eq!(marks.waiting.len(), 3);
}

#[test]
fn marks_past_the_room_there_is_are_left_out_and_every_block_begun_still_finishes() {
    let marks = MarksMadeWithoutWaiting::default();
    let blocks_and_values = BlocksAndValuesOfANode::default();
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let blocks_there_is_room_for = MARKS_THERE_IS_ROOM_FOR / 2;
    for round in 1..=2 {
        let begun: Vec<_> = std::iter::from_fn(|| marks.begin_a_block(b"step", true)).collect();
        marks.report_a_value(b"left out", 1.0, RECORDED);
        for block in begun.iter().rev() {
            marks.finish_a_block(*block, false, RECORDED);
        }
        marks.finish_a_block(begun[0], false, RECORDED);

        assert_eq!(begun.len(), blocks_there_is_room_for);
        assert_eq!(marks.take_how_many_were_left_out(), 2);
        assert_eq!(marks.waiting.len(), MARKS_THERE_IS_ROOM_FOR);
        assert!(marks.take_those_waiting(&blocks_and_values, &project_clock, &KeepsNothing));
        assert_eq!(
            blocks_timed(&blocks_and_values.of_each_name())
                .iter()
                .map(|timed| timed.blocks)
                .sum::<u64>(),
            (round * blocks_there_is_room_for) as u64
        );
        assert!(marks.under_way.lock().is_empty());
        assert_eq!(marks.places_spoken_for.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn a_name_is_as_much_of_it_as_fits_whatever_its_bytes() {
    let of = |name: &[u8]| NameOfAMark::of(name).text().into_owned();
    let long = "é".repeat(40);
    assert_eq!(of(long.as_bytes()), "é".repeat(32));
    assert_eq!(
        of(format!("a{long}").as_bytes()),
        format!("a{}", "é".repeat(31))
    );
    assert_eq!(of(b"not \xff text"), "not \u{fffd} text");
    assert_eq!(of(b""), "");
}
