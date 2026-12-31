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
    /// How old the content it read was.
    pub content_read: ContentReadOnOneLink,
}

pub(super) const NANOSECONDS_IN_A_SECOND: u64 = 1_000_000_000;

/// When one message was read, and the time its content is stamped with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ContentReadAtOneMoment")]
#[repr(C)]
pub struct ContentReadAtOneMoment {
    /// On the machine's monotonic clock; zero where nothing was read.
    pub read_at_monotonic_ns: u64,
    /// The message's `timestamp_ns`, on its project's clock.
    pub content_time_ns: i64,
}

impl ContentReadAtOneMoment {
    /// The whole second of the machine's monotonic clock it was read in.
    fn second(&self) -> u64 {
        self.read_at_monotonic_ns / NANOSECONDS_IN_A_SECOND
    }

    fn was_older_when_read_than(&self, other: &Self) -> bool {
        let age =
            |read: &Self| i128::from(read.read_at_monotonic_ns) - i128::from(read.content_time_ns);
        age(self) > age(other)
    }
}

/// The content the reader of one link read in one whole second of the machine's monotonic clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ContentReadInOneSecond")]
#[repr(C)]
pub struct ContentReadInOneSecond {
    /// The message read last.
    pub last: ContentReadAtOneMoment,
    /// The message that was the oldest as it was read.
    pub oldest: ContentReadAtOneMoment,
}

/// The content the reader of one link read in each of the last two seconds it read anything in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ContentReadOnOneLink")]
#[repr(C)]
pub struct ContentReadOnOneLink {
    /// The second of the last read.
    pub latest_second: ContentReadInOneSecond,
    /// The second before that it read anything in.
    pub second_before: ContentReadInOneSecond,
}

impl ContentReadOnOneLink {
    /// Note that `read` was read now.
    pub fn note(&mut self, read: ContentReadAtOneMoment) {
        let latest = &mut self.latest_second;
        if latest.last.second() != read.second() {
            let started = ContentReadInOneSecond {
                last: read,
                oldest: read,
            };
            self.second_before = std::mem::replace(latest, started);
            return;
        }
        latest.last = read;
        if read.was_older_when_read_than(&latest.oldest) {
            latest.oldest = read;
        }
    }

    /// What was read in the second that ended at `second_end_monotonic_ns`, a whole second of the
    /// machine's monotonic clock; `None` where nothing was, or two later seconds have been read in
    /// since.
    pub fn in_the_second_that_ended_at(
        &self,
        second_end_monotonic_ns: u64,
    ) -> Option<ContentReadInOneSecond> {
        let second = (second_end_monotonic_ns / NANOSECONDS_IN_A_SECOND).checked_sub(1)?;
        [self.latest_second, self.second_before]
            .into_iter()
            .find(|read| read.last.read_at_monotonic_ns != 0 && read.last.second() == second)
    }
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
