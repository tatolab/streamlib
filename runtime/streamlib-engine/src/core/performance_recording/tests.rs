// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use streamlib_project_repository::{ProjectTransactionAuthor, ProjectTransactionAuthorKind};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphicsDeviceOfARecording, KindOfARecordedRow, ProjectBeat, WhyARecordingEndedOnTheWire,
};
use uuid::Uuid;

use super::PerformanceRecordingsOfThisRuntime;
use super::blocks_and_values_of_a_node::{FinishedBlockOrValue, TakesTheBlocksAndValuesOfANode};
use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::finished_node_run::{
    FinishedNodeRun, MeasuredNodeRun, TickOfARecordedRun, WhatARecordedTickCounts, WhereARunRan,
};
use super::messages_of_a_node::MessagesOfARun;
use super::performance_recorder_of_one_project::{
    NodeAsItsProjectNamesIt, PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use super::recording_read_into_memory::{WhereAFileMayStop, read_a_recording_into_memory};
use super::saved_performance_recordings::WhatARecordingIsOf;
use crate::core::Error;
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::execution::continuous_schedule::{TickOfARun, WhatTheTickCounts, run_on_a_tick};
use crate::iceoryx2::a_loss_count_board_and_its_helpers_writer_for_this_test_process;
use crate::iceoryx2::{
    HelperProcessLossCountBoardWriter, Iceoryx2Node, ProjectClockBoardReader, WhoseBlockItIs,
};

/// One field of a protobuf message as its bytes hold it.
#[derive(Debug, Clone)]
enum ProtobufValue {
    Varint(u64),
    Double(f64),
    Bytes(Vec<u8>),
}

/// A protobuf message read back field by field.
struct DecodedMessage(Vec<(u64, ProtobufValue)>);

impl DecodedMessage {
    fn of(bytes: &[u8]) -> Self {
        let mut unread = bytes;
        let read_varint = |unread: &mut &[u8]| {
            let mut value = 0u64;
            for place in 0.. {
                let byte = unread[0];
                *unread = &unread[1..];
                value |= u64::from(byte & 0x7f) << (7 * place);
                if byte & 0x80 == 0 {
                    break;
                }
            }
            value
        };
        let mut fields = Vec::new();
        while !unread.is_empty() {
            let key = read_varint(&mut unread);
            fields.push((
                key >> 3,
                match key & 7 {
                    0 => ProtobufValue::Varint(read_varint(&mut unread)),
                    1 => {
                        let (bytes, rest) = unread.split_at(8);
                        unread = rest;
                        ProtobufValue::Double(f64::from_le_bytes(bytes.try_into().unwrap()))
                    }
                    2 => {
                        let value = read_varint(&mut unread);
                        let (bytes, rest) = unread.split_at(value as usize);
                        unread = rest;
                        ProtobufValue::Bytes(bytes.to_vec())
                    }
                    other => panic!("the encoder writes no wire type {other}"),
                },
            ));
        }
        Self(fields)
    }

    fn number(&self, field: u64) -> Option<u64> {
        self.0.iter().find_map(|(number, value)| match value {
            ProtobufValue::Varint(value) if *number == field => Some(*value),
            _ => None,
        })
    }

    fn double(&self, field: u64) -> Option<f64> {
        self.0.iter().find_map(|(number, value)| match value {
            ProtobufValue::Double(value) if *number == field => Some(*value),
            _ => None,
        })
    }

    fn fixed_64s(&self, field: u64) -> Vec<u64> {
        self.0
            .iter()
            .filter_map(|(number, value)| match value {
                ProtobufValue::Double(value) if *number == field => Some(value.to_bits()),
                _ => None,
            })
            .collect()
    }

    fn text(&self, field: u64) -> Option<String> {
        self.0.iter().find_map(|(number, value)| match value {
            ProtobufValue::Bytes(bytes) if *number == field => {
                Some(String::from_utf8(bytes.clone()).expect("a name is text"))
            }
            _ => None,
        })
    }

    fn messages(&self, field: u64) -> Vec<DecodedMessage> {
        self.0
            .iter()
            .filter_map(|(number, value)| match value {
                ProtobufValue::Bytes(bytes) if *number == field => Some(Self::of(bytes)),
                _ => None,
            })
            .collect()
    }
}

/// A slice of a recording's file, an instant or a counter's value by its number, its names read out of the packets that state them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SliceOfAFile {
    pub(crate) track_name: String,
    /// The name of the track its own is under.
    pub(crate) under_the_track: Option<String>,
    pub(crate) name: String,
    pub(crate) began_at_ns: u64,
    pub(crate) lasts_ns: u64,
    facts: Vec<(String, String)>,
    /// What each arrow that begins here is known by.
    pub(crate) arrows_out: Vec<u64>,
    /// What each arrow that ends here is known by.
    pub(crate) arrows_in: Vec<u64>,
}

