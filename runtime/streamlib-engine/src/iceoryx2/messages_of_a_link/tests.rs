// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const READER: u64 = 7;
const SOURCE: u64 = 40;
const MS: u64 = 1_000_000;

fn numbered_up_to(
    next_number: u64,
    first_number_sent_to_the_reader: u64,
) -> NumberingOfAnOutputPort {
    NumberingOfAnOutputPort {
        publisher: SOURCE,
        next_number,
        first_number_sent_to_each_reader: BTreeMap::from([(
            READER,
            first_number_sent_to_the_reader,
        )]),
        connected_readers: BTreeSet::from([READER]),
        ..NumberingOfAnOutputPort::default()
    }
}

fn a_reader_that_received_nothing() -> MessagesOfOneLinkAtItsReader {
    MessagesOfOneLinkAtItsReader {
        subscriber: READER,
        ..MessagesOfOneLinkAtItsReader::default()
    }
}

/// `[sent, read, passed over, dropped, waiting]`.
fn counts(messages: &GraphLinkMessagesOnTheWire) -> [u64; 5] {
    [
        messages.sent,
        messages.read,
        messages.passed_over,
        messages.dropped,
        messages.waiting,
    ]
}

#[test]
fn everything_sent_to_a_reader_that_never_read_waits() {
    let at_its_readers =
        MessagesOfALinkAtItsReaders::of_its_only_reader(a_reader_that_received_nothing(), 0);
    let messages = messages_of_a_link(&at_its_readers, Some(&numbered_up_to(130, 100)), 0);
    assert_eq!(counts(&messages), [30, 0, 0, 0, 30]);
}

#[test]
fn what_was_sent_before_the_reader_connected_is_taken_off() {
    let counted = MessagesOfOneLinkAtItsReader {
        publisher: SOURCE,
        last_number_received: 104,
        first_numbers_received: 100,
        arrived: 5,
        read: 2,
        passed_over: 2,
        ..a_reader_that_received_nothing()
    };
    let at_its_readers = MessagesOfALinkAtItsReaders::of_its_only_reader(counted, 0);
    let messages = messages_of_a_link(&at_its_readers, Some(&numbered_up_to(108, 100)), 0);
    assert_eq!(
        counts(&messages),
        [8, 2, 2, 0, 4],
        "one still with its reader and three in the ring"
    );
}

/// Fail-without-fix: what a crashed reader held unread is shown waiting until it is restarted.
#[test]
fn what_a_reader_that_ended_had_not_read_waits_no_more_and_its_counts_stay() {
    let counted = MessagesOfOneLinkAtItsReader {
        publisher: SOURCE,
        last_number_received: 104,
        first_numbers_received: 100,
        arrived: 5,
        read: 2,
        passed_over: 1,
        ..a_reader_that_received_nothing()
    };
    let its_reader_ended =
        MessagesOfALinkAtItsReaders::of_its_only_reader(counted, 0).with_its_reader_ended();
    let source = numbered_up_to(108, 100);
    let messages = messages_of_a_link(&its_reader_ended, Some(&source), 0);
    assert_eq!(counts(&messages), [3, 2, 1, 0, 0]);
    let mut restarted =
        MessagesOfALinkAtItsReaders::of_its_only_reader(MessagesOfOneLinkAtItsReader::default(), 0);
    restarted.add_earlier_readers(&its_reader_ended);
    let messages = messages_of_a_link(&restarted, Some(&source), 0);
    assert_eq!(counts(&messages), [3, 2, 1, 0, 0]);
}

/// Mental-revert: without the number of the first message sent to the reader, 1,200 messages a
/// node missed while it loaded its model vanish from the link when it first reads.
#[test]
fn what_the_ring_overwrote_before_the_first_read_is_passed_over_or_dropped_as_its_input_reads() {
    let counted = |a_message_passed_over_is_lost| MessagesOfOneLinkAtItsReader {
        publisher: SOURCE,
        last_number_received: 1300,
        first_numbers_received: 1300,
        arrived: 1,
        read: 1,
        first_received_at_monotonic_ns: 5 * MS,
        a_message_passed_over_is_lost,
        ..a_reader_that_received_nothing()
    };
    let source = numbered_up_to(1301, 100);
    let of = |counted| {
        messages_of_a_link(
            &MessagesOfALinkAtItsReaders::of_its_only_reader(counted, 0),
            Some(&source),
            25 * MS,
        )
    };
    let newest = of(counted(0));
    assert_eq!(counts(&newest), [1201, 1, 1200, 0, 0]);
    assert_eq!(newest.first_drop_noticed_ms_ago, None);
    let ordered = of(counted(1));
    assert_eq!(counts(&ordered), [1201, 1, 0, 1200, 0]);
    assert_eq!(ordered.first_drop_noticed_ms_ago, Some(20));
}

#[test]
fn a_source_that_was_replaced_numbers_from_zero_and_nothing_sent_before_it_is_counted_again() {
    let counted = MessagesOfOneLinkAtItsReader {
        publisher: SOURCE,
        last_number_received: 109,
        first_numbers_received: 100,
        arrived: 10,
        read: 10,
        ..a_reader_that_received_nothing()
    };
    let mut replaced = NumberingOfAnOutputPort {
        publisher: SOURCE + 1,
        next_number: 4,
        first_number_sent_to_each_reader: BTreeMap::from([(READER, 0)]),
        connected_readers: BTreeSet::from([READER]),
        ..NumberingOfAnOutputPort::default()
    };
    replaced.add_earlier_publishers(&numbered_up_to(110, 100));

    let before_it_is_read = messages_of_a_link(
        &MessagesOfALinkAtItsReaders::of_its_only_reader(counted, 0),
        Some(&replaced),
        0,
    );
    assert_eq!(counts(&before_it_is_read), [14, 10, 0, 0, 4]);

    let read_since = MessagesOfOneLinkAtItsReader {
        publisher: SOURCE + 1,
        last_number_received: 3,
        arrived: 14,
        read: 14,
        ..counted
    };
    let once_it_is_read = messages_of_a_link(
        &MessagesOfALinkAtItsReaders::of_its_only_reader(read_since, 0),
        Some(&replaced),
        0,
    );
    assert_eq!(counts(&once_it_is_read), [14, 14, 0, 0, 0]);
}

