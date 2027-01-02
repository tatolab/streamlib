// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_project_repository::ProjectTransactionAuthorKind;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    HowThreadsWereSeenOnTheirCores, WhyARecordingEndedOnTheWire,
};
use streamlib_runtime_client_contract::runtime_log_event::LogLevel;
use uuid::Uuid;

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::{
    BlockOrValue, FinishedBlockOrValue, FinishedBlockOrValueOfANode, HowABlockEnded,
    ProcessOfANodesBlocks,
};
use crate::core::performance_recording::finished_engine_work::{
    EngineWork, FinishedEngineWork, ThreadOfThisProcess,
};
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::finished_graphics_passes::{
    FinishedGraphicsPass, FinishedGraphicsPasses, QueueARecordedPassRanOn,
};
use crate::core::performance_recording::finished_node_run::{
    FinishedNodeRun, MeasuredNodeRun, TickOfARecordedRun, WhatARecordedTickCounts, WhereARunRan,
};
use crate::core::performance_recording::messages_of_a_node::{
    MarkedMessage, MarkedMessageOfANode, MessageOnItsLink, MessagesOfARun, WhatBecameOfAMessage,
};
use crate::core::performance_recording::moments_of_a_recording::{
    AuthorOfAMoment, MomentOfARecording, WhatHappenedAtAMoment,
};
use crate::core::performance_recording::perfetto_trace_encoding::{
    ClocksAsARecordingBegan, EndOfARecording, PerfettoTraceEncoder,
};
use crate::core::performance_recording::performance_recorder_of_one_project::{
    NodeAsItsProjectNamesIt, NodeOfARow, RowOfANodeInRecordings,
};
use crate::core::performance_recording::shader_builds_under_way::ShaderBuildOfARecording;
use crate::core::performance_recording::tests::the_show;
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

/// When the recordings here began, on the machine's clock.
const BEGAN_AT_NS: u64 = 5_000;
const NODE_ID: Uuid = Uuid::from_u128(7);
const RENDER: RowOfANodeInRecordings = RowOfANodeInRecordings(0);

/// The beat's tick `index`.
pub(in crate::core::performance_recording) fn beat(index: i64) -> Option<TickOfARecordedRun> {
    Some(TickOfARecordedRun {
        index,
        counts: WhatARecordedTickCounts::TheProjectsBeat,
        beat_epoch: 2,
    })
}

/// A run of the node of `row`, `from_ns` to `to_ns` after the recording began.
pub(in crate::core::performance_recording) fn a_run(
    row: u32,
    tick: Option<TickOfARecordedRun>,
    from_ns: u64,
    to_ns: u64,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::NodeRun(FinishedNodeRun {
        row: RowOfANodeInRecordings(row),
        measured: MeasuredNodeRun {
            ran_on: WhereARunRan {
                thread: None,
                cores: CoresOfARun {
                    it_began_on: Some(11),
                    it_ended_on: Some(300),
                },
            },
            ticks_skipped: 0,
            began_at_ns: BEGAN_AT_NS + from_ns,
            elapsed_ns: to_ns - from_ns,
            thread_processor_time_ns: None,
            tick,
        },
        messages: MessagesOfARun::default(),
    })
}

/// [`a_run`] on no tick that sent the messages numbered `sent` and read those numbered `read`.
pub(in crate::core::performance_recording) fn a_run_with_messages(
    row: u32,
    (from_ns, to_ns): (u64, u64),
    sent: &[u64],
    read: &[u64],
) -> FinishedEventOfARecording {
    let FinishedEventOfARecording::NodeRun(mut run) = a_run(row, None, from_ns, to_ns) else {
        unreachable!("a run is made");
    };
    let numbered = |numbers: &[u64]| numbers.iter().copied().map(MessageOnItsLink).collect();
    run.messages = MessagesOfARun {
        sent: numbered(sent),
        read: numbered(read),
        past_the_most: 0,
    };
    FinishedEventOfARecording::NodeRun(run)
}