impl SliceOfAFile {
    pub(crate) fn fact(&self, name: &str) -> Option<&str> {
        self.facts
            .iter()
            .find(|(fact, _)| fact == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Takes a node's marks and keeps none.
pub(crate) struct KeepsNothing;

impl TakesTheBlocksAndValuesOfANode for KeepsNothing {
    fn take(&self, _name_number: u32, _name: &Arc<str>, _finished: FinishedBlockOrValue) {}
}

pub(crate) fn slices_of_the_file_at(path: &std::path::Path) -> Vec<SliceOfAFile> {
    let file = DecodedMessage::of(&std::fs::read(path).expect("the recording's file is there"));
    let mut track_names: std::collections::HashMap<u64, (String, Option<String>)> =
        std::collections::HashMap::new();
    let mut names = std::collections::HashMap::new();
    let mut slices: Vec<SliceOfAFile> = Vec::new();
    let mut began_at_ns = 0;
    for packet in file.messages(1) {
        for track in packet.messages(60) {
            let its_parents_name = track.number(5).map(|parent| track_names[&parent].0.clone());
            track_names.insert(
                track.number(1).unwrap(),
                (track.text(2).unwrap(), its_parents_name),
            );
        }
        for interned in packet.messages(12) {
            for kind in [2, 3, 29] {
                for name in interned.messages(kind) {
                    names.insert((kind, name.number(1).unwrap()), name.text(2).unwrap());
                }
            }
        }
        for event in packet.messages(11) {
            let at_ns = packet.number(8).expect("an event is timed");
            match event.number(9) {
                Some(4) => {
                    let (track_name, under_the_track) =
                        track_names[&event.number(11).unwrap()].clone();
                    slices.push(SliceOfAFile {
                        track_name,
                        under_the_track,
                        name: event
                            .number(30)
                            .map(|value| value.to_string())
                            .or_else(|| event.double(44).map(|value| value.to_string()))
                            .expect("a counter's value"),
                        began_at_ns: at_ns,
                        lasts_ns: 0,
                        facts: Vec::new(),
                        arrows_out: Vec::new(),
                        arrows_in: Vec::new(),
                    });
                }
                Some(1 | 3) => {
                    began_at_ns = at_ns;
                    let (track_name, under_the_track) =
                        track_names[&event.number(11).unwrap()].clone();
                    slices.push(SliceOfAFile {
                        track_name,
                        under_the_track,
                        name: match event.number(10) {
                            Some(name) => names[&(2, name)].clone(),
                            None => event.text(23).expect("an event has a name"),
                        },
                        began_at_ns: at_ns,
                        lasts_ns: 0,
                        facts: event
                            .messages(4)
                            .iter()
                            .map(|fact| {
                                let value = match fact.number(17) {
                                    Some(text) => names[&(29, text)].clone(),
                                    None => fact
                                        .text(6)
                                        .or_else(|| fact.number(3).map(|value| value.to_string()))
                                        .or_else(|| {
                                            fact.number(4).map(|value| (value as i64).to_string())
                                        })
                                        .expect("a fact has a value"),
                                };
                                (names[&(3, fact.number(1).unwrap())].clone(), value)
                            })
                            .collect(),
                        arrows_out: event.fixed_64s(47),
                        arrows_in: event.fixed_64s(48),
                    });
                }
                Some(2) => {
                    slices.last_mut().expect("a slice began").lasts_ns = at_ns - began_at_ns;
                }
                other => panic!("an event of type {other:?}"),
            }
        }
    }
    slices
}

pub(crate) fn recordings_saved_in(
    directory: &std::path::Path,
) -> PerformanceRecordingsOfThisRuntime {
    each_saved_in(directory, PerformanceRecordingsOfThisRuntime::default())
}

fn each_saved_in(
    directory: &std::path::Path,
    recordings: PerformanceRecordingsOfThisRuntime,
) -> PerformanceRecordingsOfThisRuntime {
    recordings
        .save_each_in(
            directory.to_path_buf(),
            Err("this test was handed no program".to_owned()),
        )
        .unwrap();
    recordings
}

/// The slices of a recording of "render", which the thread that `works` for it runs, and how many
/// of its events were lost.
pub(crate) fn a_recording_while(
    works: impl FnOnce(&Arc<PerformanceRecorderOfOneProject>),
) -> (Vec<SliceOfAFile>, u64) {
    a_recording_of_while(the_show("show"), works)
}

/// As [`a_recording_while`], of `what`, a recording of the project "show".
pub(crate) fn a_recording_of_while(
    what: WhatARecordingIsOf,
    works: impl FnOnce(&Arc<PerformanceRecorderOfOneProject>),
) -> (Vec<SliceOfAFile>, u64) {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"render-1".into(), None, "render");
    recorder.row_of_the_node(&"blur-1".into(), None, "blur");
    super::this_thread_runs_the_node_of(Arc::clone(&recorder), row);
    let started = recordings
        .start_a_recording_of_the_project(what, None, None, |_| None)
        .unwrap();
    works(&recorder);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    (slices_of_the_file_at(&saved.path), saved.events_lost)
}

pub(crate) fn an_agent() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "claude".to_owned(),
        request: None,
    }
}

