// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What becomes of the messages sent on each link, counted at both its ends: its reader counts
//! what it read, passed over and dropped, its source numbers what it sent and notes the first
//! message each reader was connected for. Read together, they say how many still wait.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::OnceLock;

use iceoryx2::identifiers::{UniquePublisherId, UniqueSubscriberId};
use parking_lot::Mutex;
use streamlib_ipc_types::{
    ContentReadAtOneMoment, MessagesOfOneLinkAtItsReader, READERS_ONE_OUTPUT_PORT_HAS_AT_MOST,
    ReaderOfAnOutputPort,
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

    pub(super) fn count_one_read(&self, content_time_ns: i64) {
        self.count(|counted| {
            counted.read += 1;
            counted.content_read.note(ContentReadAtOneMoment {
                read_at_monotonic_ns: now_monotonic_ns(),
                content_time_ns,
            });
        });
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
    /// What each reader before it had counted when it ended.
    pub at_its_earlier_readers: Vec<MessagesOfOneLinkAtItsReader>,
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
            at_its_earlier_readers: Vec::new(),
        }
    }

    /// The same once its reader ended: what it held unread waits no more.
    pub(super) fn with_its_reader_ended(mut self) -> Self {
        self.at_its_earlier_readers
            .push(std::mem::take(&mut self.at_its_reader_now));
        self.dropped_by_its_reader_now = 0;
        self
    }

    /// Add what the readers before this one made of the link's messages.
    pub(super) fn add_earlier_readers(&mut self, earlier: &Self) {
        self.read += earlier.read;
        self.passed_over += earlier.passed_over;
        self.dropped += earlier.dropped;
        self.first_drop_noticed_at_monotonic_ns = earliest(
            self.first_drop_noticed_at_monotonic_ns,
            earlier.first_drop_noticed_at_monotonic_ns,
        );
        self.at_its_earlier_readers.extend(
            earlier
                .at_its_earlier_readers
                .iter()
                .chain([&earlier.at_its_reader_now])
                .filter(|earlier_reader| earlier_reader.publisher != 0),
        );
    }
}

fn earliest(one: Option<u64>, other: Option<u64>) -> Option<u64> {
    one.into_iter().chain(other).min()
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
    /// The first number that publisher sent each reader, by a hash of its subscriber's id, those
    /// that left last kept while there is room.
    pub first_number_sent_to_each_reader: BTreeMap<u64, u64>,
    /// Which of those readers are connected.
    pub connected_readers: BTreeSet<u64>,
    /// The first numbers sent by the port's publishers before it, summed for each reader.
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

#[derive(Default)]
struct NumberingNotedSoFar {
    numbering: NumberingOfAnOutputPort,
    /// The readers that left, the longest gone first.
    readers_that_left: VecDeque<u64>,
}

impl NumberingNotedSoFar {
    fn note_a_send_to(&mut self, publisher: u64, number: u64, connected_readers: BTreeSet<u64>) {
        if self.numbering.publisher != publisher {
            let earlier = std::mem::take(&mut self.numbering);
            self.readers_that_left.clear();
            self.numbering.publisher = publisher;
            self.numbering.add_earlier_publishers(&earlier);
        }
        let numbering = &mut self.numbering;
        self.readers_that_left
            .extend(numbering.connected_readers.difference(&connected_readers));
        self.readers_that_left
            .retain(|reader| !connected_readers.contains(reader));
        for reader in &connected_readers {
            numbering
                .first_number_sent_to_each_reader
                .entry(*reader)
                .or_insert(number);
        }
        numbering.connected_readers = connected_readers;
        while numbering.first_number_sent_to_each_reader.len() > READERS_ONE_OUTPUT_PORT_HAS_AT_MOST
            && let Some(longest_gone) = self.readers_that_left.pop_front()
        {
            numbering
                .first_number_sent_to_each_reader
                .remove(&longest_gone);
        }
    }
}

/// An output port's numbering, noted as it sends.
#[derive(Default)]
pub(super) struct NumberingOfAnOutputPortNotedAsItSends {
    noted: Mutex<NumberingNotedSoFar>,
    mirrors: OnceLock<(NextNumberMirror, ReadersOfAnOutputPortMirror)>,
}

impl NumberingOfAnOutputPortNotedAsItSends {
    pub(super) fn as_noted_so_far(&self) -> NumberingOfAnOutputPort {
        self.noted.lock().numbering.clone()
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
        let connected_readers = readers
            .iter()
            .map(|reader| hash_of_a_port_id(reader.value()))
            .collect();
        noted.note_a_send_to(publisher, number, connected_readers);
        if let Some((_, readers_mirror)) = self.mirrors.get() {
            Self::write_the_readers(&noted.numbering, readers_mirror);
        }
    }

    pub(super) fn note_the_next_number(&self, next_number: u64) {
        self.noted.lock().numbering.next_number = next_number;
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
            next_number_mirror(noted.numbering.next_number);
            Self::write_the_readers(&noted.numbering, readers_mirror);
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
                    is_connected: u64::from(noted.connected_readers.contains(&subscriber)),
                },
            )
            .collect();
        readers_mirror(noted.publisher, &readers);
    }
}