/// The message numbered `message` sent by the render node outside its runs.
pub(in crate::core::performance_recording) fn sent_outside_a_run(
    message: u64,
    at_ns: u64,
) -> FinishedEventOfARecording {
    a_marked_message(
        RENDER.0,
        WhatBecameOfAMessage::Sent(MessageOnItsLink(message)),
        at_ns,
    )
}

/// The message numbered `message` read by the node of `row` outside its runs.
pub(in crate::core::performance_recording) fn read_outside_a_run(
    row: u32,
    message: u64,
    at_ns: u64,
) -> FinishedEventOfARecording {
    a_marked_message(
        row,
        WhatBecameOfAMessage::Read(MessageOnItsLink(message)),
        at_ns,
    )
}

fn a_marked_message(
    row: u32,
    what_became_of_it: WhatBecameOfAMessage,
    at_ns: u64,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::MarkedMessage(Box::new(MarkedMessageOfANode {
        row: RowOfANodeInRecordings(row),
        marked: MarkedMessage {
            at_ns: BEGAN_AT_NS + at_ns,
            what_became_of_it,
            channel: Arc::from("frames"),
            input: None,
        },
    }))
}

/// Passes of the node of `row` on the graphics queue, each when it began and how long it took.
pub(in crate::core::performance_recording) fn passes_of(
    row: u32,
    tick: Option<TickOfARecordedRun>,
    began_and_took: &[(u64, u64)],
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::GraphicsPasses(Box::new(FinishedGraphicsPasses {
        row: RowOfANodeInRecordings(row),
        queue: QueueARecordedPassRanOn::Graphics,
        tick,
        passes: began_and_took
            .iter()
            .map(|(began_at_ns, elapsed_ns)| FinishedGraphicsPass {
                name: "pass".to_owned(),
                began_at_ns: BEGAN_AT_NS + began_at_ns,
                elapsed_ns: *elapsed_ns,
                work_counted: None,
                draws: None,
            })
            .collect(),
        clocks_off_by_at_most_ns: 0,
    }))
}

/// Two passes of the first node on `tick`, from `from_ns` on, `lighting` drawing `triangles` and
/// `particles` running its shader `shader_runs` times.
pub(in crate::core::performance_recording) fn counted_passes(
    tick: Option<TickOfARecordedRun>,
    from_ns: u64,
    triangles: u64,
    shader_runs: u64,
) -> FinishedEventOfARecording {
    let drew = WorkOfAGraphicsPass {
        draws: Some(1),
        picture_width: Some(1_920),
        triangles: Some(triangles),
        ..WorkOfAGraphicsPass::default()
    };
    let computed = WorkOfAGraphicsPass {
        compute_shader_runs: Some(shader_runs),
        ..WorkOfAGraphicsPass::default()
    };
    let mut passes = passes_of(0, tick, &[(from_ns, 10), (from_ns + 10, 10)]);
    if let FinishedEventOfARecording::GraphicsPasses(passes) = &mut passes {
        for (pass, (name, work)) in passes
            .passes
            .iter_mut()
            .zip([("lighting", drew), ("particles", computed)])
        {
            pass.name = name.to_owned();
            pass.work_counted = Some(work);
        }
    }
    passes
}

/// A block of the render node's own code, or a value it reported.
pub(in crate::core::performance_recording) fn a_block_or_value(
    name: &str,
    tick: Option<TickOfARecordedRun>,
    at_ns: u64,
    what: BlockOrValue,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::BlockOrValue(Box::new(FinishedBlockOrValueOfANode {
        row: RENDER,
        process: ProcessOfANodesBlocks::ThisOne,
        name: Arc::from(name),
        finished: FinishedBlockOrValue {
            at_ns: BEGAN_AT_NS + at_ns,
            tick,
            what,
        },
    }))
}

pub(in crate::core::performance_recording) fn lasting(
    elapsed_ns: u64,
    ended: HowABlockEnded,
) -> BlockOrValue {
    BlockOrValue::Block {
        elapsed_ns,
        thread_processor_time_ns: Some(1),
        ended,
        lane: 0,
        request: None,
    }
}

