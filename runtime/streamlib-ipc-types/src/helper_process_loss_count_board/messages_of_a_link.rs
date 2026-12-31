// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

use crate::{MAX_DESTINATIONS_PER_CHANNEL, RESERVED_PUBLISHER_SUBSCRIBER_SLOTS_PER_CHANNEL};

/// The most readers one output port's channel admits at once.
pub const READERS_ONE_OUTPUT_PORT_HAS_AT_MOST: usize =
    MAX_DESTINATIONS_PER_CHANNEL + RESERVED_PUBLISHER_SUBSCRIBER_SLOTS_PER_CHANNEL;

/// What the reader of one link has made of the messages sent on it, one sent again left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("MessagesOfOneLinkAtItsReader")]
#[repr(C)]
pub struct MessagesOfOneLinkAtItsReader {
    /// A hash of the id of the subscriber the link is read through.
    pub subscriber: u64,
    /// A hash of the id of the publisher that sent the last message received; zero before the
    /// first.
    pub publisher: u64,
    /// The number that publisher gave it.
    pub last_number_received: u64,
    /// The number of the first message received from each publisher, summed.
    pub first_numbers_received: u64,
    /// Messages received, and those the ring overwrote between two that were.
    pub arrived: u64,
    /// Messages read, without the ones the reader then counted lost.
    pub read: u64,
    /// Messages passed over for a newer one, or that gave the reader nothing it could read.
    pub passed_over: u64,
    /// When the first message was received, on the machine's monotonic clock; zero before it.
    pub first_received_at_monotonic_ns: u64,
    /// When the first drop was noticed, on the machine's monotonic clock; zero before one.
    pub first_drop_noticed_at_monotonic_ns: u64,
    /// Nonzero where a message passed over is lost: its input reads each in turn.
    pub a_message_passed_over_is_lost: u64,
}

/// One reader an output port has or had, and the first message sent to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ReaderOfAnOutputPort")]
#[repr(C)]
pub struct ReaderOfAnOutputPort {
    /// A hash of the id of the subscriber it reads through.
    pub subscriber: u64,
    /// The number of the first message sent while it was connected.
    pub first_number_sent_to_it: u64,
    /// Nonzero while it is connected.
    pub is_connected: u64,
}

/// The readers of one output port's channel, and those that left it last while there is room,
/// written as the ones connected change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("ReadersOfAnOutputPortBoardEntry")]
#[repr(C)]
pub struct ReadersOfAnOutputPortBoardEntry {
    /// The generation of the channel they read; zero before any write.
    pub wiring_generation: u64,
    /// A hash of the id of the port's publisher.
    pub publisher: u64,
    /// How many of `readers` are given.
    pub reader_count: u64,
    /// The readers, the first `reader_count` of them given.
    pub readers: [ReaderOfAnOutputPort; READERS_ONE_OUTPUT_PORT_HAS_AT_MOST],
}

impl Default for ReadersOfAnOutputPortBoardEntry {
    fn default() -> Self {
        Self {
            wiring_generation: 0,
            publisher: 0,
            reader_count: 0,
            readers: [ReaderOfAnOutputPort::default(); READERS_ONE_OUTPUT_PORT_HAS_AT_MOST],
        }
    }
}

impl ReadersOfAnOutputPortBoardEntry {
    /// The readers given.
    pub fn readers_given(&self) -> &[ReaderOfAnOutputPort] {
        let given = usize::try_from(self.reader_count).unwrap_or(usize::MAX);
        &self.readers[..given.min(self.readers.len())]
    }
}