/// The comp "The Show" of the project "Tour", open under `project_id`.
pub(crate) fn the_show(project_id: &str) -> WhatARecordingIsOf {
    WhatARecordingIsOf {
        project_id: project_id.to_owned(),
        project_name: "Tour".to_owned(),
        comp_name: "The Show".to_owned(),
        beat: ProjectBeat::new(60_000, 1_001),
        graphics_device: Some(GraphicsDeviceOfARecording {
            name: "A Graphics Card".to_owned(),
            driver: "its driver 1.2".to_owned(),
        }),
        packages: Some(Vec::new()),
        counts_graphics_work: false,
        counts_each_mesh: false,
        counts_shader_numbers: false,
        nodes: Vec::new(),
    }
}

pub(super) fn beat_tick(index: i64) -> TickOfARun {
    TickOfARun {
        index,
        pace_ns: index * 16_666_667,
        dt_ns: 16_666_667,
        ticks_skipped: 0,
        counts: WhatTheTickCounts::TheProjectsBeat,
    }
}

fn a_run_of_row(row: RowOfANodeInRecordings) -> FinishedNodeRun {
    FinishedNodeRun {
        row,
        measured: MeasuredNodeRun {
            ran_on: WhereARunRan::default(),
            ticks_skipped: 0,
            began_at_ns: 0,
            elapsed_ns: 1,
            thread_processor_time_ns: None,
            tick: None,
        },
        messages: MessagesOfARun::default(),
    }
}

