// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input port fed by a function node island: no channel and no mailbox, the
//! island evaluated each time the port is read.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::error::Result;
use crate::core::performance_recording::{
    MessagesReadAheadOfARun, hold_the_messages_read_ahead_of_a_run,
};
use crate::core::pin_value_packing::{PackedPinValue, control_message_of_channel_values};
use crate::iceoryx2::{InputPortMessagePayload, MessageGroupBoundary, MessageReadFromInputPort};
use streamlib_ipc_types::DataChannelPayloadDescriptor;

/// A message one of an island's inputs read off a channel, as it arrived, which
/// the island hands its reader on unread.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageAFunctionNodeIslandHandsOnUnread {
    /// The payload's bytes; an Image frame's payload is empty, its slot named
    /// by its descriptor.
    pub payload_bytes: Vec<u8>,
    /// What the payload is, exactly as its producer described it.
    pub payload_descriptor: DataChannelPayloadDescriptor,
    /// Its producer's publish stamp.
    pub timestamp_ns: i64,
    /// Whether it opens a group.
    pub group_boundary: MessageGroupBoundary,
    /// What its link lost between the message read before it and this one.
    pub lost_since_last_read: u64,
    /// The tick of the project's beat it was written on, if a run on the beat wrote it.
    pub beat_tick: Option<i64>,
}

impl MessageAFunctionNodeIslandHandsOnUnread {
    /// `message` as an island holds it, its payload copied out of the sample
    /// it arrived in.
    pub fn read_off_its_channel(message: &MessageReadFromInputPort) -> Self {
        Self {
            payload_bytes: message.payload.to_vec(),
            payload_descriptor: message.payload_descriptor,
            timestamp_ns: message.timestamp_ns,
            group_boundary: message.group_boundary,
            lost_since_last_read: message.lost_since_last_read,
            beat_tick: message.beat_tick,
        }
    }
}

/// The value an island's output took for one read, by the kind of message its
/// port carries.
#[derive(Debug, Clone, PartialEq)]
pub enum FunctionNodeIslandOutputValue {
    /// A number, a bool, a Color, a Vector, a Rectangle or a Transform, carried as a control
    /// message: its parts in order, one on each channel.
    ControlValue(Vec<f64>),
    /// A `dict`, as a Records message's msgpack payload.
    RecordsMessage(Vec<u8>),
    /// A String, a Menu, an Asset or a List, packed as its pin type packs it.
    Packed(PackedPinValue),
    /// A message the island read off a channel and hands on unread.
    MessageHandedOnUnread(MessageAFunctionNodeIslandHandsOnUnread),
    /// Nothing at this read: the reader reads no message from the port.
    Nothing,
}

/// The value an island's output took for one read, and the reader's time it
/// was evaluated at.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionNodeIslandOutputForOneRead {
    /// The island output's value.
    pub value: FunctionNodeIslandOutputValue,
    /// The reader's project-clock time the island was evaluated at.
    pub evaluated_at_ns: i64,
}

impl FunctionNodeIslandOutputForOneRead {
    /// Whether a read may take this output, evaluated earlier, in place of
    /// evaluating the island again: a message handed on unread stands until a
    /// read takes it, since evaluating again would drop it, and any other
    /// output stands only while no newer message waits at a reader input port.
    fn still_stands_for_the_next_read(&self, a_message_waits_at_a_reader_input_port: bool) -> bool {
        matches!(
            self.value,
            FunctionNodeIslandOutputValue::MessageHandedOnUnread(_)
        ) || !a_message_waits_at_a_reader_input_port
    }
}

/// The island upstream of one input port, evaluated by the process that reads
/// the port each time it reads it.
pub trait FunctionNodeIslandEvaluatedAtEachRead: Send + Sync {
    /// Evaluate the island at the reader's current time, or hand back the
    /// value already evaluated at that time.
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<FunctionNodeIslandOutputForOneRead>;

    /// The first function node of the island that runs as Python, which only a
    /// read holding the Python interpreter's lock can call; `None` when every
    /// node runs as native code.
    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str>;

    /// The reader's input ports the island's links from outside it arrive at,
    /// which it reads at each evaluation; empty when it reads none.
    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String];
}