// =============================================================================
// Both ends together
// =============================================================================

impl NumberingOfAnOutputPort {
    /// How many messages sent to `reader` it has not received and may yet; none once it left.
    fn sent_and_not_received_by(&self, reader: &MessagesOfOneLinkAtItsReader) -> u64 {
        if !self.connected_readers.contains(&reader.subscriber) {
            return 0;
        }
        let first_not_received = if reader.publisher == self.publisher {
            reader.last_number_received.saturating_add(1)
        } else {
            self.first_number_sent_to_each_reader
                .get(&reader.subscriber)
                .copied()
                .unwrap_or(self.next_number)
        };
        self.next_number.saturating_sub(first_not_received)
    }

    /// How many messages sent to `reader` were overwritten before the first it received.
    fn overwritten_before_the_first_received_by(
        &self,
        reader: &MessagesOfOneLinkAtItsReader,
    ) -> u64 {
        let first_numbers_sent_to_it: Vec<u64> = [
            &self.first_number_sent_to_each_reader,
            &self.first_numbers_sent_by_earlier_publishers,
        ]
        .into_iter()
        .filter_map(|first_numbers| first_numbers.get(&reader.subscriber).copied())
        .collect();
        if reader.publisher == 0 || first_numbers_sent_to_it.is_empty() {
            return 0;
        }
        reader
            .first_numbers_received
            .saturating_sub(first_numbers_sent_to_it.into_iter().sum())
    }
}

/// What became of the messages sent on one link, from what its readers counted and how its source
/// numbered them; `now_monotonic_ns` is when both were read.
///
/// What was overwritten before a reader first received anything is passed over, or dropped where
/// its input reads each in turn.
pub(crate) fn messages_of_a_link(
    at_its_readers: &MessagesOfALinkAtItsReaders,
    numbered_by_its_source: Option<&NumberingOfAnOutputPort>,
    now_monotonic_ns: u64,
) -> GraphLinkMessagesOnTheWire {
    let at_its_reader = &at_its_readers.at_its_reader_now;
    let still_with_its_reader = at_its_reader.arrived.saturating_sub(
        at_its_reader.read + at_its_reader.passed_over + at_its_readers.dropped_by_its_reader_now,
    );
    let still_in_the_ring =
        numbered_by_its_source.map_or(0, |source| source.sent_and_not_received_by(at_its_reader));
    let mut messages = GraphLinkMessagesOnTheWire {
        sent: 0,
        read: at_its_readers.read,
        passed_over: at_its_readers.passed_over,
        dropped: at_its_readers.dropped,
        waiting: still_in_the_ring + still_with_its_reader,
        first_drop_noticed_ms_ago: None,
    };
    let mut first_drop_noticed_at = at_its_readers.first_drop_noticed_at_monotonic_ns;
    for reader in at_its_readers
        .at_its_earlier_readers
        .iter()
        .chain([at_its_reader])
    {
        let overwritten = numbered_by_its_source.map_or(0, |source| {
            source.overwritten_before_the_first_received_by(reader)
        });
        if reader.a_message_passed_over_is_lost == 0 {
            messages.passed_over += overwritten;
        } else if overwritten > 0 {
            messages.dropped += overwritten;
            first_drop_noticed_at = earliest(
                first_drop_noticed_at,
                Some(reader.first_received_at_monotonic_ns),
            );
        }
    }
    messages.first_drop_noticed_ms_ago = first_drop_noticed_at
        .map(|noticed_at| now_monotonic_ns.saturating_sub(noticed_at) / 1_000_000);
    messages.sent = messages.read + messages.passed_over + messages.dropped + messages.waiting;
    messages
}

#[cfg(test)]
mod tests;