#[test]
fn each_run_is_a_slice_on_its_nodes_track_with_its_tick() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let camera = Uuid::new_v4();
    let camera_row = recorder.row_of_the_node(&"camera-1".into(), Some(camera), "camera");
    let blur_row =
        recorder.row_of_the_node(&"blur-1".into(), Some(Uuid::new_v4()), "look/soft/blur");
    recorder.record_a_run_of_the_node(Some(camera_row), &project_clock, || ());

    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    for index in [-1, 0, 1] {
        run_on_a_tick(beat_tick(index), || {
            recorder.record_a_run_of_the_node(Some(camera_row), &project_clock, || {
                std::thread::sleep(Duration::from_millis(2));
            });
        });
    }
    recorder.record_a_run_of_the_node(Some(blur_row), &project_clock, || ());
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    recorder.record_a_run_of_the_node(Some(camera_row), &project_clock, || ());

    assert_eq!(saved.path, started.path);
    assert_eq!(saved.ended_because, WhyARecordingEndedOnTheWire::Stopped);
    let slices = slices_of_the_file_at(&saved.path);
    assert_eq!(
        (saved.events_recorded as usize, saved.events_lost),
        (slices.len() - 1, 0),
        "each but the recording itself"
    );
    let camera_runs: Vec<_> = slices
        .iter()
        .filter(|slice| {
            slice.track_name == "camera" && slice.under_the_track.as_deref() == Some("The Show")
        })
        .collect();
    assert_eq!(
        camera_runs
            .iter()
            .map(|run| run.fact("tick").unwrap())
            .collect::<Vec<_>>(),
        ["-1", "0", "1"],
        "the runs before and after the recording are not in it"
    );
    for run in &camera_runs {
        assert_eq!(run.name, "camera");
        assert_eq!(run.fact("tick_counts"), Some("beat"));
        assert_eq!(run.fact("node"), Some(camera.to_string().as_str()));
        assert!(run.lasts_ns >= 2_000_000, "slept for 2 ms: {run:?}");
        #[cfg(unix)]
        assert!(
            run.fact("thread_processor_time_ns")
                .unwrap()
                .parse::<u64>()
                .unwrap()
                < run.lasts_ns,
            "a sleeping run spends less processor time than it takes: {run:?}"
        );
    }
    let blur_run = slices
        .iter()
        .find(|slice| slice.track_name == "look/soft/blur")
        .unwrap();
    assert_eq!(blur_run.fact("tick"), None);
    let end = slices.last().unwrap();
    assert_eq!(
        (end.track_name.as_str(), end.name.as_str()),
        ("The Show", "Recording")
    );
    for (fact, stated) in [
        ("project_id", "show"),
        ("project_name", "Tour"),
        ("comp_name", "The Show"),
        ("beat_frames", "60000"),
        ("beat_per_seconds", "1001"),
        ("graphics_device", "A Graphics Card"),
        ("graphics_driver", "its driver 1.2"),
        ("events_lost", "0"),
    ] {
        assert_eq!(end.fact(fact), Some(stated), "{fact}");
    }
    assert_eq!(end.fact("ended_because"), Some("stopped"));
}

