// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What becomes of the messages sent on each link, counted at both its ends: its reader counts
//! what it read, passed over and dropped, its source numbers what it sent and notes the first
//! message each reader was connected for. Read together, they say how many still wait.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use iceoryx2::identifiers::{UniquePublisherId, UniqueSubscriberId};
use parking_lot::Mutex;
use streamlib_ipc_types::{
    MessagesOfOneLinkAtItsReader, READERS_ONE_OUTPUT_PORT_HAS_AT_MOST, ReaderOfAnOutputPort,
};
use streamlib_runtime_client_contract::local_api_wire_contract::GraphLinkMessagesOnTheWire;

use crate::core::media_clock::MediaClock;
use crate::core::stable_short_id::fnv1a_64_hash_of_each_in_turn;

fn now_monotonic_ns() -> u64 {
    MediaClock::now().as_nanos() as u64
}

fn hash_of_a_port_id(id: u128) -> u64 {
    fnv1a_64_hash_of_each_in_turn([&id.to_le_bytes()])
}

// =============================================================================
// At the link's reader
// =============================================================================

/// Where a link's messages are also written each time they move, for a reader in another process.
pub(super) type MessagesOfALinkMirror = Box<dyn Fn(MessagesOfOneLinkAtItsReader) + Send + Sync>;

/// What one link's reader has made of its messages, counted as it goes.
#[derive(Default)]
pub(super) struct MessagesOfALinkCountedAtItsReader {
    counted: Mutex<MessagesOfOneLinkAtItsReader>,
    mirror: OnceLock<MessagesOfALinkMirror>,
}

impl MessagesOfALinkCountedAtItsReader {
    fn count(&self, count: impl FnOnce(&mut MessagesOfOneLinkAtItsReader)) {
        let mut counted = self.counted.lock();
        count(&mut counted);
        if let Some(mirror) = self.mirror.get() {
            mirror(*counted);
        }
    }

    pub(super) fn as_counted_so_far(&self) -> MessagesOfOneLinkAtItsReader {
        *self.counted.lock()
    }

    pub(super) fn read_through(&self, subscriber: UniqueSubscriberId) {
        self.count(|counted| counted.subscriber = hash_of_a_port_id(subscriber.value()));
    }

    /// Count the message numbered `number` by `publisher` as received, the ring having overwritten
    /// `overwritten` just before it.
    pub(super) fn count_one_received(
        &self,
        publisher: UniquePublisherId,
        number: u64,
        overwritten: u64,
        a_message_passed_over_is_lost: bool,
    ) {
        let publisher = hash_of_a_port_id(publisher.value());
        self.count(|counted| {
            if counted.publisher != publisher {
                counted.publisher = publisher;
                counted.first_numbers_received += number;
            }
            if counted.first_received_at_monotonic_ns == 0 {
                counted.first_received_at_monotonic_ns = now_monotonic_ns();
            }
            counted.last_number_received = number;
            counted.arrived += 1 + overwritten;
            counted.a_message_passed_over_is_lost = u64::from(a_message_passed_over_is_lost);
            if !a_message_passed_over_is_lost {
                counted.passed_over += overwritten;
            }
        });
    }

    pub(super) fn count_one_read(&self) {
        self.count(|counted| counted.read += 1);
    }

    pub(super) fn count_one_passed_over(&self) {
        self.count(|counted| counted.passed_over += 1);
    }

    /// Note that a message of the link's was dropped now; only the first time counts.
    pub(super) fn note_a_drop(&self) {
        self.count(|counted| {
            if counted.first_drop_noticed_at_monotonic_ns == 0 {
                counted.first_drop_noticed_at_monotonic_ns = now_monotonic_ns();
            }
        });
    }

    /// Take back one message counted read, which its reader found lost.
    pub(super) fn take_back_one_read(&self) {
        self.count(|counted| counted.read = counted.read.saturating_sub(1));
    }

    /// Write the counts through `mirror` as they stand and each time they move, or hand it back
    /// where they have one.
    pub(super) fn mirror_into(
        &self,
        mirror: MessagesOfALinkMirror,
    ) -> Result<(), MessagesOfALinkMirror> {
        self.mirror.set(mirror)?;
        self.count(|_| {});
        Ok(())
    }
}

/// What became of one link's messages at its reader, over every reader it has had.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagesOfALinkAtItsReaders {
    pub read: u64,
    pub passed_over: u64,
    pub dropped: u64,
    /// When the first drop was noticed, on the machine's monotonic clock.
    pub first_drop_noticed_at_monotonic_ns: Option<u64>,
    /// What the reader it has now counted, and how many of `dropped` it dropped.
    pub at_its_reader_now: MessagesOfOneLinkAtItsReader,
    pub dropped_by_its_reader_now: u64,
}

