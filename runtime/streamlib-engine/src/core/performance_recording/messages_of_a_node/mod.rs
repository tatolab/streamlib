// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The messages a node sent and read while its project was recorded.
//!
//! What a run sent and read is part of the run, which a recording draws an arrow out of or into.
//! Anything else is a mark of its own: a message sent or read by another thread of the node's,
//! read by a run that began before it was sent, passed over for a newer one, or lost.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use iceoryx2::identifiers::UniquePublisherId;
use streamlib_ipc_types::{
    A_MESSAGE_A_HELPERS_NODE_READ, A_MESSAGE_A_HELPERS_NODE_SENT, HelperProcessMessageOfItsNode,
    MESSAGES_A_HELPERS_NODE_LOST, MESSAGES_A_HELPERS_NODE_PASSED_OVER,
    MESSAGES_PAST_THE_MOST_RECORDED_OF_A_RUN,
};

use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::media_clock::MediaClock;
use crate::core::stable_short_id::fnv1a_64_hash_of_each_in_turn;
use crate::iceoryx2::{HelperProcessLossCountBoardWriter, InboundLinkName};

/// The most messages one run is recorded to send, and to read.
pub(crate) const MOST_MESSAGES_RECORDED_OF_A_RUN: usize = 256;

/// What one message is known by on one link, the same to the node that sends it and the one that
/// reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MessageOnItsLink(pub(super) u64);

impl MessageOnItsLink {
    /// The message `publisher` numbered `sequence_number`, on the link `link_id`.
    pub(crate) fn of(publisher: UniquePublisherId, sequence_number: u64, link_id: &str) -> Self {
        Self(fnv1a_64_hash_of_each_in_turn([
            &publisher.value().to_le_bytes(),
            link_id.as_bytes(),
            &sequence_number.to_le_bytes(),
        ]))
    }
}

/// What became of a message at a node, or of several at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatBecameOfAMessage {
    Sent(MessageOnItsLink),
    Read(MessageOnItsLink),
    /// An input that reads the newest passed so many over for a newer one.
    PassedOver(u64),
    /// So many were lost on their way to an input that reads each.
    Lost(u64),
}

/// A message that is no part of a run, as a recording marks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkedMessage {
    /// When, on the machine's monotonic clock.
    pub(super) at_ns: u64,
    pub(super) what_became_of_it: WhatBecameOfAMessage,
    /// The channel it was on: the node that sent it with the output it was sent on.
    pub(super) channel: Arc<str>,
    /// The input it was for; `None` for one sent.
    pub(super) input: Option<Arc<str>>,
}

/// A marked message of one node of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MarkedMessageOfANode {
    pub(super) row: RowOfANodeInRecordings,
    pub(super) marked: MarkedMessage,
}

/// The messages one run sent and read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MessagesOfARun {
    pub(super) sent: Vec<MessageOnItsLink>,
    pub(super) read: Vec<MessageOnItsLink>,
    /// How many more it sent or read than are recorded of one run.
    pub(super) past_the_most: u64,
}

impl MessagesOfARun {
    fn note_sent(&mut self, message: MessageOnItsLink) {
        Self::note(&mut self.sent, &mut self.past_the_most, message);
    }

    fn note_read(&mut self, message: MessageOnItsLink) {
        Self::note(&mut self.read, &mut self.past_the_most, message);
    }

    fn note(noted: &mut Vec<MessageOnItsLink>, past_the_most: &mut u64, message: MessageOnItsLink) {
        if noted.len() < MOST_MESSAGES_RECORDED_OF_A_RUN {
            noted.push(message);
        } else {
            *past_the_most += 1;
        }
    }

