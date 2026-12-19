// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{InputMailboxesInner, InstalledInputPortAudioWindowing};
use crate::core::execution::reactive_runs_on_the_beat::{
    NewestBeatTicksOfTheLiveLinks, newest_beat_ticks_of_the_live_links,
};
use crate::iceoryx2::ReadMode;

impl InputMailboxesInner {
    /// The newest ticks of the project's beat the live ones of the inbound
    /// links `link_ids` brought, after receiving what is pending: a link is
    /// live while its newest tick is `oldest_live_tick` or later. `None` when
    /// none is. A tick counts once its message arrives, whether a read has
    /// taken it yet or not.
    pub(crate) fn newest_beat_ticks_of_the_live_links_among(
        &self,
        link_ids: &[String],
        oldest_live_tick: i64,
    ) -> Option<NewestBeatTicksOfTheLiveLinks> {
        self.receive_pending();
        let subscribers_and_listener = self.inbound_link_subscribers_and_listener.lock();
        newest_beat_ticks_of_the_live_links(
            subscribers_and_listener
                .subscribers
                .iter()
                .filter(|bound| link_ids.contains(&bound.link_id))
                .map(|bound| bound.newest_beat_tick_brought),
            oldest_live_tick,
        )
    }

    /// Whether a port read in order, and not into an audio window, still holds
    /// a message, after receiving what is pending.
    pub(crate) fn an_in_order_port_holds_a_message(&self) -> bool {
        self.receive_pending();
        self.ports.lock().values().any(|port_config| {
            port_config.mailbox.read_mode() == ReadMode::ReadNextInOrder
                && matches!(
                    port_config.audio_windowing,
                    InstalledInputPortAudioWindowing::NotWindowed
                )
                && !port_config.mailbox.is_empty()
        })
    }
}
