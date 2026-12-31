// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;

use super::*;
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::performance_recording::tests::{
    SliceOfAFile, recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::performance_recording::{
    MOST_MESSAGES_RECORDED_OF_A_RUN, PerformanceRecorderOfOneProject,
    PerformanceRecordingsOfThisRuntime, RowOfANodeInRecordings, TakesTheMarkedMessagesOfARow,
};
use crate::iceoryx2::{
    HelperProcessLossCountBoardWriter, Iceoryx2Service, OutputWriterInner,
    a_loss_count_board_and_its_helpers_writer_for_this_test_process,
};

/// What the node `camera` sends on `out`, and nodes that each read it over a link of their own, in a
/// project that is recorded.
struct RecordedMessages {
    _state_directory: tempfile::TempDir,
    recordings: PerformanceRecordingsOfThisRuntime,
    recording_id: String,
    recorder: Arc<PerformanceRecorderOfOneProject>,
    project_clock: ProjectClock,
    channel: Iceoryx2Service,
    output_writer: OutputWriterInner,
    camera: RowOfANodeInRecordings,
}

/// The slices of a recording's file, and how many events it lost.
struct WhatWasRecorded {
    slices: Vec<SliceOfAFile>,
    events_lost: u64,
}

impl RecordedMessages {
    fn over_links(link_ids: &[&str]) -> Self {
        let state_directory =
            crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
        let recordings = recordings_saved_in(state_directory.path());
        let recorder = recordings.recorder_of_the_project("show");
        let camera = recorder.row_of_the_node(&"camera-1".into(), None, "camera");
        let recording_id = recordings
            .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
            .unwrap()
            .recording_id;
        let channel = crate::iceoryx2::Iceoryx2Node::for_this_test_process()
            .open_or_create_service(&unique_suffix("recorded-messages"), 4, 16)
            .unwrap();
        let output_writer = OutputWriterInner::new();
        output_writer.declare_output_ports(["out".to_owned()]);
        output_writer.keep_the_last_message_of_output_ports(["out".to_owned()]);
        output_writer.set_channel_publisher(
            "out",
            &channel,
            channel.create_publisher(64).unwrap(),
            crate::iceoryx2::ChannelEgressConfig {
                service_name: "camera-1/out".to_owned(),
                trust_tier: crate::iceoryx2::ChannelTrustTier::Trusted,
                expected_payload_bytes: 64,
                chunk_ceiling_bytes: crate::iceoryx2::TRUSTED_CHANNEL_CHUNK_CEILING_BYTES,
            },
        );
        for link_id in link_ids {
            output_writer.add_channel_link(
                "out",
                link_id,
                crate::iceoryx2::a_notifier_nothing_listens_on(&unique_suffix("notify")),
            );
        }
        let recorded = Self {
            _state_directory: state_directory,
            recordings,
            recording_id,
            recorder,
            project_clock: ProjectClock::starting_now(ProjectClockSpec::real()),
            channel,
            output_writer,
            camera,
        };
        recorded
            .output_writer
            .records_messages()
            .hand_the_marked_ones_to(recorded.takes_the_marked_messages_of(camera));
        recorded
    }

    fn takes_the_marked_messages_of(
        &self,
        row: RowOfANodeInRecordings,
    ) -> Arc<TakesTheMarkedMessagesOfARow> {
        Arc::new(TakesTheMarkedMessagesOfARow {
            recorder: Arc::clone(&self.recorder),
            row,
        })
    }

    /// The input `in` of a node, fed over the link `link_id` and read as `read_mode`.
    fn an_input_fed_over(&self, link_id: &str, read_mode: ReadMode) -> InputMailboxesInner {
        let mailboxes = InputMailboxesInner::new();
        mailboxes.add_port("in", 16, read_mode);
        mailboxes.add_channel_subscriber(
            "in",
            link_id,
            &InboundLinkName::from("camera-1/out"),
            self.channel.create_subscriber(16).unwrap(),
            crate::iceoryx2::BundleMembersAtTheRead::default(),
        );
        mailboxes
    }

    /// The node `name`, running in this process, and the input it reads.
    fn a_reader(
        &self,
        name: &str,
        link_id: &str,
        read_mode: ReadMode,
    ) -> (RowOfANodeInRecordings, InputMailboxesInner) {
        let row = self.recorder.row_of_the_node(&name.into(), None, name);
        let mailboxes = self.an_input_fed_over(link_id, read_mode);
        mailboxes
            .records_messages()
            .hand_the_marked_ones_to(self.takes_the_marked_messages_of(row));
        (row, mailboxes)
    }

    fn run<R>(&self, row: RowOfANodeInRecordings, run: impl FnOnce() -> R) -> R {
        self.recorder
            .record_a_run_of_the_node(Some(row), &self.project_clock, run)
            .0
    }

    fn send(&self, messages: usize) {
        for _ in 0..messages {
            write_starting_a_group(&self.output_writer, "a picture");
        }
    }

    fn stopped(self) -> WhatWasRecorded {
        let saved = self
            .recordings
            .stop_the_recording(&self.recording_id)
            .unwrap();
        WhatWasRecorded {
            slices: slices_of_the_file_at(&saved.path),
            events_lost: saved.events_lost,
        }
    }
}

impl WhatWasRecorded {
    /// The runs of the node `node`.
    fn runs_of(&self, node: &str) -> Vec<&SliceOfAFile> {
        self.slices
            .iter()
            .filter(|slice| slice.track_name == node)
            .collect()
    }

    /// The marks named `name` under the node `node`.
    fn marks_of(&self, node: &str, name: &str) -> Vec<&SliceOfAFile> {
        self.slices
            .iter()
            .filter(|slice| {
                slice.track_name == "messages"
                    && slice.under_the_track.as_deref() == Some(node)
                    && slice.name == name
            })
            .collect()
    }
}

fn read_all(mailboxes: &InputMailboxesInner) -> usize {
    std::iter::from_fn(|| mailboxes.read_raw("in").unwrap()).count()
}

/// Fail-without-fix: a recording says nothing of which run a node's input came from, or shows
/// three readers of one message as a chain of them.
#[test]
fn a_message_three_nodes_read_is_an_arrow_from_the_run_that_sent_it_to_each_that_read_it() {
    let link_ids = ["L-a", "L-b", "L-c"];
    let recorded = RecordedMessages::over_links(&link_ids);
    let readers =
        link_ids.map(|link_id| recorded.a_reader(link_id, link_id, ReadMode::ReadNextInOrder));
    for _ in 0..2 {
        recorded.run(recorded.camera, || recorded.send(1));
    }
    for (row, mailboxes) in &readers {
        assert_eq!(recorded.run(*row, || read_all(mailboxes)), 2);
    }

    let recorded = recorded.stopped();
    assert_eq!(recorded.events_lost, 0);
    let [first_send, second_send] = recorded.runs_of("camera")[..] else {
        panic!("two runs of the camera: {:?}", recorded.slices);
    };
    let mut every_arrow = BTreeSet::new();
    for (its_place, link_id) in link_ids.into_iter().enumerate() {
        let [reading] = recorded.runs_of(link_id)[..] else {
            panic!("one run of the reader: {:?}", recorded.slices);
        };
        assert_eq!(
            reading.arrows_in,
            [
                first_send.arrows_out[its_place],
                second_send.arrows_out[its_place]
            ]
        );
        every_arrow.extend(reading.arrows_in.iter().copied());
    }
    assert_eq!(every_arrow.len(), 6, "each reader's arrow is its own");
    assert!(recorded.marks_of("camera", "message sent").is_empty());
}

/// Fail-without-fix: what a `newest` input passed over cannot be told from what it read.
#[test]
fn a_message_passed_over_is_marked_and_no_arrow_ends_at_a_run_that_never_read_it() {
    let recorded = RecordedMessages::over_links(&["L-screen"]);
    let (screen, mailboxes) = recorded.a_reader("screen", "L-screen", ReadMode::SkipToLatest);
    recorded.run(recorded.camera, || recorded.send(3));
    recorded.run(screen, || {
        assert!(mailboxes.read_raw("in").unwrap().is_some());
        assert!(mailboxes.read_raw("in").unwrap().is_none());
    });

    let recorded = recorded.stopped();
    let sent = &recorded.runs_of("camera")[0].arrows_out;
    assert_eq!(sent.len(), 3);
    assert_eq!(recorded.runs_of("screen")[0].arrows_in, sent[2..]);
    let passed_over = recorded.marks_of("screen", "messages passed over");
    assert_eq!(passed_over.len(), 2);
    for mark in passed_over {
        assert_eq!(mark.fact("messages"), Some("1"));
        assert_eq!(mark.fact("channel"), Some("camera/out"));
        assert_eq!(mark.fact("input"), Some("in"));
        assert!(mark.arrows_in.is_empty() && mark.arrows_out.is_empty());
    }
}

/// Fail-without-fix: an `ordered` reader that fell behind shows no sign of what it lost.
#[test]
fn messages_an_ordered_input_lost_are_marked_with_how_many() {
    let recorded = RecordedMessages::over_links(&["L-file"]);
    let (file, mailboxes) = recorded.a_reader("file", "L-file", ReadMode::ReadNextInOrder);
    // What a link lost is known from the number of the message before.
    recorded.run(recorded.camera, || recorded.send(1));
    assert_eq!(recorded.run(file, || read_all(&mailboxes)), 1);
    recorded.run(recorded.camera, || recorded.send(40));
    let read = recorded.run(file, || read_all(&mailboxes));
    assert!(read < 40);

    let recorded = recorded.stopped();
    assert_eq!(recorded.runs_of("file")[1].arrows_in.len(), read);
    let lost: usize = recorded
        .marks_of("file", "messages lost")
        .iter()
        .map(|mark| mark.fact("messages").unwrap().parse::<usize>().unwrap())
        .sum();
    assert_eq!(lost + read, 40);
}

/// Fail-without-fix: the arrow points back in time, which Perfetto draws from the reader to the
/// sender.
#[test]
fn a_message_sent_after_the_run_that_reads_it_began_is_a_mark_an_arrow_ends_at() {
    let recorded = RecordedMessages::over_links(&["L-screen"]);
    let (screen, mailboxes) = recorded.a_reader("screen", "L-screen", ReadMode::SkipToLatest);
    recorded.run(screen, || {
        std::thread::scope(|threads| {
            threads.spawn(|| recorded.run(recorded.camera, || recorded.send(1)));
        });
        assert_eq!(read_all(&mailboxes), 1);
    });

    let recorded = recorded.stopped();
    assert!(recorded.runs_of("screen")[0].arrows_in.is_empty());
    let [read] = recorded.marks_of("screen", "message read")[..] else {
        panic!("one mark: {:?}", recorded.slices);
    };
    let sent = recorded.runs_of("camera")[0];
    assert_eq!(read.arrows_in, sent.arrows_out);
    assert!(read.began_at_ns >= sent.began_at_ns);
}

/// Fail-without-fix: what a camera's own thread sends has no beginning an arrow can be drawn from.
#[test]
fn a_message_sent_and_read_by_threads_in_no_run_is_a_mark_at_each_end_of_its_arrow() {
    let recorded = RecordedMessages::over_links(&["L-screen"]);
    let (_, mailboxes) = recorded.a_reader("screen", "L-screen", ReadMode::ReadNextInOrder);
    recorded.send(1);
    assert_eq!(read_all(&mailboxes), 1);

    let recorded = recorded.stopped();
    let [sent] = recorded.marks_of("camera", "message sent")[..] else {
        panic!("one mark: {:?}", recorded.slices);
    };
    let [read] = recorded.marks_of("screen", "message read")[..] else {
        panic!("one mark: {:?}", recorded.slices);
    };
    assert_eq!(sent.arrows_out.len(), 1);
    assert_eq!(sent.arrows_out, read.arrows_in);
    assert_eq!(sent.fact("channel"), Some("camera/out"));
    assert_eq!(sent.fact("input"), None);
}

/// Fail-without-fix: a message sent again for a reader that connected late is two messages sent.
#[test]
fn a_message_sent_again_to_a_late_reader_is_sent_once_and_read_by_each() {
    let recorded = RecordedMessages::over_links(&["L-early", "L-late"]);
    let (early, early_mailboxes) = recorded.a_reader("early", "L-early", ReadMode::ReadNextInOrder);
    recorded.run(recorded.camera, || recorded.send(1));
    assert_eq!(recorded.run(early, || read_all(&early_mailboxes)), 1);
    let (late, late_mailboxes) = recorded.a_reader("late", "L-late", ReadMode::ReadNextInOrder);
    recorded
        .output_writer
        .send_each_kept_message_to_a_reader_it_missed();
    assert_eq!(recorded.run(early, || read_all(&early_mailboxes)), 0);
    assert_eq!(recorded.run(late, || read_all(&late_mailboxes)), 1);

    let recorded = recorded.stopped();
    assert!(recorded.marks_of("camera", "message sent").is_empty());
    let sent = &recorded.runs_of("camera")[0].arrows_out;
    assert_eq!(recorded.runs_of("early")[0].arrows_in, sent[..1]);
    assert_eq!(recorded.runs_of("late")[0].arrows_in, sent[1..]);
}

/// Fail-without-fix: a frame its producer handed out again before the reader reached it is drawn as
/// read by a run that never had it, while the graph counts it lost.
#[test]
fn a_message_its_reader_found_gone_is_lost_and_no_arrow_ends_at_its_run() {
    let recorded = RecordedMessages::over_links(&["L-screen"]);
    let (screen, mailboxes) = recorded.a_reader("screen", "L-screen", ReadMode::SkipToLatest);
    recorded.run(recorded.camera, || recorded.send(1));
    recorded.run(screen, || {
        assert!(mailboxes.read_raw("in").unwrap().is_some());
        mailboxes.count_the_message_last_read_as_lost("in").unwrap();
    });
    recorded.run(screen, || {
        recorded.send(1);
        assert!(mailboxes.read_raw("in").unwrap().is_some());
        mailboxes.count_the_message_last_read_as_lost("in").unwrap();
    });

    let recorded = recorded.stopped();
    for run in recorded.runs_of("screen") {
        assert!(run.arrows_in.is_empty());
    }
    assert!(recorded.marks_of("screen", "message read").is_empty());
    assert_eq!(recorded.marks_of("screen", "messages lost").len(), 2);
}

/// Fail-without-fix: the first message of one member is marked as passed over for the bundle the
/// second member's completed, though the run read both.
#[test]
fn a_run_reading_a_bundle_ends_the_arrow_of_the_message_behind_each_member_once() {
    let recorded = RecordedMessages::over_links(&["L-x", "L-y"]);
    let row = recorded
        .recorder
        .row_of_the_node(&"place-1".into(), None, "place");
    let mailboxes = InputMailboxesInner::new();
    mailboxes.add_port("in", 16, ReadMode::SkipToLatest);
    mailboxes
        .records_messages()
        .hand_the_marked_ones_to(recorded.takes_the_marked_messages_of(row));
    let place = crate::core::descriptors::PinType::Bundle {
        name: None,
        members: vec![
            a_bundle_member(
                "x",
                crate::core::descriptors::PinType::Float { exact_size: None },
                None,
            ),
            a_bundle_member(
                "y",
                crate::core::descriptors::PinType::Float { exact_size: None },
                None,
            ),
        ],
    };
    for (link_id, member) in [("L-x", "x"), ("L-y", "y")] {
        mailboxes.add_channel_subscriber(
            "in",
            link_id,
            &InboundLinkName::from("camera-1/out"),
            recorded.channel.create_subscriber(16).unwrap(),
            crate::iceoryx2::BundleMembersAtTheRead {
                put_into_its_input: Some(super::super::MemberPutAtTheRead {
                    bundle: place.clone(),
                    member: a_bundle_member(
                        member,
                        crate::core::descriptors::PinType::Float { exact_size: None },
                        None,
                    ),
                    put_into: super::super::WhatTheMembersArePutInto::TheWholeBundle,
                }),
                ..Default::default()
            },
        );
    }
    let send_a_number = |number: i64| {
        let packed = crate::core::pin_value_packing::pack_pin_value(
            &crate::core::descriptors::PinType::Float { exact_size: None },
            &serde_json::json!(number),
            0,
        )
        .unwrap();
        recorded
            .output_writer
            .write_bytes_described_by(
                "out",
                &packed.payload,
                number,
                MessageGroupBoundary::StartsGroup,
                packed.payload_descriptor,
            )
            .unwrap();
    };
    for number in 1..=2 {
        recorded.run(recorded.camera, || send_a_number(number));
        recorded.run(row, || assert!(read_all(&mailboxes) > 0));
    }

    let recorded = recorded.stopped();
    let sent = recorded.runs_of("camera");
    let read = recorded.runs_of("place");
    for (sent, read) in sent.iter().zip(&read) {
        assert_eq!(
            sent.arrows_out.iter().collect::<BTreeSet<_>>(),
            read.arrows_in.iter().collect::<BTreeSet<_>>()
        );
        assert_eq!(read.arrows_in.len(), 2);
    }
    assert!(
        recorded
            .marks_of("place", "messages passed over")
            .is_empty()
    );
}

/// An island of one function node that hands on what it reads at `from_outside`.
struct IslandHandingOnWhatItReads {
    mailboxes: std::sync::Weak<InputMailboxesInner>,
    reads_at: [String; 1],
}

impl crate::iceoryx2::FunctionNodeIslandEvaluatedAtEachRead for IslandHandingOnWhatItReads {
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<crate::iceoryx2::FunctionNodeIslandOutputForOneRead> {
        let read = self
            .mailboxes
            .upgrade()
            .expect("the reader outlives its island")
            .read_raw(&self.reads_at[0])?;
        Ok(crate::iceoryx2::FunctionNodeIslandOutputForOneRead {
            value: match read {
                Some(_) => crate::iceoryx2::FunctionNodeIslandOutputValue::ControlValue(vec![1.0]),
                None => crate::iceoryx2::FunctionNodeIslandOutputValue::Nothing,
            },
            evaluated_at_ns: 0,
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        None
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &self.reads_at
    }
}

/// Fail-without-fix: a function node between the two leaves the reader's run with no arrow, the
/// message read while the run was still being judged worth starting.
#[test]
fn a_message_a_function_node_read_ahead_of_the_run_ends_its_arrow_at_that_run() {
    let recorded = RecordedMessages::over_links(&["L-in"]);
    let row = recorded
        .recorder
        .row_of_the_node(&"screen-1".into(), None, "screen");
    let mailboxes = Arc::new(recorded.an_input_fed_over("L-in", ReadMode::SkipToLatest));
    mailboxes
        .records_messages()
        .hand_the_marked_ones_to(recorded.takes_the_marked_messages_of(row));
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "picture",
        Arc::new(IslandHandingOnWhatItReads {
            mailboxes: Arc::downgrade(&mailboxes),
            reads_at: ["in".to_owned()],
        }),
    );
    recorded.run(recorded.camera, || recorded.send(1));
    assert!(mailboxes.any_port_has_data());
    recorded.run(row, || {
        assert!(mailboxes.read_raw("picture").unwrap().is_some());
    });

    let recorded = recorded.stopped();
    assert_eq!(
        recorded.runs_of("screen")[0].arrows_in,
        recorded.runs_of("camera")[0].arrows_out
    );
    assert!(recorded.marks_of("screen", "message read").is_empty());
}

/// Fail-without-fix: a node that sends without end in one run fills the recorder's memory.
#[test]
fn messages_past_the_most_recorded_of_a_run_are_counted_lost() {
    let recorded = RecordedMessages::over_links(&["L-file"]);
    recorded.run(recorded.camera, || {
        recorded.send(MOST_MESSAGES_RECORDED_OF_A_RUN + 44);
    });

    let recorded = recorded.stopped();
    assert_eq!(
        recorded.runs_of("camera")[0].arrows_out.len(),
        MOST_MESSAGES_RECORDED_OF_A_RUN
    );
    assert_eq!(recorded.events_lost, 44);
}

/// Fail-without-fix: a node in a process of its own, as each Python node is, reads and sends with
/// no arrow and no mark.
#[test]
fn what_a_node_in_a_process_of_its_own_sends_and_reads_is_recorded_through_its_board() {
    let recorded = RecordedMessages::over_links(&["L-glow"]);
    let glow = recorded
        .recorder
        .row_of_the_node(&"glow-1".into(), None, "glow");
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorded
        .recorder
        .take_the_work_of_the_node_off(glow, &board);
    let mailboxes = recorded.an_input_fed_over("L-glow", ReadMode::SkipToLatest);
    mailboxes.record_messages_on_the_board(Arc::clone(&writer), || true);
    let run_in_the_helper = |writer: &HelperProcessLossCountBoardWriter| {
        writer.record_a_run_of_its_node(&recorded.project_clock, true, || {
            assert!(mailboxes.read_raw("in").unwrap().is_some());
        });
    };
    recorded.run(recorded.camera, || recorded.send(2));
    run_in_the_helper(&writer);
    recorded.run(recorded.camera, || recorded.send(1));
    run_in_the_helper(&writer);
    recorded.run(recorded.camera, || recorded.send(1));
    assert_eq!(read_all(&mailboxes), 1, "read in no run");

    let recorded = recorded.stopped();
    assert_eq!(recorded.events_lost, 0);
    let sent: Vec<u64> = recorded
        .runs_of("camera")
        .iter()
        .flat_map(|run| run.arrows_out.iter().copied())
        .collect();
    let read_by_each_run: Vec<_> = recorded
        .runs_of("glow")
        .iter()
        .map(|run| run.arrows_in.clone())
        .collect();
    assert_eq!(read_by_each_run, [vec![sent[1]], vec![sent[2]]]);
    let [read] = recorded.marks_of("glow", "message read")[..] else {
        panic!("one mark: {:?}", recorded.slices);
    };
    assert_eq!(read.arrows_in, sent[3..]);
    let [passed_over] = recorded.marks_of("glow", "messages passed over")[..] else {
        panic!("one mark: {:?}", recorded.slices);
    };
    assert_eq!(passed_over.fact("channel"), Some("camera/out"));
    assert_eq!(passed_over.fact("input"), Some("in"));
}