    /// Hand `write` each message, of the run that began at `run_began_at_ns`, as the helper that ran
    /// it writes it.
    pub(crate) fn write_as_a_helper(
        &self,
        run_began_at_ns: u64,
        mut write: impl FnMut(HelperProcessMessageOfItsNode),
    ) {
        let of_the_run = HelperProcessMessageOfItsNode {
            at_monotonic_ns: run_began_at_ns,
            its_run_began_at_monotonic_ns: run_began_at_ns,
            messages: 1,
            ..HelperProcessMessageOfItsNode::default()
        };
        for (messages, what_became_of_it) in [
            (&self.sent, A_MESSAGE_A_HELPERS_NODE_SENT),
            (&self.read, A_MESSAGE_A_HELPERS_NODE_READ),
        ] {
            for message in messages {
                write(HelperProcessMessageOfItsNode {
                    on_its_link: message.0,
                    what_became_of_it,
                    ..of_the_run
                });
            }
        }
        if self.past_the_most > 0 {
            write(HelperProcessMessageOfItsNode {
                messages: self.past_the_most,
                what_became_of_it: MESSAGES_PAST_THE_MOST_RECORDED_OF_A_RUN,
                ..of_the_run
            });
        }
    }

    /// Note what a helper wrote as `written`, a message of this run.
    pub(super) fn note_what_a_helper_wrote(&mut self, written: &HelperProcessMessageOfItsNode) {
        let message = MessageOnItsLink(written.on_its_link);
        match written.what_became_of_it {
            A_MESSAGE_A_HELPERS_NODE_SENT => self.note_sent(message),
            A_MESSAGE_A_HELPERS_NODE_READ => self.note_read(message),
            _ => self.past_the_most += written.messages,
        }
    }
}

impl MarkedMessage {
    pub(crate) fn as_a_helper_writes_it(&self) -> HelperProcessMessageOfItsNode {
        let (what_became_of_it, on_its_link, messages) = match self.what_became_of_it {
            WhatBecameOfAMessage::Sent(message) => (A_MESSAGE_A_HELPERS_NODE_SENT, message.0, 1),
            WhatBecameOfAMessage::Read(message) => (A_MESSAGE_A_HELPERS_NODE_READ, message.0, 1),
            WhatBecameOfAMessage::PassedOver(messages) => {
                (MESSAGES_A_HELPERS_NODE_PASSED_OVER, 0, messages)
            }
            WhatBecameOfAMessage::Lost(messages) => (MESSAGES_A_HELPERS_NODE_LOST, 0, messages),
        };
        HelperProcessMessageOfItsNode {
            at_monotonic_ns: self.at_ns,
            on_its_link,
            messages,
            what_became_of_it,
            channel: HelperProcessMessageOfItsNode::name_that_fits(&self.channel),
            input: HelperProcessMessageOfItsNode::name_that_fits(
                self.input.as_deref().unwrap_or_default(),
            ),
            ..HelperProcessMessageOfItsNode::default()
        }
    }

    pub(super) fn as_a_helper_wrote_it(written: &HelperProcessMessageOfItsNode) -> Self {
        let message = MessageOnItsLink(written.on_its_link);
        let input = written.input_written();
        Self {
            at_ns: written.at_monotonic_ns,
            what_became_of_it: match written.what_became_of_it {
                A_MESSAGE_A_HELPERS_NODE_SENT => WhatBecameOfAMessage::Sent(message),
                A_MESSAGE_A_HELPERS_NODE_READ => WhatBecameOfAMessage::Read(message),
                MESSAGES_A_HELPERS_NODE_PASSED_OVER => {
                    WhatBecameOfAMessage::PassedOver(written.messages)
                }
                _ => WhatBecameOfAMessage::Lost(written.messages),
            },
            channel: written.channel_written().into(),
            input: (!input.is_empty()).then(|| input.into()),
        }
    }
}

/// The run a thread is in the middle of while its project is recorded.
struct RecordedRunInProgress {
    began_at_ns: u64,
    messages: MessagesOfARun,
    read_though_sent_later: Vec<ReadThoughSentLater>,
}

