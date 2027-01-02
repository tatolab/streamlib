// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The messages between nodes: arrows from the run that sent one to the run that read it, and
//! marks for those no run did.

use super::super::messages_of_a_node::{
    MarkedMessage, MarkedMessageOfANode, MessageOnItsLink, MessagesOfARun, WhatBecameOfAMessage,
};
use super::*;

/// The arrows that begin at an event and those that end there. Each link's message has one of its
/// own, so a message three nodes read is three arrows rather than a chain.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ArrowsOfAnEvent<'a> {
    begin: &'a [MessageOnItsLink],
    end: &'a [MessageOnItsLink],
}

impl<'a> ArrowsOfAnEvent<'a> {
    pub(super) fn of_a_run(messages: &'a MessagesOfARun) -> Self {
        Self {
            begin: &messages.sent,
            end: &messages.read,
        }
    }

    /// Of the process that made `request`, which nothing but its handling ends.
    pub(super) fn from(request: &'a Option<MessageOnItsLink>) -> Self {
        Self {
            begin: request.as_slice(),
            end: &[],
        }
    }

    /// Of the engine's handling of `request`.
    pub(super) fn to(request: &'a Option<MessageOnItsLink>) -> Self {
        Self {
            begin: &[],
            end: request.as_slice(),
        }
    }

    pub(super) fn drawn_on(self, mut event: ProtobufMessage) -> ProtobufMessage {
        for (field, messages) in [
            (track_event_field::FLOW_IDS, self.begin),
            (track_event_field::TERMINATING_FLOW_IDS, self.end),
        ] {
            for message in messages {
                event = event.with_fixed_64(field, message.0);
            }
        }
        event
    }
}

impl PerfettoTraceEncoder {
    /// Append `marked` to `file_bytes`, a point on its node's track of messages.
    pub(super) fn append_a_marked_message(
        &mut self,
        marked: &MarkedMessageOfANode,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        let MarkedMessageOfANode {
            row,
            marked:
                MarkedMessage {
                    at_ns,
                    what_became_of_it,
                    channel,
                    input,
                },
        } = marked;
        track_of_the_node_written(
            &mut self.node_of_each_track_written,
            *row,
            node_of_the_row,
            file_bytes,
        );
        let track = track_written(
            &mut self.tracks_of_messages_written,
            FIRST_TRACK_OF_MESSAGES,
            *row,
            |_, track| {
                append_a_track(file_bytes, track, "messages", Some(track_of_the_node(*row)));
            },
        );
        let mut facts = vec![(FactName::Channel, FactValue::Text(channel))];
        facts.extend(
            input
                .as_deref()
                .map(|input| (FactName::Input, FactValue::Text(input))),
        );
        let (name, arrows) = match what_became_of_it {
            WhatBecameOfAMessage::Sent(message) => (
                "message sent",
                ArrowsOfAnEvent {
                    begin: std::slice::from_ref(message),
                    end: &[],
                },
            ),
            WhatBecameOfAMessage::Read(message) => (
                "message read",
                ArrowsOfAnEvent {
                    begin: &[],
                    end: std::slice::from_ref(message),
                },
            ),
            WhatBecameOfAMessage::PassedOver(messages) => {
                facts.push((FactName::Messages, FactValue::Unsigned(*messages)));
                ("messages passed over", ArrowsOfAnEvent::default())
            }
            WhatBecameOfAMessage::Lost(messages) => {
                facts.push((FactName::Messages, FactValue::Unsigned(*messages)));
                ("messages lost", ArrowsOfAnEvent::default())
            }
        };
        self.names.append_an_event(
            file_bytes,
            EventOfARecording {
                event_type: INSTANT,
                track,
                name: NameOfAnEvent::SharedWithOthers(name),
                at_ns: at_ns.saturating_sub(self.began_at_monotonic_ns),
                facts: &facts,
                arrows,
            },
        );
    }
}