#[test]
fn a_run_names_its_cores_and_its_thread_is_off_every_core_while_it_sleeps() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = each_saved_in(
        state_directory.path(),
        PerformanceRecordingsOfThisRuntime::that_ask_the_system(),
    );
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let row = recorder.row_of_the_node(&"camera-1".into(), None, "camera");
    // Its thread is known by its last run as the recording begins.
    recorder.record_a_run_of_the_node(Some(row), &project_clock, || ());
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    recorder.record_a_run_of_the_node(Some(row), &project_clock, || {
        std::thread::sleep(Duration::from_millis(20));
    });
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();

    let slices = slices_of_the_file_at(&saved.path);
    let under = |track: &str| -> Vec<_> {
        slices
            .iter()
            .filter(|slice| slice.under_the_track.as_deref() == Some(track))
            .collect()
    };
    let [run] = under("The Show")[..] else {
        panic!("one run is recorded")
    };
    for core in ["core_it_began_on", "core_it_ended_on"] {
        assert!(run.fact(core).unwrap().parse::<u32>().is_ok());
    }
    let on_a_core = under("this project's threads");
    let how = slices.last().unwrap().fact("threads_on_cores");
    if how == Some("as_each_run_began_and_ended") {
        assert!(on_a_core.is_empty());
        return;
    }
    assert_eq!(how, Some("at_each_switch"));
    assert!(on_a_core.iter().all(|time| time.track_name == "camera"));
    let run_ended_at_ns = run.began_at_ns + run.lasts_ns;
    let on_one_within_the_run_ns: u64 = on_a_core
        .iter()
        .filter(|time| time.name.starts_with("core "))
        .map(|time| {
            (time.began_at_ns + time.lasts_ns)
                .min(run_ended_at_ns)
                .saturating_sub(time.began_at_ns.max(run.began_at_ns))
        })
        .sum();
    assert!(on_one_within_the_run_ns > 0, "it ran before it slept");
    assert!(
        run.lasts_ns - on_one_within_the_run_ns >= 19_000_000,
        "it slept for 20 ms of the run: {run:?} {on_a_core:?}"
    );
}

#[test]
fn a_recording_has_what_the_runtimes_process_uses_from_its_beginning_on() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = each_saved_in(
        state_directory.path(),
        PerformanceRecordingsOfThisRuntime::that_ask_the_system(),
    );
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    let recording = read_a_recording_into_memory(&saved.path, WhereAFileMayStop::AtItsEnd).unwrap();
    let under = |under: Option<u32>| -> Vec<_> {
        (0..)
            .zip(&recording.rows)
            .filter(|(_, row)| row.under == under)
            .collect()
    };
    let [(processes, _)] = under(Some(0))
        .into_iter()
        .filter(|(_, row)| row.kind == KindOfARecordedRow::ProcessesOfTheProject)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one row holds them");
    };
    let [(the_runtimes, row)] = under(Some(processes))[..] else {
        panic!("no node has a process of its own");
    };
    assert_eq!(
        (&*row.name, row.kind),
        ("runtime, every project", KindOfARecordedRow::Process)
    );
    let figures = under(Some(the_runtimes));
    assert_eq!(figures.len(), 3);
    for (_, figure) in figures {
        assert_eq!(figure.kind, KindOfARecordedRow::FigureOfAProcess);
        let (first_after_ns, _) = figure.numbers[0];
        assert!(first_after_ns < 200_000_000, "{figure:?}");
        if figure.name == "memory, GB" {
            assert!(figure.numbers.iter().all(|(_, held)| *held > 0.001));
        }
    }
}

#[test]
fn a_run_past_a_full_queue_is_counted_lost_and_waits_for_nothing() {
    let row = PerformanceRecordingsOfThisRuntime::default()
        .recorder_of_the_project("show")
        .row_of_the_node(&"camera-1".into(), None, "camera");
    let finished_events = FinishedEventsAwaitingTheirFile::holding_at_most(2, 0);
    for _ in 0..5 {
        finished_events.hold(FinishedEventOfARecording::NodeRun(a_run_of_row(row)));
    }
    assert_eq!(finished_events.lost(), 3);
    assert_eq!(
        std::iter::from_fn(|| finished_events.take_the_oldest()).count(),
        2
    );
}

#[test]
fn a_recording_nobody_stops_ends_at_its_limit_and_is_saved() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(
            the_show("show"),
            None,
            Some(Duration::from_millis(250)),
            |_| None,
        )
        .unwrap();
    while recorder.a_recording_is_under_way() {
        std::thread::yield_now();
    }
    for _ in 0..2 {
        let saved = recordings
            .stop_the_recording(&started.recording_id)
            .unwrap();
        assert_eq!(
            saved.ended_because,
            WhyARecordingEndedOnTheWire::ReachedItsLimit
        );
        assert!(saved.recorded_for_ms >= 250, "{saved:?}");
    }
    assert_eq!(slices_of_the_file_at(&started.path).len(), 1);
}

