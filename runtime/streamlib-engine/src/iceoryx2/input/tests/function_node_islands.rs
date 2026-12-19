// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::iceoryx2::{
    FunctionNodeIslandEvaluatedAtEachRead, FunctionNodeIslandOutputForOneRead,
    FunctionNodeIslandOutputValue,
};

struct IslandAnsweringOneHalf;

impl FunctionNodeIslandEvaluatedAtEachRead for IslandAnsweringOneHalf {
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<FunctionNodeIslandOutputForOneRead> {
        Ok(FunctionNodeIslandOutputForOneRead {
            value: FunctionNodeIslandOutputValue::ControlValue(vec![0.5]),
            evaluated_at_ns: 0,
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        None
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &[]
    }
}

struct IslandRunningOneNodeAsPython;

impl FunctionNodeIslandEvaluatedAtEachRead for IslandRunningOneNodeAsPython {
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<FunctionNodeIslandOutputForOneRead> {
        Ok(FunctionNodeIslandOutputForOneRead {
            value: FunctionNodeIslandOutputValue::ControlValue(vec![0.5]),
            evaluated_at_ns: 0,
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        Some("tally")
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &[]
    }
}

const GATE_READER_INPUT_PORT: &str = "function_node_island_input_l-counter";

/// A Gate's island: it reads the newest message at its reader input port
/// at each evaluation and hands it on unread while open.
struct GateIslandReadingALinkFromOutsideIt {
    open: std::sync::atomic::AtomicBool,
    evaluations: std::sync::atomic::AtomicUsize,
    reader_input_ports: Vec<String>,
    mailboxes_it_reads: std::sync::OnceLock<std::sync::Weak<InputMailboxesInner>>,
}

impl GateIslandReadingALinkFromOutsideIt {
    fn feeding_value_of(
        mailboxes: &Arc<InputMailboxesInner>,
    ) -> (Arc<Self>, TestChannelPublisherNumberingItsSends) {
        Self::feeding_value_of_a_reader_input_port_read_as(mailboxes, ReadMode::ReadNextInOrder)
    }

    fn feeding_value_of_a_reader_input_port_read_as(
        mailboxes: &Arc<InputMailboxesInner>,
        reader_input_port_read_mode: ReadMode,
    ) -> (Arc<Self>, TestChannelPublisherNumberingItsSends) {
        let gate_island = Arc::new(Self {
            open: std::sync::atomic::AtomicBool::new(true),
            evaluations: std::sync::atomic::AtomicUsize::new(0),
            reader_input_ports: vec![GATE_READER_INPUT_PORT.to_string()],
            mailboxes_it_reads: std::sync::OnceLock::new(),
        });
        gate_island
            .mailboxes_it_reads
            .set(Arc::downgrade(mailboxes))
            .unwrap();
        mailboxes.add_port(GATE_READER_INPUT_PORT, 8, reader_input_port_read_mode);
        let counter_publisher = a_test_link_into(mailboxes, GATE_READER_INPUT_PORT);
        mailboxes.feed_an_input_port_from_a_function_node_island(
            "value",
            Arc::clone(&gate_island) as Arc<dyn FunctionNodeIslandEvaluatedAtEachRead>,
        );
        (gate_island, counter_publisher)
    }

    fn set_open(&self, open: bool) {
        self.open.store(open, std::sync::atomic::Ordering::SeqCst);
    }

    fn evaluations(&self) -> usize {
        self.evaluations.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl FunctionNodeIslandEvaluatedAtEachRead for GateIslandReadingALinkFromOutsideIt {
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<FunctionNodeIslandOutputForOneRead> {
        self.evaluations
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mailboxes = self.mailboxes_it_reads.get().unwrap().upgrade().unwrap();
        let mut newest_message = None;
        while let Some(message) = mailboxes.read_raw(GATE_READER_INPUT_PORT)? {
            newest_message = Some(message);
        }
        let value = match newest_message {
            Some(message) if self.open.load(std::sync::atomic::Ordering::SeqCst) => {
                FunctionNodeIslandOutputValue::MessageHandedOnUnread(
                    crate::iceoryx2::MessageAFunctionNodeIslandHandsOnUnread::read_off_its_channel(
                        &message,
                    ),
                )
            }
            _ => FunctionNodeIslandOutputValue::Nothing,
        };
        Ok(FunctionNodeIslandOutputForOneRead {
            value,
            evaluated_at_ns: 0,
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        None
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &self.reader_input_ports
    }
}

#[test]
fn a_closed_gate_wakes_no_reader_and_reports_no_data_however_many_messages_arrive() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of(&mailboxes);
    gate_island.set_open(false);
    publish_one_frame(&counter_publisher, "count", b"1");
    publish_one_frame(&counter_publisher, "count", b"2");

    assert!(
        !mailboxes.any_port_has_data(),
        "a message the closed gate hands nothing out for wakes no reader"
    );
    assert!(
        !mailboxes.any_port_has_data(),
        "and it does not wake the reader on the next judgment either"
    );
    assert!(!mailboxes.has_data("value"));
    assert!(mailboxes.read_raw("value").unwrap().is_none());
    assert_eq!(
        gate_island.evaluations(),
        1,
        "only the judgment the messages arrived for evaluates the island; the has_data \
         and the read after it take what it evaluated"
    );
}

#[test]
fn an_open_gate_wakes_its_reader_until_a_read_takes_the_message_it_judged() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of(&mailboxes);
    assert!(!mailboxes.any_port_has_data());
    assert!(!mailboxes.has_data("value"));
    assert!(mailboxes.read_raw("value").unwrap().is_none());

    publish_one_frame(&counter_publisher, "count", b"1");
    assert!(mailboxes.any_port_has_data());
    assert!(
        mailboxes.any_port_has_data(),
        "a message handed on unread keeps waking the reader until a read takes it"
    );
    let evaluations_before_the_read = gate_island.evaluations();
    gate_island.set_open(false);
    assert!(mailboxes.has_data("value"));
    let message = mailboxes.read_raw("value").unwrap().unwrap();
    assert_eq!(message.payload.bytes(), b"1");
    assert_eq!(
        gate_island.evaluations(),
        evaluations_before_the_read,
        "the read takes the message the judgment evaluated rather than dropping it"
    );
    assert!(!mailboxes.any_port_has_data());
    assert!(mailboxes.read_raw("value").unwrap().is_none());
}

#[test]
fn a_reader_that_never_reads_the_gated_port_is_not_woken_again_once_the_gate_closes() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of(&mailboxes);
    gate_island.set_open(false);
    for count in 0..5u8 {
        publish_one_frame(&counter_publisher, "count", &[count]);
        assert!(!mailboxes.any_port_has_data());
    }
    gate_island.set_open(true);
    publish_one_frame(&counter_publisher, "count", b"6");
    assert!(mailboxes.any_port_has_data());
    let message = mailboxes.read_raw("value").unwrap().unwrap();
    assert_eq!(
        message.payload.bytes(),
        b"6",
        "a message the closed gate passed over is not handed on once it opens"
    );
}

/// A message an open gate hands on unread keeps the tick of the project's beat
/// it was written on, as a read straight off its channel does; one written on
/// no tick still carries none.
///
/// Fail-without-fix: the island holds no tick, so the reader reads `None` for
/// the message of tick 7.
#[test]
fn a_message_handed_on_unread_keeps_the_beat_tick_it_was_written_on() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (_gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of(&mailboxes);

    counter_publisher
        .send_numbered_written_on_the_beat_tick(&TestChannelSample::carrying(0, b"7"), Some(7));
    let of_tick_seven = mailboxes.read_raw("value").unwrap().unwrap();
    publish_one_frame(&counter_publisher, "count", b"off");
    let of_no_tick = mailboxes.read_raw("value").unwrap().unwrap();

    assert_eq!(of_tick_seven.payload.bytes(), b"7");
    assert_eq!(of_tick_seven.beat_tick, Some(7));
    assert_eq!(of_no_tick.payload.bytes(), b"off");
    assert_eq!(of_no_tick.beat_tick, None);
}

/// The payload and beat tick `value` hands a run of a reactive node following
/// the project's beat on `tick`, if any.
fn read_the_gated_value_in_a_followers_run_on(
    mailboxes: &InputMailboxesInner,
    tick: i64,
) -> Option<(Vec<u8>, Option<i64>)> {
    use crate::core::execution::continuous_schedule::{
        TicksOfANodesRuns, WhatTheTickCounts, run_on_a_tick,
    };
    const PERIOD_NS: i64 = 50_000_000;
    let run = TicksOfANodesRuns::counting(
        WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
        PERIOD_NS,
    )
    .of_a_run_due(tick, tick * PERIOD_NS, 0);
    run_on_a_tick(run, || {
        mailboxes
            .read_raw("value")
            .unwrap()
            .map(|message| (message.payload.to_vec(), message.beat_tick))
    })
}

/// A readiness judgment, made between a follower's runs, evaluates the island,
/// which reads its `newest` reader input port with no run's tick to cap it.
/// The message of tick 7 it hands on waits for the run on tick 7: the run on
/// tick 6 reads nothing from it, as it would from the `newest` port itself.
///
/// Fail-without-fix: the run on tick 6 reads the message of tick 7 the
/// judgment held.
#[test]
fn a_message_an_island_judged_it_hands_on_waits_for_the_followers_run_on_its_tick() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (_gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of_a_reader_input_port_read_as(
            &mailboxes,
            ReadMode::SkipToLatest,
        );
    counter_publisher
        .send_numbered_written_on_the_beat_tick(&TestChannelSample::carrying(0, b"7"), Some(7));

    assert!(
        mailboxes.any_port_has_data(),
        "the judgment finds the message the island hands on"
    );
    assert_eq!(
        read_the_gated_value_in_a_followers_run_on(&mailboxes, 6),
        None,
        "the run on tick 6 reads no message written on tick 7"
    );
    assert!(
        mailboxes.any_port_has_data(),
        "the held message still wakes the reader"
    );
    assert_eq!(
        read_the_gated_value_in_a_followers_run_on(&mailboxes, 7),
        Some((b"7".to_vec(), Some(7))),
        "the run on tick 7 reads the message the judgment held, never dropped"
    );
}

/// An island that reads its reader input port in order hands its message to
/// the follower's next run whatever tick wrote it, as a port read in order
/// hands every message to the run that drains it.
#[test]
fn a_message_an_island_reads_in_order_reaches_the_followers_next_run_whatever_its_tick() {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    let (_gate_island, counter_publisher) =
        GateIslandReadingALinkFromOutsideIt::feeding_value_of(&mailboxes);
    counter_publisher
        .send_numbered_written_on_the_beat_tick(&TestChannelSample::carrying(0, b"7"), Some(7));

    assert!(mailboxes.any_port_has_data());
    assert_eq!(
        read_the_gated_value_in_a_followers_run_on(&mailboxes, 6),
        Some((b"7".to_vec(), Some(7)))
    );
}

#[test]
fn the_function_node_an_island_runs_as_python_is_named_by_the_port_it_feeds() {
    let mailboxes = InputMailboxesInner::new();
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "brightness",
        Arc::new(IslandAnsweringOneHalf),
    );
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "count",
        Arc::new(IslandRunningOneNodeAsPython),
    );
    assert_eq!(
        mailboxes.the_function_node_run_as_python_by_the_island_feeding("brightness"),
        None
    );
    assert_eq!(
        mailboxes.the_function_node_run_as_python_by_the_island_feeding("count"),
        Some("tally".to_string())
    );
    assert_eq!(
        mailboxes.the_function_node_run_as_python_by_the_island_feeding("unfed"),
        None
    );
}

#[test]
fn an_unlinked_input_port_reads_its_pin_value_until_a_link_feeds_it() {
    let mailboxes = InputMailboxesInner::new();
    let project_clock_now_ns: Arc<dyn Fn() -> i64 + Send + Sync> = Arc::new(|| 1_000);
    mailboxes.read_each_unlinked_input_port_as_its_pin_value(
        HashMap::from([("level".to_string(), 0.25)]),
        Arc::clone(&project_clock_now_ns),
    );
    assert!(mailboxes.has_port("level"));
    assert!(mailboxes.has_data("level"));
    assert!(!mailboxes.any_port_has_data());
    let message = mailboxes.read_raw("level").unwrap().unwrap();
    assert_eq!(message.payload.bytes(), 0.25f64.to_le_bytes());
    assert_eq!(message.timestamp_ns, 1_000);
    assert_eq!(start_sample_of_the_next_read(&mailboxes, "level"), 1);

    mailboxes.read_each_unlinked_input_port_as_its_pin_value(
        HashMap::from([("level".to_string(), 0.75)]),
        Arc::clone(&project_clock_now_ns),
    );
    let message = mailboxes.read_raw("level").unwrap().unwrap();
    assert_eq!(message.payload.bytes(), 0.75f64.to_le_bytes());
    assert_eq!(
        streamlib_ipc_types::ChannelsBlockDescriptorBody::from_descriptor_body(
            &message.payload_descriptor.body,
        )
        .start_sample,
        2,
        "a pin edit counts reads on from where the port was"
    );

    let (_publisher, subscriber) = open_channel_for_one_link("pin/linked", 4);
    mailboxes.add_port("level", 8, ReadMode::SkipToLatest);
    mailboxes.add_channel_subscriber(
        "level",
        "L-lfo",
        &InboundLinkName::from("plfo/result"),
        subscriber,
        crate::iceoryx2::BundleMembersAtTheRead::default(),
    );
    assert!(
        mailboxes.read_raw("level").unwrap().is_none(),
        "a linked port reads its link, which has sent nothing"
    );
    mailboxes.remove_channel_link("L-lfo");
    assert!(mailboxes.read_raw("level").unwrap().is_some());

    mailboxes.read_each_unlinked_input_port_as_its_pin_value(HashMap::new(), project_clock_now_ns);
    assert!(
        !mailboxes.has_port("level"),
        "a port with no pin value and no link left is not one this node reads"
    );
}

/// A node in this process handed its unlinked input values reads a number as itself and a bool
/// as 1 or 0, stamped with its project's time, at its port's cast name; a value of another kind
/// reaches no port.
///
/// Mental-revert: reading a bool as no number leaves `armed` reading nothing; stamping with media
/// time ignores the project clock reached; holding `Wet Mix` under its raw name leaves the read of
/// `wet-mix` with nothing.
#[test]
fn an_unlinked_input_reads_its_number_or_bool_value_at_project_time() {
    use crate::core::context::{ProjectClock, ProjectClockSpec};
    use crate::core::media_clock::MediaClock;

    let mailboxes = InputMailboxesInner::new();
    let one_second_ago_ns = MediaClock::now().as_nanos() as i64 - 1_000_000_000;
    let half_speed_since_a_second_ago = Arc::new(ProjectClock::starting_at(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 1_000,
        },
        one_second_ago_ns,
    ));
    mailboxes.reach_the_project_clock(Arc::clone(&half_speed_since_a_second_ago));
    mailboxes.read_each_unlinked_input_as_its_value(
        serde_json::json!({"gain": 2, "armed": true, "label": "loud", "Wet Mix": 0.5, "!!": 1})
            .as_object()
            .unwrap(),
    );

    let machine_before_ns = MediaClock::now().as_nanos() as i64;
    let gain = mailboxes.read_raw("gain").unwrap().unwrap();
    let machine_after_ns = MediaClock::now().as_nanos() as i64;
    assert_eq!(gain.payload.bytes(), 2.0f64.to_le_bytes());
    assert_eq!(
        mailboxes
            .read_raw("armed")
            .unwrap()
            .unwrap()
            .payload
            .bytes(),
        1.0f64.to_le_bytes()
    );
    assert!(!mailboxes.has_port("label"));
    assert_eq!(
        mailboxes
            .read_raw("wet-mix")
            .unwrap()
            .unwrap()
            .payload
            .bytes(),
        0.5f64.to_le_bytes(),
        "an input is held at its port's cast name, which a read looks up"
    );
    assert!(
        half_speed_since_a_second_ago.project_time_ns_at(machine_before_ns) <= gain.timestamp_ns
            && gain.timestamp_ns
                <= half_speed_since_a_second_ago.project_time_ns_at(machine_after_ns),
        "{} is not the project's time across the read",
        gain.timestamp_ns
    );
}

fn start_sample_of_the_next_read(mailboxes: &InputMailboxesInner, port: &str) -> u64 {
    let message = mailboxes.read_raw(port).unwrap().unwrap();
    streamlib_ipc_types::ChannelsBlockDescriptorBody::from_descriptor_body(
        &message.payload_descriptor.body,
    )
    .start_sample
}

#[test]
fn an_island_replacing_the_one_feeding_a_port_carries_its_sample_positions_on() {
    let mailboxes = InputMailboxesInner::new();
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "brightness",
        Arc::new(IslandAnsweringOneHalf),
    );
    assert_eq!(start_sample_of_the_next_read(&mailboxes, "brightness"), 0);
    assert_eq!(start_sample_of_the_next_read(&mailboxes, "brightness"), 1);
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "brightness",
        Arc::new(IslandRunningOneNodeAsPython),
    );
    assert_eq!(start_sample_of_the_next_read(&mailboxes, "brightness"), 2);
    assert_eq!(
        mailboxes.the_function_node_run_as_python_by_the_island_feeding("brightness"),
        Some("tally".to_string()),
        "the replacing island answers the port's reads"
    );
}

#[test]
fn a_port_an_island_stops_feeding_is_no_longer_named_among_the_ports() {
    let mailboxes = InputMailboxesInner::new();
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "brightness",
        Arc::new(IslandAnsweringOneHalf),
    );
    assert!(mailboxes.stop_feeding_an_input_port_from_a_function_node_island("brightness"));
    assert!(!mailboxes.has_port("brightness"));
    assert!(!mailboxes.stop_feeding_an_input_port_from_a_function_node_island("brightness"));
}

#[test]
fn a_port_an_island_feeds_is_named_among_the_ports_once() {
    let mailboxes = InputMailboxesInner::new();
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "brightness",
        Arc::new(IslandAnsweringOneHalf),
    );
    assert!(mailboxes.has_port("brightness"));
    assert_eq!(mailboxes.port_names(), vec!["brightness".to_string()]);
}