/// A message a run read though it was sent after the run began: a mark, handed over once the run
/// ends, unless the run finds what it names gone.
struct ReadThoughSentLater {
    message: MessageOnItsLink,
    takes: Arc<dyn TakesTheMarkedMessagesOfANode>,
    marked: MarkedMessage,
}

thread_local! {
    static THE_RECORDED_RUN_IN_PROGRESS: RefCell<Option<RecordedRunInProgress>> =
        const { RefCell::new(None) };
}

/// Run `run`, one run of a node that began at `began_at_ns`, and answer what it answered beside
/// the messages it sent and read on this thread.
pub(super) fn gather_the_messages_of_a_run<R>(
    began_at_ns: u64,
    run: impl FnOnce() -> R,
) -> (R, MessagesOfARun) {
    /// Puts back what was in progress however the run ends.
    struct PutsBack(Option<RecordedRunInProgress>);
    impl Drop for PutsBack {
        fn drop(&mut self) {
            THE_RECORDED_RUN_IN_PROGRESS.replace(self.0.take());
        }
    }
    let _puts_back = PutsBack(
        THE_RECORDED_RUN_IN_PROGRESS.replace(Some(RecordedRunInProgress {
            began_at_ns,
            messages: MessagesOfARun::default(),
            read_though_sent_later: Vec::new(),
        })),
    );
    let outcome = run();
    let Some(finished) = THE_RECORDED_RUN_IN_PROGRESS.take() else {
        return (outcome, MessagesOfARun::default());
    };
    for read in finished.read_though_sent_later {
        read.takes.take(read.marked);
    }
    (outcome, finished.messages)
}

/// Takes the marked messages of one node while its project is recorded.
pub(crate) trait TakesTheMarkedMessagesOfANode: Send + Sync {
    fn its_project_is_recorded(&self) -> bool;
    fn take(&self, marked: MarkedMessage);
}

/// Takes the marked messages of a node a helper runs onto the helper's board.
struct TakesTheMarkedMessagesOfAHelpersNode {
    /// The helper's process: one it forks has a copy of what it holds, and marks nothing.
    helper_process_id: u32,
    board: Arc<HelperProcessLossCountBoardWriter>,
    its_project_is_recorded: fn() -> bool,
}

impl TakesTheMarkedMessagesOfANode for TakesTheMarkedMessagesOfAHelpersNode {
    fn its_project_is_recorded(&self) -> bool {
        (self.its_project_is_recorded)()
    }

    fn take(&self, marked: MarkedMessage) {
        if std::process::id() == self.helper_process_id {
            self.board
                .write_a_message_of_its_node(marked.as_a_helper_writes_it());
        }
    }
}

/// Records what became of the messages of the node whose links these are; nothing before the node
/// is known.
#[derive(Default)]
pub(crate) struct RecordsTheMessagesOfANode(OnceLock<Arc<dyn TakesTheMarkedMessagesOfANode>>);

impl RecordsTheMessagesOfANode {
    pub(crate) fn hand_the_marked_ones_to(&self, takes: Arc<dyn TakesTheMarkedMessagesOfANode>) {
        let _ = self.0.set(takes);
    }

    pub(crate) fn hand_the_marked_ones_to_the_board(
        &self,
        board: Arc<HelperProcessLossCountBoardWriter>,
        its_project_is_recorded: fn() -> bool,
    ) {
        self.hand_the_marked_ones_to(Arc::new(TakesTheMarkedMessagesOfAHelpersNode {
            helper_process_id: std::process::id(),
            board,
            its_project_is_recorded,
        }));
    }

    /// What takes the marked ones, while the node's project is recorded.
    pub(crate) fn while_its_project_is_recorded(
        &self,
    ) -> Option<&Arc<dyn TakesTheMarkedMessagesOfANode>> {
        self.0.get().filter(|takes| takes.its_project_is_recorded())
    }
}

/// Now, as a message sent while its project is recorded carries it: never zero.
pub(crate) fn when_a_recorded_send_begins_ns() -> u64 {
    (MediaClock::now().as_nanos() as u64).max(1)
}