#[test]
fn a_project_is_recorded_once_at_a_time_for_at_most_the_longest() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let start = |project_id: &str, at_most| {
        recordings.start_a_recording_of_the_project(the_show(project_id), None, at_most, |_| None)
    };
    for out_of_range in [Duration::ZERO, Duration::from_secs(301)] {
        assert!(matches!(
            start("show", Some(out_of_range)),
            Err(Error::Configuration(_))
        ));
    }
    let first = start("show", None).unwrap();
    let refusal = start("show", None).unwrap_err().to_string();
    assert!(refusal.contains(&first.recording_id), "{refusal}");
    start("another", None).unwrap();
    recordings.stop_the_recording(&first.recording_id).unwrap();
    let second = start("show", None).unwrap();
    assert!(matches!(
        recordings.stop_the_recording("absent"),
        Err(Error::NotFound(_))
    ));

    recordings.end_every_recording_as_the_runtime_shuts_down();
    assert_eq!(
        recordings
            .stop_the_recording(&second.recording_id)
            .unwrap()
            .ended_because,
        WhyARecordingEndedOnTheWire::RuntimeShutDown
    );
}

#[test]
fn a_node_made_anew_keeps_its_row() {
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    let recorder = recordings.recorder_of_the_project("show");
    assert!(Arc::ptr_eq(
        &recorder,
        &recordings.recorder_of_the_project("show")
    ));
    let node = Some(Uuid::new_v4());
    let row = recorder.row_of_the_node(&"camera-1".into(), node, "camera");
    assert_eq!(
        recorder.row_of_the_node(&"camera-2".into(), node, "camera"),
        row
    );
    assert_ne!(
        recorder.row_of_the_node(&"camera-3".into(), node, "look/camera"),
        row
    );
}

#[test]
fn a_node_renamed_since_it_was_made_is_recorded_under_its_name_now() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let renamed = recorder.row_of_the_node(&"camera-1".into(), Some(Uuid::new_v4()), "camera");
    let gone = recorder.row_of_the_node(&"blur-1".into(), Some(Uuid::new_v4()), "blur");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |node_run_id| {
            (node_run_id == "camera-1").then(|| NodeAsItsProjectNamesIt {
                node_name: "cam-left".to_owned(),
                shader_nodes_joined_on_it: None,
            })
        })
        .unwrap();
    for row in [renamed, gone] {
        recorder.record_a_run_of_the_node(Some(row), &project_clock, || ());
    }
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    let tracks: Vec<_> = slices_of_the_file_at(&saved.path)
        .into_iter()
        .map(|slice| slice.track_name)
        .collect();
    assert_eq!(tracks, ["cam-left", "blur", "The Show"]);
}

/// A function node has no row: each call of it is in the run of the node that reads it, under its
/// name as the recording began.
#[test]
fn a_function_nodes_calls_are_in_its_readers_run_under_its_name_now() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let (project_clock, _clock_read_by_a_helper) = a_project_clock_on_a_board_its_helpers_read();
    let reader = recorder.row_of_the_node(&"glow-1".into(), Some(Uuid::new_v4()), "glow");
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorder.take_the_work_of_the_node_off(reader, &board);
    recorder.name_a_function_node("wave-1".into(), "wave");
    recorder.name_a_function_node("unknown-1".into(), "kept as it was");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |node_run_id| {
            (node_run_id == "wave-1").then(|| NodeAsItsProjectNamesIt {
                node_name: "slow wave".to_owned(),
                shader_nodes_joined_on_it: None,
            })
        })
        .unwrap();
    recorder.name_a_function_node("added-1".into(), "added");
    run_on_a_tick(beat_tick(1), || {
        writer.record_a_run_of_its_node(&*project_clock, true, || {
            for function_node in ["wave-1", "unknown-1", "added-1"] {
                let call = writer.begin_a_block_of_its_node(
                    function_node.into(),
                    WhoseBlockItIs::AFunctionNodeItCalls,
                    None,
                    &*project_clock,
                    true,
                );
                writer.finish_a_block_of_its_node(call, false, &*project_clock);
            }
        });
    });
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    let mut slices: Vec<_> = slices_of_the_file_at(&saved.path)
        .into_iter()
        .map(|slice| (slice.track_name, slice.name))
        .filter(|(track_name, _)| track_name != "The Show")
        .collect();
    slices.sort_unstable();
    assert_eq!(
        slices,
        [
            ("blocks", "added"),
            ("blocks", "kept as it was"),
            ("blocks", "slow wave"),
            ("glow", "glow")
        ]
        .map(|(track_name, name)| (track_name.to_owned(), name.to_owned()))
    );
}