/// The pin value an input port reads while nothing is linked into it: the
/// island of no function nodes, stamped with the reader's time at each read.
pub(crate) struct PinValueReadByAnUnlinkedInputPort {
    pin_value: f64,
    project_clock_now_ns: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl PinValueReadByAnUnlinkedInputPort {
    /// `pin_value`, read at the time `project_clock_now_ns` gives.
    pub(crate) fn read_at_the_time_of(
        pin_value: f64,
        project_clock_now_ns: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            pin_value,
            project_clock_now_ns,
        }
    }
}

impl FunctionNodeIslandEvaluatedAtEachRead for PinValueReadByAnUnlinkedInputPort {
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<FunctionNodeIslandOutputForOneRead> {
        Ok(FunctionNodeIslandOutputForOneRead {
            value: FunctionNodeIslandOutputValue::ControlValue(vec![self.pin_value]),
            evaluated_at_ns: (self.project_clock_now_ns)(),
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        None
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &[]
    }
}

/// The output a readiness judgment evaluated, and the messages the island read for it.
struct OutputEvaluatedByAReadinessJudgment {
    output: FunctionNodeIslandOutputForOneRead,
    messages_read: MessagesReadAheadOfARun,
}

/// One input port an island feeds, how many reads it has answered, and the
/// output a readiness judgment evaluated that no read has taken yet.
pub(crate) struct InputPortFedByAFunctionNodeIsland {
    island: Arc<dyn FunctionNodeIslandEvaluatedAtEachRead>,
    reads_answered: AtomicU64,
    /// Held for the next read, so judging readiness neither steps a stateful
    /// node a second time nor drops a message the island hands on unread.
    output_evaluated_by_a_readiness_judgment:
        parking_lot::Mutex<Option<OutputEvaluatedByAReadinessJudgment>>,
}

impl InputPortFedByAFunctionNodeIsland {
    pub(crate) fn evaluated_by(island: Arc<dyn FunctionNodeIslandEvaluatedAtEachRead>) -> Self {
        Self {
            island,
            reads_answered: AtomicU64::new(0),
            output_evaluated_by_a_readiness_judgment: parking_lot::Mutex::new(None),
        }
    }

    /// The port fed by `island` in place of the island that fed it before,
    /// counting reads on from where that one stopped, so the reader's sample
    /// positions never step back.
    pub(crate) fn evaluated_by_in_place_of(
        island: Arc<dyn FunctionNodeIslandEvaluatedAtEachRead>,
        island_port_it_replaces: &Self,
    ) -> Self {
        Self {
            island,
            reads_answered: AtomicU64::new(
                island_port_it_replaces
                    .reads_answered
                    .load(Ordering::Relaxed),
            ),
            output_evaluated_by_a_readiness_judgment: parking_lot::Mutex::new(None),
        }
    }

    /// The first function node the island runs as Python, if any.
    pub(crate) fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        self.island.the_first_function_node_it_runs_as_python()
    }

    /// The reader's input ports the island's links from outside it arrive at.
    pub(crate) fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        self.island
            .the_reader_input_ports_its_links_from_outside_it_arrive_at()
    }

    /// Whether a read now would hand out a message, the island evaluated at
    /// most once for the judgment and the read that follows it.
    /// `a_message_waits_at_a_reader_input_port` says whether a message arrived
    /// that the island has not yet read.
    pub(crate) fn a_read_would_return_something(
        &self,
        a_message_waits_at_a_reader_input_port: bool,
    ) -> Result<bool> {
        let mut output_evaluated_by_a_readiness_judgment =
            self.output_evaluated_by_a_readiness_judgment.lock();
        let judged_output = match output_evaluated_by_a_readiness_judgment.take() {
            Some(judged_output)
                if judged_output
                    .output
                    .still_stands_for_the_next_read(a_message_waits_at_a_reader_input_port) =>
            {
                judged_output
            }
            superseded => {
                if let Some(superseded) = superseded {
                    superseded.messages_read.record_as_read();
                }
                let (output, messages_read) = hold_the_messages_read_ahead_of_a_run(|| {
                    self.island.evaluate_the_island_output_for_this_read()
                });
                match output {
                    Ok(output) => OutputEvaluatedByAReadinessJudgment {
                        output,
                        messages_read,
                    },
                    Err(refusal) => {
                        messages_read.record_as_read();
                        return Err(refusal);
                    }
                }
            }
        };
        let a_read_would_return_something = !matches!(
            judged_output.output.value,
            FunctionNodeIslandOutputValue::Nothing
        );
        *output_evaluated_by_a_readiness_judgment = Some(judged_output);
        Ok(a_read_would_return_something)
    }

