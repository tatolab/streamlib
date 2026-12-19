// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use super::InputMailboxesInner;

impl InputMailboxesInner {
    /// The newest tick of the project's beat each inbound link has brought, by
    /// link id, after receiving what is pending: `None` for a link that has
    /// brought no message a run on the beat wrote. A tick counts once its
    /// message arrives, whether a read has taken it yet or not.
    pub fn newest_beat_tick_each_inbound_link_brought(&self) -> HashMap<String, Option<i64>> {
        self.receive_pending();
        self.inbound_link_subscribers_and_listener
            .lock()
            .subscribers
            .iter()
            .map(|bound| (bound.link_id.clone(), bound.newest_beat_tick_brought))
            .collect()
    }
}