/// `messages` lost by the render node `at_ns` after the recording began.
pub(in crate::core::performance_recording) fn messages_lost(
    messages: u64,
    at_ns: u64,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::MarkedMessage(Box::new(MarkedMessageOfANode {
        row: RENDER,
        marked: MarkedMessage {
            at_ns: BEGAN_AT_NS + at_ns,
            what_became_of_it: WhatBecameOfAMessage::Lost(messages),
            channel: Arc::from("frames"),
            input: None,
        },
    }))
}

pub(in crate::core::performance_recording) fn a_shader_build(name: &str) -> EngineWork {
    EngineWork::ShaderBuild(ShaderBuildOfARecording {
        name: name.to_owned(),
        began_before_the_recording: None,
        is_unfinished: false,
    })
}

pub(in crate::core::performance_recording) fn engine_work(
    work: EngineWork,
    at_ns: u64,
    elapsed_ns: u64,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::EngineWork(Box::new(FinishedEngineWork {
        row: RENDER,
        tick: beat(3),
        work,
        thread: ThreadOfThisProcess::this_one(),
        began_at_ns: BEGAN_AT_NS + at_ns,
        elapsed_ns,
    }))
}

/// Something that happened to the project `at_ns` after the recording began.
pub(in crate::core::performance_recording) fn a_moment(
    at_ns: u64,
    what_happened: WhatHappenedAtAMoment,
    words: &str,
) -> FinishedEventOfARecording {
    FinishedEventOfARecording::Moment(Box::new(MomentOfARecording {
        at_ns: BEGAN_AT_NS + at_ns,
        what_happened,
        words: words.to_owned(),
    }))
}

/// The bytes of a recording of `events`, ended after `lasted_ns`, or never when `None`.
pub(in crate::core::performance_recording) fn a_file_of(
    events: &[FinishedEventOfARecording],
    lasted_ns: Option<u64>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let clocks = ClocksAsARecordingBegan {
        monotonic_ns: BEGAN_AT_NS,
        since_boot_ns: BEGAN_AT_NS,
    };
    let mut encoder = PerfettoTraceEncoder::opening_the_file(the_show("show"), clocks, &mut bytes);
    for event in events {
        encoder.append_an_event(event, |row| Some(node_of(row)), &mut bytes);
    }
    if let Some(recorded_for_ns) = lasted_ns {
        encoder.append_the_end(
            EndOfARecording {
                graphics_card: None,
                threads_on_cores: HowThreadsWereSeenOnTheirCores::AtEachSwitch,
                recorded_for_ns,
                events_recorded: events.len() as u64,
                events_lost: 0,
                ended_because: WhyARecordingEndedOnTheWire::Stopped,
            },
            &mut bytes,
        );
    }
    bytes
}

fn node_of(row: RowOfANodeInRecordings) -> NodeOfARow {
    NodeOfARow {
        node_run_id: "run".into(),
        node_uuid: Some(NODE_ID),
        named: NodeAsItsProjectNamesIt {
            node_name: format!("stage/node {}", row.0),
            shader_nodes_joined_on_it: None,
        },
    }
}

fn read_back(
    bytes: &[u8],
    it_may_stop: WhereAFileMayStop,
) -> Result<RecordingInMemory, WhyARecordingDoesNotRead> {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let path = directory.path().join("recording.pftrace");
    std::fs::write(&path, bytes).unwrap();
    read_a_recording_into_memory(&path, it_may_stop)
}

/// The recording the events are written into and read back from.
pub(in crate::core::performance_recording) fn a_recording_of(
    events: &[FinishedEventOfARecording],
    lasted_ns: u64,
) -> RecordingInMemory {
    read_back(
        &a_file_of(events, Some(lasted_ns)),
        WhereAFileMayStop::AtItsEnd,
    )
    .unwrap()
}

