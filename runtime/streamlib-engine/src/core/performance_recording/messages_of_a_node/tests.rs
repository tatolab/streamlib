// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_marked_message_a_helper_writes_reads_back_as_it_was() {
    for (what_became_of_it, input) in [
        (WhatBecameOfAMessage::Sent(MessageOnItsLink(7)), None),
        (WhatBecameOfAMessage::Read(MessageOnItsLink(8)), Some("in")),
        (WhatBecameOfAMessage::PassedOver(1), Some("in")),
        (WhatBecameOfAMessage::Lost(9), Some("in")),
    ] {
        let marked = MarkedMessage {
            at_ns: 12,
            what_became_of_it,
            channel: "camera/out".into(),
            input: input.map(Arc::from),
        };
        assert_eq!(
            MarkedMessage::as_a_helper_wrote_it(&marked.as_a_helper_writes_it()),
            marked
        );
    }
}

#[test]
fn the_messages_of_a_run_a_helper_writes_read_back_as_they_were() {
    let messages = MessagesOfARun {
        sent: vec![MessageOnItsLink(1), MessageOnItsLink(2)],
        read: vec![MessageOnItsLink(3)],
        past_the_most: 5,
    };
    let mut read_back = MessagesOfARun::default();
    messages.write_as_a_helper(34, |written| {
        assert_eq!(written.its_run_began_at_monotonic_ns, 34);
        read_back.note_what_a_helper_wrote(&written);
    });
    assert_eq!(read_back, messages);
}

/// Fail-without-fix: a run that panicked leaves its thread gathering the messages of the next.
#[test]
fn a_run_that_panics_leaves_its_thread_in_no_run() {
    let panicked = std::panic::catch_unwind(|| {
        gather_the_messages_of_a_run(1, || std::panic::resume_unwind(Box::new("no picture")));
    });
    assert!(panicked.is_err());
    THE_RECORDED_RUN_IN_PROGRESS.with_borrow(|in_progress| assert!(in_progress.is_none()));
}