/// Record that this thread sent `messages`, one message on each of its links, at `sent_at_ns` on
/// `channel`: as part of the run it is in, or as marks `takes` takes.
pub(crate) fn record_a_message_sent(
    takes: &dyn TakesTheMarkedMessagesOfANode,
    sent_at_ns: u64,
    channel: &str,
    messages: impl IntoIterator<Item = MessageOnItsLink>,
) {
    THE_RECORDED_RUN_IN_PROGRESS.with_borrow_mut(|in_progress| {
        if let Some(in_progress) = in_progress {
            for message in messages {
                in_progress.messages.note_sent(message);
            }
            return;
        }
        let channel: Arc<str> = channel.into();
        for message in messages {
            takes.take(MarkedMessage {
                at_ns: sent_at_ns,
                what_became_of_it: WhatBecameOfAMessage::Sent(message),
                channel: Arc::clone(&channel),
                input: None,
            });
        }
    });
}

/// Mark that `what_became_of_them` became of messages on `channel` for `input` just now.
pub(crate) fn mark_messages_never_read(
    takes: &dyn TakesTheMarkedMessagesOfANode,
    channel: &InboundLinkName,
    input: &Arc<str>,
    what_became_of_them: WhatBecameOfAMessage,
) {
    takes.take(MarkedMessage {
        at_ns: MediaClock::now().as_nanos() as u64,
        what_became_of_it: what_became_of_them,
        channel: channel.shared(),
        input: Some(Arc::clone(input)),
    });
}

/// A message sent while its project was recorded, from its arrival at an input until it is read or
/// lost, shared by whatever holds what it carried: the message queued, and each bundle its value
/// went into. One the last of them lets go of unread was passed over, or lost where its input
/// reads each.
pub(crate) struct RecordedMessageAtAnInput {
    takes: Arc<dyn TakesTheMarkedMessagesOfANode>,
    message: MessageOnItsLink,
    /// When it was sent, on the machine's monotonic clock.
    sent_at_ns: u64,
    channel: InboundLinkName,
    input: Arc<str>,
    one_never_read_is_lost: bool,
    what_became_of_it_is_recorded: AtomicBool,
}

thread_local! {
    /// The messages this thread read since it began to judge whether a run has something to read.
    static READ_AHEAD_OF_A_RUN: RefCell<Option<Vec<Arc<RecordedMessageAtAnInput>>>> =
        const { RefCell::new(None) };
}