#[test]
fn the_processor_time_of_a_long_block_is_kept_whole_beside_none_measured() {
    for ns in [0, 1, u64::from(u32::MAX) + 1, 32_000_000_000] {
        assert_eq!(ProcessorTimeInMemory::of_ns(ns).ns(), Some(ns));
    }
    assert_eq!(
        ProcessorTimeInMemory::of_ns(u64::MAX).ns(),
        Some((1 << 48) - 2)
    );
    assert_eq!(ProcessorTimeInMemory::default().ns(), None);
}

#[test]
fn every_kind_of_event_is_read_back_on_a_row_of_its_kind() {
    let its_words = "bloom\u{1b}[2J up";
    let author = || AuthorOfAMoment {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "claude".to_owned(),
    };
    let moment = |what_happened| a_moment(70, what_happened, its_words);
    let a_pass = |queue| {
        FinishedEventOfARecording::GraphicsPasses(Box::new(FinishedGraphicsPasses {
            row: RENDER,
            queue,
            tick: beat(3),
            passes: vec![FinishedGraphicsPass {
                name: "Bloom".to_owned(),
                began_at_ns: BEGAN_AT_NS + 30,
                elapsed_ns: 5,
                work_counted: None,
                draws: None,
            }],
            clocks_off_by_at_most_ns: 0,
        }))
    };
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 10, 60),
            a_pass(QueueARecordedPassRanOn::Graphics),
            a_pass(QueueARecordedPassRanOn::Compute),
            a_pass(QueueARecordedPassRanOn::Transfer),
            engine_work(EngineWork::WaitOnTheGraphicsCard, 20, 5),
            engine_work(a_shader_build("bloom.slang"), 20, 5),
            engine_work(
                EngineWork::Submission {
                    number: 9,
                    named: "shadows".to_owned(),
                },
                20,
                0,
            ),
            engine_work(EngineWork::FramesInFlight(2), 20, 0),
            a_block_or_value("sort", beat(3), 11, lasting(9, HowABlockEnded::Raised)),
            a_block_or_value("blocks", beat(3), 11, BlockOrValue::Value(-1.5)),
            messages_lost(4, 40),
            moment(WhatHappenedAtAMoment::LineLogged {
                row: Some(RENDER),
                level: LogLevel::Info,
                target: "render".to_owned(),
            }),
            moment(WhatHappenedAtAMoment::Edit(author())),
            moment(WhatHappenedAtAMoment::Marker(author())),
        ],
        1_000,
    );

    assert_eq!(recording.lasted_ns, 1_000);
    let kinds: Vec<_> = recording.rows.iter().map(|row| row.kind).collect();
    assert_eq!(
        kinds,
        [
            KindOfARecordedRow::Project,
            KindOfARecordedRow::Node,
            KindOfARecordedRow::GraphicsPasses,
            KindOfARecordedRow::ComputePasses,
            KindOfARecordedRow::TransferPasses,
            KindOfARecordedRow::Waits,
            KindOfARecordedRow::ShaderCompiles,
            KindOfARecordedRow::Submissions,
            KindOfARecordedRow::FramesInFlight,
            KindOfARecordedRow::Blocks,
            KindOfARecordedRow::Values,
            KindOfARecordedRow::Value,
            KindOfARecordedRow::Messages,
            KindOfARecordedRow::LogLines,
            KindOfARecordedRow::MomentsOfTheProject,
            KindOfARecordedRow::Edits,
            KindOfARecordedRow::Markers,
        ]
    );
    let row_of = |kind| recording.rows.iter().find(|row| row.kind == kind).unwrap();
    let only_block_of = |kind| {
        let [of_one_depth] = &row_of(kind).blocks_by_depth[..] else {
            panic!("the blocks of {kind:?} are inside of no other");
        };
        let [block] = of_one_depth[..] else {
            panic!("one block is on the row of {kind:?}");
        };
        (block, &*recording.names[block.name as usize])
    };
    let node = row_of(KindOfARecordedRow::Node);
    assert_eq!(node.name, "stage/node 0");
    assert_eq!(node.under, Some(0));
    assert_eq!(node.node_id, Some(NODE_ID.to_string()));
    let (run, its_name) = only_block_of(KindOfARecordedRow::Node);
    assert_eq!(its_name, "stage/node 0");
    assert_eq!(
        run,
        BlockInMemory {
            began_after_ns: 10,
            lasted_ns: 50,
            tick_index: 3,
            name: run.name,
            beat_epoch: 2,
            messages: 0,
            processor_time: ProcessorTimeInMemory::NOT_MEASURED,
            tick_counts: 1,
            marks: 0,
            level: None,
            place_of_its_cores: run.place_of_its_cores,
        }
    );
    assert_eq!(
        recording.cores_of(&run),
        CoresOfARun {
            it_began_on: Some(11),
            it_ended_on: Some(300)
        }
    );
    let (sort, its_name) = only_block_of(KindOfARecordedRow::Blocks);
    assert_eq!(
        (its_name, sort.marks),
        ("sort", MARK_OF_A_BLOCK_THAT_RAISED)
    );
    assert_eq!(sort.processor_time.ns(), Some(1));
    assert_eq!(recording.cores_of(&sort), CoresOfARun::default());
    let (compile, its_name) = only_block_of(KindOfARecordedRow::ShaderCompiles);
    assert_eq!((its_name, compile.lasted_ns), ("bloom.slang", 5));
    let (lost, its_name) = only_block_of(KindOfARecordedRow::Messages);
    assert_eq!(
        (its_name, lost.messages, lost.marks, lost.began_after_ns),
        ("messages lost", 4, MARK_OF_A_POINT, 40)
    );
    let (_, its_name) = only_block_of(KindOfARecordedRow::Markers);
    assert_eq!(its_name, "bloom[2J up", "no control character is read");
    let value = row_of(KindOfARecordedRow::Value);
    assert_eq!(
        (&*value.name, &value.numbers[..]),
        ("blocks", &[(11, -1.5)][..])
    );
    assert_eq!(
        row_of(KindOfARecordedRow::FramesInFlight).numbers,
        [(20, 2.0)]
    );
}