#[test]
fn a_node_that_evaluates_others_joined_into_it_has_one_row_named_for_all_of_them() {
    let recorder = PerformanceRecordingsOfThisRuntime::default().recorder_of_the_project("show");
    let host = Some(Uuid::new_v4());
    let row = recorder.row_of_the_node(&"swap-1".into(), host, "swap");
    recorder.name_the_row_after_the_shader_nodes_joined_on_it(row, Some("tint + swap".into()));
    let row_name = || recorder.node_of_the_row(row).unwrap().row_name().to_owned();
    assert_eq!(row_name(), "tint + swap");
    assert_eq!(
        recorder.row_of_the_node(&"swap-2".into(), host, "swap"),
        row,
        "made anew, it is the same node"
    );
    recorder.name_the_row_after_the_shader_nodes_joined_on_it(row, None);
    assert_eq!(row_name(), "swap");
}

#[test]
fn a_run_begun_in_one_recording_is_not_in_the_next() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let row = recorder.row_of_the_node(&"camera-1".into(), None, "camera");
    let start = || {
        recordings
            .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
            .unwrap()
    };
    let first = start();
    let (second, _) = recorder.record_a_run_of_the_node(Some(row), &project_clock, || {
        recordings.stop_the_recording(&first.recording_id).unwrap();
        start()
    });
    let saved = recordings.stop_the_recording(&second.recording_id).unwrap();
    assert_eq!((saved.events_recorded, saved.events_lost), (0, 0));
}

#[test]
fn a_recordings_file_states_why_it_ended_in_the_words_of_the_wire() {
    for ended_because in [
        WhyARecordingEndedOnTheWire::Stopped,
        WhyARecordingEndedOnTheWire::ReachedItsLimit,
        WhyARecordingEndedOnTheWire::DiskNearlyFull,
        WhyARecordingEndedOnTheWire::RuntimeShutDown,
        WhyARecordingEndedOnTheWire::Interrupted,
        WhyARecordingEndedOnTheWire::Other,
    ] {
        assert_eq!(
            serde_json::to_value(ended_because).unwrap(),
            ended_because.as_str()
        );
    }
}

/// A project's clock on a board of its own, and that board as a helper reads it.
pub(crate) fn a_project_clock_on_a_board_its_helpers_read()
-> (Arc<ProjectClock>, ProjectClockBoardReader) {
    let clock_board_service_name = format!(
        "streamlib-test/project-clock/{}",
        crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
    );
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let clock_board = Iceoryx2Node::for_this_test_process()
        .create_project_clock_board(&clock_board_service_name, project_clock.published())
        .unwrap();
    let read_by_a_helper = Iceoryx2Node::for_this_test_process()
        .open_project_clock_board_reader(&clock_board_service_name)
        .unwrap();
    (
        Arc::new(project_clock.published_on(clock_board)),
        read_by_a_helper,
    )
}