#[test]
fn a_restarted_readers_counts_carry_on_and_what_waited_for_the_one_before_is_taken_off() {
    let before = MessagesOfALinkAtItsReaders::of_its_only_reader(
        MessagesOfOneLinkAtItsReader {
            subscriber: READER + 1,
            publisher: SOURCE,
            last_number_received: 20,
            arrived: 21,
            read: 9,
            passed_over: 7,
            first_drop_noticed_at_monotonic_ns: 2 * MS,
            ..MessagesOfOneLinkAtItsReader::default()
        },
        3,
    );
    let mut now =
        MessagesOfALinkAtItsReaders::of_its_only_reader(a_reader_that_received_nothing(), 0);
    now.add_earlier_readers(&before);
    let messages = messages_of_a_link(&now, Some(&numbered_up_to(52, 50)), 12 * MS);
    assert_eq!(counts(&messages), [21, 9, 7, 3, 2]);
    assert_eq!(messages.first_drop_noticed_ms_ago, Some(10));
}

#[test]
fn a_link_whose_source_is_out_of_sight_counts_what_its_reader_holds() {
    let counted = MessagesOfOneLinkAtItsReader {
        publisher: SOURCE,
        first_numbers_received: 100,
        last_number_received: 103,
        arrived: 4,
        read: 1,
        ..a_reader_that_received_nothing()
    };
    let at_its_readers = MessagesOfALinkAtItsReaders::of_its_only_reader(counted, 0);
    assert_eq!(
        counts(&messages_of_a_link(&at_its_readers, None, 0)),
        [4, 1, 0, 0, 3]
    );
}

/// Mental-revert: forget each reader's first message as it leaves, and the 1,184 messages a node
/// dropped while it loaded its model come back out of the count when it crashes.
#[test]
fn what_a_reader_never_received_stays_dropped_once_it_is_restarted() {
    const RESTARTED: u64 = READER + 1;
    let of_the_first = MessagesOfALinkAtItsReaders::of_its_only_reader(
        MessagesOfOneLinkAtItsReader {
            publisher: SOURCE,
            last_number_received: 1284,
            first_numbers_received: 1284,
            arrived: 1,
            read: 1,
            first_received_at_monotonic_ns: 5 * MS,
            a_message_passed_over_is_lost: 1,
            ..a_reader_that_received_nothing()
        },
        0,
    );
    let mut noted = NumberingNotedSoFar::default();
    noted.note_a_send_to(SOURCE, 100, BTreeSet::from([READER]));
    noted.numbering.next_number = 1285;
    let before_it_ends = messages_of_a_link(&of_the_first, Some(&noted.numbering), 25 * MS);
    assert_eq!(counts(&before_it_ends), [1185, 1, 0, 1184, 0]);

    noted.note_a_send_to(SOURCE, 1285, BTreeSet::new());
    noted.numbering.next_number = 1400;
    let while_it_is_gone = messages_of_a_link(&of_the_first, Some(&noted.numbering), 25 * MS);
    assert_eq!(
        while_it_is_gone, before_it_ends,
        "nothing more is sent to a reader that left"
    );

    noted.note_a_send_to(SOURCE, 1400, BTreeSet::from([RESTARTED]));
    noted.numbering.next_number = 1403;
    let mut of_both = MessagesOfALinkAtItsReaders::of_its_only_reader(
        MessagesOfOneLinkAtItsReader {
            subscriber: RESTARTED,
            ..MessagesOfOneLinkAtItsReader::default()
        },
        0,
    );
    let mut left_by_the_ones_before = MessagesOfALinkAtItsReaders::default();
    left_by_the_ones_before.add_earlier_readers(&of_the_first);
    of_both.add_earlier_readers(&left_by_the_ones_before);
    let once_restarted = messages_of_a_link(&of_both, Some(&noted.numbering), 25 * MS);
    assert_eq!(counts(&once_restarted), [1188, 1, 0, 1184, 3]);
    assert_eq!(once_restarted.first_drop_noticed_ms_ago, Some(20));
}

#[test]
fn the_readers_that_left_longest_ago_are_forgotten_first_and_the_connected_ones_never() {
    const MOST: u64 = READERS_ONE_OUTPUT_PORT_HAS_AT_MOST as u64;
    let mut noted = NumberingNotedSoFar::default();
    for viewer in 0..MOST + 5 {
        noted.note_a_send_to(SOURCE, viewer, BTreeSet::from([1000 + viewer, READER]));
    }
    let kept = &noted.numbering.first_number_sent_to_each_reader;
    assert_eq!(kept.len(), READERS_ONE_OUTPUT_PORT_HAS_AT_MOST);
    assert_eq!(kept.get(&READER), Some(&0));
    assert!(!kept.contains_key(&1000));
    assert_eq!(kept.get(&(1000 + MOST + 4)), Some(&(MOST + 4)));
}