#[test]
fn blocks_are_sorted_by_how_many_others_they_are_inside_of() {
    let block = |name, from_ns, lasted_ns| {
        a_block_or_value(
            name,
            None,
            from_ns,
            lasting(lasted_ns, HowABlockEnded::Finished),
        )
    };
    let recording = a_recording_of(
        &[
            block("innermost", 12, 3),
            block("inside", 10, 10),
            block("beside", 20, 5),
            block("around", 10, 20),
            block("before", 0, 10),
        ],
        100,
    );
    let depths: Vec<Vec<&str>> = recording
        .rows
        .iter()
        .find(|row| row.kind == KindOfARecordedRow::Blocks)
        .unwrap()
        .blocks_by_depth
        .iter()
        .map(|blocks| {
            blocks
                .iter()
                .map(|block| &*recording.names[block.name as usize])
                .collect()
        })
        .collect();
    assert_eq!(
        depths,
        [
            vec!["before", "around"],
            vec!["inside", "beside"],
            vec!["innermost"]
        ]
    );
}

#[test]
fn a_file_that_stops_early_reads_to_there_only_when_its_runtime_was_gone() {
    let runs = [a_run(0, beat(1), 0, 10), a_run(0, beat(2), 20, 30)];
    let whole = a_file_of(&runs, Some(100));
    let runs_in = |recording: RecordingInMemory| recording.rows[1].blocks_by_depth[0].len();
    let without_its_end = a_file_of(&runs, None);
    for stops_at in [whole.len() - 1, without_its_end.len()] {
        let stopped = &whole[..stops_at];
        assert_eq!(
            runs_in(read_back(stopped, WhereAFileMayStop::Anywhere).unwrap()),
            2
        );
        let Err(WhyARecordingDoesNotRead::Damaged { what_is_wrong, .. }) =
            read_back(stopped, WhereAFileMayStop::AtItsEnd)
        else {
            panic!("a file cut at byte {stops_at} is damaged");
        };
        assert!(what_is_wrong.contains("stopping"), "{what_is_wrong}");
    }
    assert_eq!(
        runs_in(read_back(&whole, WhereAFileMayStop::AtItsEnd).unwrap()),
        2
    );
}

