// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Mutex;
use std::time::Instant;

use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::subprocess_bridge_reader_and_escalate_workers::{
    AnAnswerMadeAfterTheGiveUp, QueuedEscalateRequest, answer_each_queued_request_in_order,
};
use crate::core::performance_recording::tests::{
    SliceOfAFile, a_project_clock_on_a_board_its_helpers_read, recordings_saved_in,
    slices_of_the_file_at, the_show,
};
use crate::iceoryx2::{
    FrameProgramDelta, RequestToTheEngine, WhoseBlockItIs,
    a_loss_count_board_and_its_helpers_writer_for_this_test_process,
};
use crate::vulkan::rhi::locked_recording_the_wait;
use streamlib_runtime_client_contract::local_api_wire_contract::KindOfARecordedRow;

const A_MILLISECOND: Duration = Duration::from_millis(1);

const WAITED_FOR_ITS_TURN: Duration = Duration::from_millis(7);

fn the_slice<'of>(slices: &'of [SliceOfAFile], track: &str, name: &str) -> &'of SliceOfAFile {
    slices
        .iter()
        .find(|slice| (slice.track_name.as_str(), slice.name.as_str()) == (track, name))
        .unwrap_or_else(|| panic!("no {name} on {track} in {slices:#?}"))
}

fn ends_at_ns(slice: &SliceOfAFile) -> u64 {
    slice.began_at_ns + slice.lasts_ns
}

/// Fail-without-fix: a node that waits for the engine has a block that is as long as it waited and
/// nothing that says what the engine did meanwhile, or that one of its threads waited for another.
#[test]
fn a_request_is_joined_to_its_handling_and_a_lock_waited_for_in_it_has_a_slice() {
    let directory = crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let (project_clock, _clock_board) = a_project_clock_on_a_board_its_helpers_read();
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"render-1".into(), None, "render");
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorder.take_the_work_of_the_node_off(row, &board);
    let (parent_end, _helper_end) = HelperProcessStream::pair().unwrap();
    let parent_side =
        ParentSideOfOneSubprocessBridgeSharedByItsThreads::over(parent_end, "render-1".to_owned())
            .unwrap()
            .recording_what_it_handles_with(Some(&recorder));
    let dispatch: EscalateRequestDispatch = {
        let recorder = Arc::clone(&recorder);
        let buffers = Arc::new(Mutex::new(()));
        Arc::new(move |_| {
            let (is_held_tx, is_held) = mpsc::channel();
            let held_by_another = Arc::clone(&buffers);
            let another = std::thread::spawn(move || {
                let _held = held_by_another.lock().unwrap();
                is_held_tx.send(()).unwrap();
                std::thread::sleep(5 * A_MILLISECOND);
            });
            is_held.recv().unwrap();
            naming_whose_work_this_thread_submits(
                Some(&recorder),
                || vec![("render-1".to_owned(), None)],
                || drop(locked_recording_the_wait("the node's buffers", &buffers)),
            );
            another.join().unwrap();
            Some(serde_json::json!({"rpc": "escalate_response", "request_id": "r-1"}))
        })
    };
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    std::thread::sleep(WAITED_FOR_ITS_TURN + A_MILLISECOND);

    let asked = writer.begin_a_block_of_its_node(
        "request refill_geometry_buffer".into(),
        WhoseBlockItIs::ARequestToTheEngine,
        None,
        &*project_clock,
        true,
    );
    answer_each_queued_request_in_order(
        "escalate worker",
        [QueuedEscalateRequest {
            request: serde_json::json!({"op": "refill_geometry_buffer", "request_id": "r-1"}),
            bytes: 300,
            asked_for_at: Instant::now().checked_sub(WAITED_FOR_ITS_TURN).unwrap(),
        }],
        &parent_side,
        &dispatch,
        AnAnswerMadeAfterTheGiveUp::IsWrittenLikeAnyOther,
    );
    let request = RequestToTheEngine::known_by("r-1", 300);
    writer.finish_a_block_of_its_node(asked.having_waited_on(request), false, &*project_clock);
    let delta = FrameProgramDelta {
        number_as_a_request: 77,
        arena_bytes_used: 64,
        ..FrameProgramDelta::zeroed()
    };
    parent_side.recorded_as_handling_a_tick(&delta, |is_answered| {
        is_answered();
        std::thread::sleep(2 * A_MILLISECOND);
    });
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();

    let slices = slices_of_the_file_at(&saved.path);
    let asked = the_slice(&slices, "blocks", "request refill_geometry_buffer");
    let handled = the_slice(&slices, "requests handled", "refill_geometry_buffer");
    let waited = the_slice(&slices, "waits for locks", "the node's buffers");
    for (slice, inside_of) in [(handled, asked), (waited, handled)] {
        assert!(
            inside_of.began_at_ns <= slice.began_at_ns
                && ends_at_ns(slice) <= ends_at_ns(inside_of),
            "{slice:?} is not inside of {inside_of:?}"
        );
        assert_eq!(slice.under_the_track.as_deref(), Some("render"));
    }
    assert_eq!(asked.arrows_out, [request.number()]);
    assert_eq!(handled.arrows_in, [request.number()]);
    assert_eq!(asked.fact("bytes"), Some("300"));
    assert_eq!(handled.fact("bytes"), Some("300"));
    let fact_ns = |slice: &SliceOfAFile, name: &str| -> u64 {
        slice
            .fact(name)
            .expect("the fact is there")
            .parse()
            .unwrap()
    };
    assert!(fact_ns(handled, "waited_for_its_turn_ns") >= WAITED_FOR_ITS_TURN.as_nanos() as u64);
    assert_eq!(handled.fact("answered_after_ns"), None);

    let tick = the_slice(&slices, "requests handled", "frame_program_tick");
    assert_eq!(tick.arrows_in, [77]);
    assert!(fact_ns(tick, "answered_after_ns") < tick.lasts_ns);

    let read = recordings
        .saved()
        .unwrap()
        .stretch_of(&started.recording_id, Default::default())
        .unwrap();
    let kinds: Vec<_> = read.rows.iter().map(|row| row.kind).collect();
    for kind in [
        KindOfARecordedRow::RequestsHandled,
        KindOfARecordedRow::WaitsForLocks,
    ] {
        assert!(kinds.contains(&kind), "{kind:?} is not among {kinds:?}");
    }
}