    /// Whether the output a readiness judgment evaluated is a message handed on
    /// unread that was written on a tick of the project's beat past
    /// `newest_beat_tick`, which a read capped there leaves held for a later read.
    pub(crate) fn holds_a_message_handed_on_written_past(&self, newest_beat_tick: i64) -> bool {
        self.output_evaluated_by_a_readiness_judgment
            .lock()
            .as_ref()
            .is_some_and(|judged_output| match &judged_output.output.value {
                FunctionNodeIslandOutputValue::MessageHandedOnUnread(message) => message
                    .beat_tick
                    .is_some_and(|beat_tick| beat_tick > newest_beat_tick),
                _ => false,
            })
    }

    /// Whether the port should wake a reactive reader: a message that arrived
    /// at a reader input port wakes it only when the island would hand
    /// something out for it, and a message the island hands on unread keeps
    /// waking it until a read takes it, as a message queued at a port does.
    pub(crate) fn wakes_its_reader(
        &self,
        a_message_waits_at_a_reader_input_port: bool,
    ) -> Result<bool> {
        if a_message_waits_at_a_reader_input_port {
            return self.a_read_would_return_something(true);
        }
        Ok(self
            .output_evaluated_by_a_readiness_judgment
            .lock()
            .as_ref()
            .is_some_and(|judged_output| {
                matches!(
                    judged_output.output.value,
                    FunctionNodeIslandOutputValue::MessageHandedOnUnread(_)
                )
            }))
    }