/// Fail-without-fix: a run that began and never ended leaves the messages it had in the file, of a
/// block that is not there.
#[test]
fn a_file_cut_in_a_run_holds_no_message_of_it() {
    let sender = a_run_with_messages(1, (0, 10), &[1], &[]);
    let whole = a_file_of(
        &[sender.clone(), a_run_with_messages(0, (20, 30), &[], &[1])],
        None,
    );
    let sender_alone = a_file_of(&[sender], None).len();
    for stops_at in sender_alone..=whole.len() {
        let recording = read_back(&whole[..stops_at], WhereAFileMayStop::Anywhere).unwrap();
        let readers = recording.messages.at_the_other_end(
            &[recording.place_of(1, 0, 0)],
            messages_between_blocks::EndOfAMessageABlockIsAt::Sent,
        );
        let expected = usize::from(stops_at == whole.len());
        assert_eq!(readers.len(), expected, "cut at byte {stops_at}");
    }
}

/// No byte that is wrong, wherever it is, ends the runtime.
#[test]
fn a_file_with_any_one_byte_wrong_is_read_or_refused() {
    let whole = a_file_of(
        &[
            a_run(0, beat(1), 0, 10),
            a_block_or_value("sort", None, 1, lasting(5, HowABlockEnded::Finished)),
            a_block_or_value("tokens", None, 1, BlockOrValue::Value(2.0)),
        ],
        Some(100),
    );
    let mut refused = 0;
    for wrong_at in 0..whole.len() {
        for wrong_byte in [0x00, 0xFF, whole[wrong_at] ^ 0x01] {
            let mut damaged = whole.clone();
            damaged[wrong_at] = wrong_byte;
            refused += u32::from(read_back(&damaged, WhereAFileMayStop::AtItsEnd).is_err());
        }
    }
    assert!(refused > 100, "{refused} were refused");
    assert!(matches!(
        read_back(b"not a recording", WhereAFileMayStop::Anywhere),
        Err(WhyARecordingDoesNotRead::Damaged { at_byte: 0, .. })
    ));
}

#[test]
fn a_node_none_of_whose_runs_ended_in_the_recording_is_known_by_its_id() {
    let recording = a_recording_of(
        &[a_block_or_value(
            "sort",
            None,
            1,
            lasting(5, HowABlockEnded::Finished),
        )],
        100,
    );
    assert_eq!(recording.rows[1].kind, KindOfARecordedRow::Node);
    assert_eq!(recording.rows[1].node_id, Some(NODE_ID.to_string()));
}

/// Fail-without-fix: find a pass's work by when it ran and its name, and both answer the same.
#[test]
fn passes_moved_to_one_moment_keep_their_own_work() {
    // One submission of both, which the card took up while the one before it still ran.
    let mut overlapping = counted_passes(beat(1), 10, 2, 64);
    if let (
        FinishedEventOfARecording::GraphicsPasses(first),
        FinishedEventOfARecording::GraphicsPasses(second),
    ) = (&mut overlapping, counted_passes(beat(1), 30, 9, 64))
    {
        first.passes.extend(second.passes);
    }
    let recording = a_recording_of(&[passes_of(0, beat(1), &[(0, 100)]), overlapping], 1_000);
    let row = recording
        .rows
        .iter()
        .position(|row| row.name == "graphics card")
        .unwrap() as u32;
    let triangles_of_each: Vec<_> = (0..)
        .zip(&recording.rows[row as usize].blocks_by_depth[0])
        .filter(|(_, block)| recording.names[block.name as usize] == "lighting")
        .map(|(index, block)| {
            assert_eq!((block.began_after_ns, block.lasted_ns), (100, 0));
            let work = recording.work_of(recording.place_of(row, 0, index));
            work.unwrap().triangles.unwrap()
        })
        .collect();
    assert_eq!(triangles_of_each, [2, 9]);
}