impl MessagesOfALinkAtItsReaders {
    /// A link that has had one reader, which counted `counted` and dropped `dropped`.
    pub(super) fn of_its_only_reader(counted: MessagesOfOneLinkAtItsReader, dropped: u64) -> Self {
        Self {
            read: counted.read,
            passed_over: counted.passed_over,
            dropped,
            first_drop_noticed_at_monotonic_ns: (counted.first_drop_noticed_at_monotonic_ns != 0)
                .then_some(counted.first_drop_noticed_at_monotonic_ns),
            at_its_reader_now: counted,
            dropped_by_its_reader_now: dropped,
        }
    }

    /// Add what the readers before this one made of the link's messages.
    pub(super) fn add_earlier_readers(&mut self, earlier: &Self) {
        self.read += earlier.read;
        self.passed_over += earlier.passed_over;
        self.dropped += earlier.dropped;
        self.first_drop_noticed_at_monotonic_ns = earlier
            .first_drop_noticed_at_monotonic_ns
            .or(self.first_drop_noticed_at_monotonic_ns);
    }
}

// =============================================================================
// At the link's source
// =============================================================================

/// Where an output port's readers are also written as the ones connected change.
pub(super) type ReadersOfAnOutputPortMirror =
    Box<dyn Fn(u64, &[ReaderOfAnOutputPort]) + Send + Sync>;

/// Where the number of an output port's next message is also written.
pub(super) type NextNumberMirror = Box<dyn Fn(u64) + Send + Sync>;

/// How an output port numbers its messages, and the first one each reader was connected for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumberingOfAnOutputPort {
    /// A hash of the id of the publisher the port has now; zero before its first send.
    pub publisher: u64,
    /// The number its next message is given.
    pub next_number: u64,
    /// The first number that publisher sent each reader, by a hash of its subscriber's id.
    pub first_number_sent_to_each_reader: BTreeMap<u64, u64>,
    /// The same of the port's publishers before it, summed.
    pub first_numbers_sent_by_earlier_publishers: BTreeMap<u64, u64>,
}

impl NumberingOfAnOutputPort {
    /// Add what the port's publishers before this one sent first.
    pub(super) fn add_earlier_publishers(&mut self, earlier: &Self) {
        for (subscriber, first_number) in earlier
            .first_numbers_sent_by_earlier_publishers
            .iter()
            .chain(&earlier.first_number_sent_to_each_reader)
        {
            *self
                .first_numbers_sent_by_earlier_publishers
                .entry(*subscriber)
                .or_default() += first_number;
        }
    }
}

/// An output port's numbering, noted as it sends.
#[derive(Default)]
pub(super) struct NumberingOfAnOutputPortNotedAsItSends {
    noted: Mutex<NumberingOfAnOutputPort>,
    mirrors: OnceLock<(NextNumberMirror, ReadersOfAnOutputPortMirror)>,
}

impl NumberingOfAnOutputPortNotedAsItSends {
    pub(super) fn as_noted_so_far(&self) -> NumberingOfAnOutputPort {
        self.noted.lock().clone()
    }

    /// Note that `publisher` sent the message numbered `number` while `readers` were connected.
    pub(super) fn note_a_send_to(
        &self,
        publisher: UniquePublisherId,
        number: u64,
        readers: &[UniqueSubscriberId],
    ) {
        let publisher = hash_of_a_port_id(publisher.value());
        let mut noted = self.noted.lock();
        if noted.publisher != publisher {
            let earlier = std::mem::take(&mut *noted);
            noted.publisher = publisher;
            noted.add_earlier_publishers(&earlier);
        }
        let first_numbers = &mut noted.first_number_sent_to_each_reader;
        let first_numbers_now: BTreeMap<u64, u64> = readers
            .iter()
            .map(|reader| hash_of_a_port_id(reader.value()))
            .map(|reader| {
                (
                    reader,
                    first_numbers.get(&reader).copied().unwrap_or(number),
                )
            })
            .collect();
        *first_numbers = first_numbers_now;
        if let Some((_, readers_mirror)) = self.mirrors.get() {
            Self::write_the_readers(&noted, readers_mirror);
        }
    }

    pub(super) fn note_the_next_number(&self, next_number: u64) {
        self.noted.lock().next_number = next_number;
        if let Some((next_number_mirror, _)) = self.mirrors.get() {
            next_number_mirror(next_number);
        }
    }