    /// The island's output for this read, or `None` when it hands out nothing:
    /// the output a readiness judgment evaluated while it still stands, or
    /// else the island evaluated now. A control value is carried as a control
    /// message, one f64 sample on each of its channels at rate 0, which states
    /// no regular rate; a `dict` as a Records message; a message handed on
    /// unread as it arrived.
    pub(crate) fn read_the_island_output(
        &self,
        a_message_waits_at_a_reader_input_port: bool,
    ) -> Result<Option<MessageReadFromInputPort>> {
        let judged_output = self
            .output_evaluated_by_a_readiness_judgment
            .lock()
            .take()
            .and_then(|judged_output| {
                judged_output.messages_read.record_as_read();
                judged_output
                    .output
                    .still_stands_for_the_next_read(a_message_waits_at_a_reader_input_port)
                    .then_some(judged_output.output)
            });
        let output = match judged_output {
            Some(judged_output) => judged_output,
            None => self.island.evaluate_the_island_output_for_this_read()?,
        };
        let (payload_bytes, payload_descriptor) = match output.value {
            FunctionNodeIslandOutputValue::Nothing => return Ok(None),
            FunctionNodeIslandOutputValue::MessageHandedOnUnread(message) => {
                return Ok(Some(MessageReadFromInputPort {
                    payload: InputPortMessagePayload::OwnedBytes(message.payload_bytes),
                    timestamp_ns: message.timestamp_ns,
                    group_boundary: message.group_boundary,
                    lost_since_last_read: message.lost_since_last_read,
                    payload_descriptor: message.payload_descriptor,
                    beat_tick: message.beat_tick,
                }));
            }
            FunctionNodeIslandOutputValue::ControlValue(channel_values) => {
                let PackedPinValue {
                    payload_descriptor,
                    payload,
                } = control_message_of_channel_values(
                    &channel_values,
                    self.reads_answered.fetch_add(1, Ordering::Relaxed),
                );
                (payload, payload_descriptor)
            }
            FunctionNodeIslandOutputValue::RecordsMessage(records_message_payload) => {
                self.reads_answered.fetch_add(1, Ordering::Relaxed);
                (
                    records_message_payload,
                    DataChannelPayloadDescriptor::records_message(),
                )
            }
            FunctionNodeIslandOutputValue::Packed(PackedPinValue {
                payload_descriptor,
                payload,
            }) => {
                self.reads_answered.fetch_add(1, Ordering::Relaxed);
                (payload, payload_descriptor)
            }
        };
        Ok(Some(MessageReadFromInputPort {
            payload: InputPortMessagePayload::OwnedBytes(payload_bytes),
            timestamp_ns: output.evaluated_at_ns,
            group_boundary: MessageGroupBoundary::StartsGroup,
            lost_since_last_read: 0,
            payload_descriptor,
            beat_tick: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use streamlib_ipc_types::{ChannelsBlockDescriptorBody, ChannelsBlockSampleType};

    use super::*;

    struct IslandAnsweringOneValue(FunctionNodeIslandOutputValue);

    impl FunctionNodeIslandEvaluatedAtEachRead for IslandAnsweringOneValue {
        fn evaluate_the_island_output_for_this_read(
            &self,
        ) -> Result<FunctionNodeIslandOutputForOneRead> {
            Ok(FunctionNodeIslandOutputForOneRead {
                value: self.0.clone(),
                evaluated_at_ns: 42,
            })
        }

        fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
            None
        }

        fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
            &[]
        }
    }

    #[test]
    fn a_control_value_is_one_f64_sample_on_one_channel_at_no_regular_rate() {
        let port = InputPortFedByAFunctionNodeIsland::evaluated_by(Arc::new(
            IslandAnsweringOneValue(FunctionNodeIslandOutputValue::ControlValue(vec![0.25])),
        ));
        let message = port.read_the_island_output(false).unwrap().unwrap();
        assert_eq!(message.payload.bytes(), 0.25f64.to_le_bytes());
        assert_eq!(message.timestamp_ns, 42);
        let block =
            ChannelsBlockDescriptorBody::from_descriptor_body(&message.payload_descriptor.body);
        assert_eq!(block.sample_rate, 0);
        assert_eq!(block.channel_count, 1);
        assert_eq!(block.samples_per_channel, 1);
        assert_eq!(block.sample_type, ChannelsBlockSampleType::F64 as u32);
        assert_eq!(block.start_sample, 0);
        assert_eq!(
            ChannelsBlockDescriptorBody::from_descriptor_body(
                &port
                    .read_the_island_output(false)
                    .unwrap()
                    .unwrap()
                    .payload_descriptor
                    .body
            )
            .start_sample,
            1
        );
    }

    #[test]
    fn a_color_is_one_f64_sample_on_each_of_four_channels_in_its_order() {
        let port =
            InputPortFedByAFunctionNodeIsland::evaluated_by(Arc::new(IslandAnsweringOneValue(
                FunctionNodeIslandOutputValue::ControlValue(vec![1.0, 0.5, 0.2, 0.75]),
            )));
        let message = port.read_the_island_output(false).unwrap().unwrap();
        assert_eq!(
            message.payload.bytes(),
            [1.0f64, 0.5, 0.2, 0.75]
                .iter()
                .flat_map(|part| part.to_le_bytes())
                .collect::<Vec<u8>>()
        );
        let block =
            ChannelsBlockDescriptorBody::from_descriptor_body(&message.payload_descriptor.body);
        assert_eq!(
            (
                block.channel_count,
                block.samples_per_channel,
                block.sample_rate
            ),
            (4, 1, 0)
        );
    }

    #[test]
    fn a_dict_is_one_records_message_carrying_its_msgpack_payload() {
        let records_message_payload = vec![0x81, 0xa1, b'k', 0x01];
        let port =
            InputPortFedByAFunctionNodeIsland::evaluated_by(Arc::new(IslandAnsweringOneValue(
                FunctionNodeIslandOutputValue::RecordsMessage(records_message_payload.clone()),
            )));
        let message = port.read_the_island_output(false).unwrap().unwrap();
        assert_eq!(message.payload.bytes(), records_message_payload);
        assert_eq!(message.timestamp_ns, 42);
        assert_eq!(
            message.payload_descriptor,
            DataChannelPayloadDescriptor::records_message()
        );
    }
}
