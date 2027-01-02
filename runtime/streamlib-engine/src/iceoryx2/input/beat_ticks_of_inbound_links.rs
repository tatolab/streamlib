// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{InputMailboxesInner, InstalledInputPortAudioWindowing, PortConfig};
use crate::core::execution::reactive_runs_on_the_beat::{
    BeatTicksALinkBroughtSinceItsFirst, BeatTicksTheLiveLinksBrought,
    beat_ticks_the_live_links_brought,
};
use crate::iceoryx2::ReadMode;

impl InputMailboxesInner {
    /// The newest ticks of the project's beat the live ones of the inbound
    /// links `link_ids` brought, after receiving what is pending: a link is
    /// live while its newest tick is `oldest_live_tick` or later. `None` when
    /// none is. A tick counts once its message arrives, whether a read has
    /// taken it yet or not.
    pub(crate) fn beat_ticks_the_live_links_brought_among(
        &self,
        link_ids: &[String],
        oldest_live_tick: i64,
    ) -> Option<BeatTicksTheLiveLinksBrought> {
        self.receive_pending();
        let subscribers_and_listener = self.inbound_link_subscribers_and_listener.lock();
        beat_ticks_the_live_links_brought(
            subscribers_and_listener
                .subscribers
                .iter()
                .filter(|bound| link_ids.contains(&bound.link_id))
                .map(|bound| {
                    let first_brought = bound.times_of_the_beat_ticks_brought.oldest()?;
                    Some(BeatTicksALinkBroughtSinceItsFirst {
                        brought: bound.beat_ticks_brought?,
                        first_brought,
                    })
                }),
            oldest_live_tick,
        )
    }

    /// Those of the inbound links `link_ids` about to bring tick `tick` of the project's beat,
    /// after receiving what is pending: the ones that bring nearly every tick and have not
    /// brought this one yet.
    pub(crate) fn links_about_to_bring_a_beat_tick<'link_id>(
        &self,
        link_ids: impl Iterator<Item = &'link_id String>,
        tick: i64,
    ) -> Vec<&'link_id String> {
        self.receive_pending();
        let subscribers_and_listener = self.inbound_link_subscribers_and_listener.lock();
        link_ids
            .filter(|link_id| {
                subscribers_and_listener
                    .subscribers
                    .iter()
                    .filter(|bound| &bound.link_id == *link_id)
                    .any(|bound| {
                        bound
                            .beat_ticks_brought
                            .zip(bound.times_of_the_beat_ticks_brought.oldest())
                            .is_some_and(|(brought, first_brought)| {
                                brought.is_about_to_bring(tick, first_brought)
                            })
                    })
            })
            .collect()
    }

    /// The pace time tick `tick` had in the message that brought it on one of the inbound links
    /// `link_ids`, in nanoseconds: every message of a tick carries the time of the run or the
    /// device frame the tick began with. `None` when none of the links brought it.
    pub(crate) fn time_ns_a_beat_tick_was_brought_with(
        &self,
        link_ids: &[String],
        tick: i64,
    ) -> Option<i64> {
        self.inbound_link_subscribers_and_listener
            .lock()
            .subscribers
            .iter()
            .filter(|bound| link_ids.contains(&bound.link_id))
            .find_map(|bound| bound.times_of_the_beat_ticks_brought.time_ns_of(tick))
    }

    /// Forget the ticks every inbound link brought, after receiving what is pending: those of a
    /// clock's steps are numbered apart from its beat's, so once it leaves the steps none of
    /// them says how far a link is on the beat.
    pub(crate) fn forget_the_beat_ticks_the_links_brought(&self) {
        self.receive_pending();
        for bound in &mut self
            .inbound_link_subscribers_and_listener
            .lock()
            .subscribers
        {
            bound.beat_ticks_brought = None;
            bound.times_of_the_beat_ticks_brought = Default::default();
        }
    }

    /// Whether a port read in order, and not into an audio window, still holds
    /// a message, after receiving what is pending.
    pub(crate) fn an_in_order_port_holds_a_message(&self) -> bool {
        self.receive_pending();
        self.ports
            .lock()
            .values()
            .any(|port_config| port_config.is_read_in_order() && !port_config.mailbox.is_empty())
    }

    /// The messages each port read in order, and not into an audio window,
    /// holds now, after receiving what is pending.
    pub(crate) fn ordered_messages_queued_now(&self) -> OrderedMessagesQueuedAtOneMoment {
        self.receive_pending();
        let mut queued = OrderedMessagesQueuedAtOneMoment::default();
        for (port_name, port_config) in self.ports.lock().iter() {
            let queued_on_the_port = port_config.mailbox.len();
            if !port_config.is_read_in_order() || queued_on_the_port == 0 {
                continue;
            }
            queued.most_on_one_port = queued.most_on_one_port.max(queued_on_the_port);
            queued.left_once_the_ones_each_port_held_have.push((
                port_name.clone(),
                port_config.mailbox.how_many_left_oldest_first()
                    + u64::try_from(queued_on_the_port).unwrap_or(u64::MAX),
            ));
        }
        queued
    }

    /// Whether a port read in order still holds a message of those `queued`
    /// counted on it, after receiving what is pending: one from which fewer
    /// than it held then have left, read or evicted, and that holds one still.
    pub(crate) fn an_in_order_port_holds_a_message_of(
        &self,
        queued: &OrderedMessagesQueuedAtOneMoment,
    ) -> bool {
        self.receive_pending();
        let ports = self.ports.lock();
        queued.left_once_the_ones_each_port_held_have.iter().any(
            |(port_name, left_once_the_ones_it_held_have)| {
                ports.get(port_name).is_some_and(|port_config| {
                    port_config.is_read_in_order()
                        && !port_config.mailbox.is_empty()
                        && port_config.mailbox.how_many_left_oldest_first()
                            < *left_once_the_ones_it_held_have
                })
            },
        )
    }
}

/// The messages the ports read in order of one node held at one moment.
#[derive(Debug, Default)]
pub(crate) struct OrderedMessagesQueuedAtOneMoment {
    /// Each port that held any, by name, with how many messages will have left
    /// it, oldest first, once the ones it held have, read or evicted.
    left_once_the_ones_each_port_held_have: Vec<(String, u64)>,
    /// The most any one port held.
    most_on_one_port: usize,
}

impl OrderedMessagesQueuedAtOneMoment {
    /// The most messages any one port read in order held: the most runs that
    /// read one message a port each take to empty them.
    pub(crate) fn most_on_one_port(&self) -> usize {
        self.most_on_one_port
    }
}

impl PortConfig {
    /// Whether the port is read in order, and not into an audio window.
    fn is_read_in_order(&self) -> bool {
        self.mailbox.read_mode() == ReadMode::ReadNextInOrder
            && matches!(
                self.audio_windowing,
                InstalledInputPortAudioWindowing::NotWindowed
            )
    }
}
