// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether an ordered port still holds one of the messages it held as a step
//! began, however those messages left it: read, or evicted by newer ones.

use super::*;
use crate::iceoryx2::input::beat_ticks_of_inbound_links::OrderedMessagesQueuedAtOneMoment;

/// A port two deep, fed by one link, holding `A` and `B` as the step began,
/// with `A` read by the step's first run.
fn a_port_whose_first_of_two_was_read() -> (
    InputMailboxesInner,
    TestChannelPublisherNumberingItsSends,
    OrderedMessagesQueuedAtOneMoment,
) {
    let mailboxes = InputMailboxesInner::new();
    mailboxes.add_port("in", 2, ReadMode::ReadNextInOrder);
    let publisher = a_test_link_into(&mailboxes, "in");
    publish_one_frame(&publisher, "out", b"A");
    publish_one_frame(&publisher, "out", b"B");
    let queued_as_the_step_began = mailboxes.ordered_messages_queued_now();
    assert_eq!(queued_as_the_step_began.most_on_one_port(), 2);
    assert_eq!(
        mailboxes.read_raw("in").unwrap().unwrap().payload.to_vec(),
        b"A"
    );
    (mailboxes, publisher, queued_as_the_step_began)
}

/// `B` is still queued behind a later `C`, so the step runs again for it.
#[test]
fn a_port_still_holding_a_message_counted_as_the_step_began_holds_one_of_them() {
    let (mailboxes, publisher, queued_as_the_step_began) = a_port_whose_first_of_two_was_read();
    publish_one_frame(&publisher, "out", b"C");

    assert!(mailboxes.an_in_order_port_holds_a_message_of(&queued_as_the_step_began));
}

/// `C` and `D` arrive and `D` evicts `B`: no message the step began with is
/// left, so the step runs no more for them.
///
/// Fail-without-fix: count only the reads, one of the two, and the port reads
/// as still holding a message of the step, so the step runs again on `C`.
#[test]
fn a_port_whose_messages_counted_as_the_step_began_were_evicted_holds_none_of_them() {
    let (mailboxes, publisher, queued_as_the_step_began) = a_port_whose_first_of_two_was_read();
    publish_one_frame(&publisher, "out", b"C");
    publish_one_frame(&publisher, "out", b"D");

    assert!(!mailboxes.an_in_order_port_holds_a_message_of(&queued_as_the_step_began));
    assert_eq!(
        payloads_and_losses_read_off(&mailboxes, "in")
            .into_iter()
            .map(|(payload, _)| payload)
            .collect::<Vec<_>>(),
        ["C", "D"]
    );
}