    /// Write the numbering through `mirrors` as it stands and each time it moves; `false` where
    /// it has them already.
    pub(super) fn mirror_into(
        &self,
        next_number_mirror: NextNumberMirror,
        readers_mirror: ReadersOfAnOutputPortMirror,
    ) -> bool {
        if self
            .mirrors
            .set((next_number_mirror, readers_mirror))
            .is_err()
        {
            return false;
        }
        if let Some((next_number_mirror, readers_mirror)) = self.mirrors.get() {
            let noted = self.noted.lock();
            next_number_mirror(noted.next_number);
            Self::write_the_readers(&noted, readers_mirror);
        }
        true
    }

    fn write_the_readers(
        noted: &NumberingOfAnOutputPort,
        readers_mirror: &ReadersOfAnOutputPortMirror,
    ) {
        let readers: Vec<ReaderOfAnOutputPort> = noted
            .first_number_sent_to_each_reader
            .iter()
            .take(READERS_ONE_OUTPUT_PORT_HAS_AT_MOST)
            .map(
                |(&subscriber, &first_number_sent_to_it)| ReaderOfAnOutputPort {
                    subscriber,
                    first_number_sent_to_it,
                },
            )
            .collect();
        readers_mirror(noted.publisher, &readers);
    }
}

// =============================================================================
// Both ends together
// =============================================================================

/// What became of the messages sent on one link, from what its reader counted and how its source
/// numbered them; `now_monotonic_ns` is when both were read.
///
/// What was sent before the reader first received anything, and no longer waits for it, was
/// overwritten unseen: passed over, or dropped where its input reads each in turn.
pub(crate) fn messages_of_a_link(
    at_its_readers: &MessagesOfALinkAtItsReaders,
    numbered_by_its_source: Option<&NumberingOfAnOutputPort>,
    now_monotonic_ns: u64,
) -> GraphLinkMessagesOnTheWire {
    let at_its_reader = &at_its_readers.at_its_reader_now;
    let received_from_a_publisher = at_its_reader.publisher != 0;
    let (still_in_the_ring, overwritten_unseen) = numbered_by_its_source.map_or((0, 0), |source| {
        let first_number_sent_to_it = source
            .first_number_sent_to_each_reader
            .get(&at_its_reader.subscriber);
        let from_this_publisher =
            received_from_a_publisher && at_its_reader.publisher == source.publisher;
        let still_in_the_ring = if from_this_publisher {
            source
                .next_number
                .saturating_sub(at_its_reader.last_number_received.saturating_add(1))
        } else {
            first_number_sent_to_it.map_or(0, |first| source.next_number.saturating_sub(*first))
        };
        let first_number_sent_before = source
            .first_numbers_sent_by_earlier_publishers
            .get(&at_its_reader.subscriber);
        let overwritten_unseen = match (first_number_sent_to_it, first_number_sent_before) {
            (None, None) => 0,
            _ if !received_from_a_publisher => 0,
            (now, before) => at_its_reader.first_numbers_received.saturating_sub(
                now.copied().unwrap_or_default() + before.copied().unwrap_or_default(),
            ),
        };
        (still_in_the_ring, overwritten_unseen)
    });
    let still_with_its_reader = at_its_reader.arrived.saturating_sub(
        at_its_reader.read + at_its_reader.passed_over + at_its_readers.dropped_by_its_reader_now,
    );
    let mut messages = GraphLinkMessagesOnTheWire {
        sent: 0,
        read: at_its_readers.read,
        passed_over: at_its_readers.passed_over,
        dropped: at_its_readers.dropped,
        waiting: still_in_the_ring + still_with_its_reader,
        first_drop_noticed_ms_ago: None,
    };
    let mut first_drop_noticed_at = at_its_readers.first_drop_noticed_at_monotonic_ns;
    if at_its_reader.a_message_passed_over_is_lost == 0 {
        messages.passed_over += overwritten_unseen;
    } else if overwritten_unseen > 0 {
        messages.dropped += overwritten_unseen;
        first_drop_noticed_at = first_drop_noticed_at
            .into_iter()
            .chain([at_its_reader.first_received_at_monotonic_ns])
            .min();
    }
    messages.first_drop_noticed_ms_ago = first_drop_noticed_at
        .map(|noticed_at| now_monotonic_ns.saturating_sub(noticed_at) / 1_000_000);
    messages.sent = messages.read + messages.passed_over + messages.dropped + messages.waiting;
    messages
}

#[cfg(test)]
mod tests;