/// A node in a process of its own is recorded under its row up to where its helper died, and on
/// from where the helper after it took over.
#[test]
fn a_node_in_its_own_process_is_recorded_through_its_helper_dying_and_starting_again() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let (project_clock, clock_read_by_a_helper) = a_project_clock_on_a_board_its_helpers_read();
    recorder.tell_the_helpers_reading(&project_clock);
    let its_helpers_are_told_it_is_recorded =
        || clock_read_by_a_helper.read_whether_the_project_is_recorded();
    let row = recorder.row_of_the_node(&"glow-1".into(), Some(Uuid::new_v4()), "glow");
    let run_in_the_helper = |writer: &HelperProcessLossCountBoardWriter, index| {
        run_on_a_tick(beat_tick(index), || {
            writer.record_a_run_of_its_node(&*project_clock, true, || ());
        });
    };

    let (first_board, first_writer, first_helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let first_board = Arc::new(first_board);
    recorder.take_the_work_of_the_node_off(row, &first_board);
    run_in_the_helper(&first_writer, 1);
    assert!(!its_helpers_are_told_it_is_recorded());

    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    assert!(its_helpers_are_told_it_is_recorded());
    run_in_the_helper(&first_writer, 2);
    run_in_the_helper(&first_writer, 3);
    drop((first_writer, first_helper_node, first_board));

    let (second_board, second_writer, _second_helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let second_board = Arc::new(second_board);
    recorder.take_the_work_of_the_node_off(row, &second_board);
    run_in_the_helper(&second_writer, 7);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();

    assert!(!its_helpers_are_told_it_is_recorded());
    assert_eq!(saved.events_lost, 0);
    let runs: Vec<_> = slices_of_the_file_at(&saved.path)
        .into_iter()
        .filter(|slice| slice.under_the_track.as_deref() == Some("The Show"))
        .collect();
    let mut ticks: Vec<_> = runs.iter().map(|run| run.fact("tick").unwrap()).collect();
    ticks.sort_unstable();
    assert_eq!(ticks, ["2", "3", "7"]);
    assert!(
        runs.iter()
            .all(|run| run.fact("tick_counts") == Some("beat"))
    );
    #[cfg(unix)]
    assert!(
        runs.iter()
            .all(|run| run.fact("thread_processor_time_ns").is_some())
    );
    assert_eq!(
        Arc::strong_count(&second_board),
        1,
        "a recording that ended holds no helper's board"
    );
}

#[test]
fn a_runtime_shutting_down_saves_the_recording_under_way_and_starts_no_other() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let start = |project_id| {
        recordings.start_a_recording_of_the_project(the_show(project_id), None, None, |_| None)
    };
    let under_way = start("show").unwrap();
    recordings.end_every_recording_as_the_runtime_shuts_down();

    let refusal = start("another-show").unwrap_err();
    assert!(refusal.to_string().contains("shutting down"), "{refusal}");
    assert_eq!(
        recordings
            .stop_the_recording(&under_way.recording_id)
            .unwrap()
            .ended_because,
        WhyARecordingEndedOnTheWire::RuntimeShutDown
    );
}

#[test]
fn a_run_a_helper_writes_reads_back_as_it_was_measured() {
    let counted = [
        WhatARecordedTickCounts::AnIntervalOfItsOwn,
        WhatARecordedTickCounts::TheProjectsBeat,
        WhatARecordedTickCounts::TheProjectsSteps,
    ];
    for tick_counts in counted.map(Some).into_iter().chain([None]) {
        let measured = MeasuredNodeRun {
            ran_on: WhereARunRan::default(),
            ticks_skipped: 0,
            began_at_ns: 5,
            elapsed_ns: 7,
            thread_processor_time_ns: tick_counts.map(|_| 0),
            tick: tick_counts.map(|counts| TickOfARecordedRun {
                index: -3,
                counts,
                beat_epoch: 2,
            }),
        };
        assert_eq!(
            MeasuredNodeRun::as_a_helper_wrote_it(&measured.as_a_helper_writes_it(true)),
            measured
        );
    }
}