impl RecordedMessageAtAnInput {
    /// `message`, sent at `sent_at_ns` on `channel` and arrived for `input`, for `takes` to take
    /// what becomes of it.
    pub(crate) fn arrived(
        takes: &Arc<dyn TakesTheMarkedMessagesOfANode>,
        message: MessageOnItsLink,
        sent_at_ns: u64,
        channel: &InboundLinkName,
        input: &Arc<str>,
        one_never_read_is_lost: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            takes: Arc::clone(takes),
            message,
            sent_at_ns,
            channel: channel.clone(),
            input: Arc::clone(input),
            one_never_read_is_lost,
            what_became_of_it_is_recorded: AtomicBool::new(false),
        })
    }

    /// Record that this thread reads it, unless it was read before: into the run it is in, where
    /// that began no earlier than the message was sent, so an arrow never points back in time.
    pub(crate) fn record_as_read(self: &Arc<Self>) {
        let is_read_ahead = READ_AHEAD_OF_A_RUN.with_borrow_mut(|read_ahead| {
            read_ahead
                .as_mut()
                .map(|read_ahead| read_ahead.push(Arc::clone(self)))
                .is_some()
        });
        if is_read_ahead || self.what_became_of_it_was_recorded_before() {
            return;
        }
        let is_kept_by_the_run = THE_RECORDED_RUN_IN_PROGRESS.with_borrow_mut(|in_progress| {
            let Some(run) = in_progress else {
                return false;
            };
            if run.began_at_ns >= self.sent_at_ns {
                run.messages.note_read(self.message);
                return true;
            }
            let has_room = run.read_though_sent_later.len() < MOST_MESSAGES_RECORDED_OF_A_RUN;
            if has_room {
                run.read_though_sent_later.push(ReadThoughSentLater {
                    message: self.message,
                    takes: Arc::clone(&self.takes),
                    marked: self.marked_now(WhatBecameOfAMessage::Read(self.message)),
                });
            }
            has_room
        });
        if !is_kept_by_the_run {
            self.mark(WhatBecameOfAMessage::Read(self.message));
        }
    }

    /// Record that it never reached a reader.
    pub(crate) fn record_as_lost(&self) {
        if !self.what_became_of_it_was_recorded_before() {
            self.mark(WhatBecameOfAMessage::Lost(1));
        }
    }

    /// Record that what it names was gone when its reader, which had taken it, came to read that:
    /// it is lost, and no part of the run this thread is in.
    pub(crate) fn record_as_lost_after_it_was_taken(&self) {
        THE_RECORDED_RUN_IN_PROGRESS.with_borrow_mut(|in_progress| {
            if let Some(run) = in_progress {
                run.messages.read.retain(|read| *read != self.message);
                run.read_though_sent_later
                    .retain(|read| read.message != self.message);
            }
        });
        self.what_became_of_it_was_recorded_before();
        self.mark(WhatBecameOfAMessage::Lost(1));
    }

    pub(crate) fn what_became_of_it_is_recorded(&self) -> bool {
        self.what_became_of_it_is_recorded.load(Ordering::Relaxed)
    }

    fn what_became_of_it_was_recorded_before(&self) -> bool {
        self.what_became_of_it_is_recorded
            .swap(true, Ordering::Relaxed)
    }

    fn mark(&self, what_became_of_it: WhatBecameOfAMessage) {
        self.takes.take(self.marked_now(what_became_of_it));
    }

    fn marked_now(&self, what_became_of_it: WhatBecameOfAMessage) -> MarkedMessage {
        MarkedMessage {
            at_ns: MediaClock::now().as_nanos() as u64,
            what_became_of_it,
            channel: self.channel.shared(),
            input: Some(Arc::clone(&self.input)),
        }
    }
}

impl Drop for RecordedMessageAtAnInput {
    fn drop(&mut self) {
        if !*self.what_became_of_it_is_recorded.get_mut() {
            self.mark(if self.one_never_read_is_lost {
                WhatBecameOfAMessage::Lost(1)
            } else {
                WhatBecameOfAMessage::PassedOver(1)
            });
        }
    }
}

/// The messages read while judging whether a run has something to read, for the run that takes
/// what the judgment read.
#[derive(Default)]
pub(crate) struct MessagesReadAheadOfARun(Vec<Arc<RecordedMessageAtAnInput>>);

impl MessagesReadAheadOfARun {
    /// Record that this thread reads them now.
    pub(crate) fn record_as_read(self) {
        for message in self.0 {
            message.record_as_read();
        }
    }
}

/// Run `judge`, and answer what it answered beside the messages it read on this thread, none of
/// them recorded as read yet.
pub(crate) fn hold_the_messages_read_ahead_of_a_run<R>(
    judge: impl FnOnce() -> R,
) -> (R, MessagesReadAheadOfARun) {
    /// Puts back what was held however the judgment ends.
    struct PutsBack(Option<Vec<Arc<RecordedMessageAtAnInput>>>);
    impl Drop for PutsBack {
        fn drop(&mut self) {
            let _ = READ_AHEAD_OF_A_RUN.replace(self.0.take());
        }
    }
    let _puts_back = PutsBack(READ_AHEAD_OF_A_RUN.replace(Some(Vec::new())));
    let judged = judge();
    let read_ahead = READ_AHEAD_OF_A_RUN.take().unwrap_or_default();
    (judged, MessagesReadAheadOfARun(read_ahead))
}

#[cfg(test)]
mod tests;
