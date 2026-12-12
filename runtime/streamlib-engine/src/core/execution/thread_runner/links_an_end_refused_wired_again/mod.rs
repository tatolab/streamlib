// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a node's host asks for the links its far side refused to be wired again: at once when a
//! new helper process starts in place of one that died, and while a far side that refused one
//! keeps running, soon after the refusal and then less often while one keeps being refused, so
//! a cause that passes is met quickly and one that stays costs a compile now and then. The
//! waits are the restart waits of a child process.

use std::time::Instant;

use crate::core::RuntimeContext;
use crate::core::child_process_restart_backoff::{
    DoublingWait, LONGEST_CHILD_PROCESS_RESTART_WAIT,
};
use crate::core::graph::NodeRunId;

/// The retries of one node's links a running far side refused, fed what the far side holds at
/// each turn of the node's host loop.
///
/// A retry hands the link over afresh, so the far side holds no refused link until it answers
/// again; the waits start over only once it has held none for the longest wait, so a link that
/// keeps being refused keeps waiting longer.
#[derive(Debug, Default)]
pub(super) struct RetriesOfTheLinksARunningFarSideRefused {
    wait: DoublingWait,
    next_retry_at: Option<Instant>,
    last_seen_refused_at: Option<Instant>,
}

impl RetriesOfTheLinksARunningFarSideRefused {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Whether to ask now, `holds_a_refused_link` saying whether the far side holds a link it
    /// refused at `now`.
    pub(super) fn a_retry_is_due(&mut self, holds_a_refused_link: bool, now: Instant) -> bool {
        if !holds_a_refused_link {
            let held_none_for_the_longest_wait = self.last_seen_refused_at.is_some_and(|seen_at| {
                now.saturating_duration_since(seen_at) >= LONGEST_CHILD_PROCESS_RESTART_WAIT
            });
            if held_none_for_the_longest_wait {
                *self = Self::new();
            }
            return false;
        }
        self.last_seen_refused_at = Some(now);
        match self.next_retry_at {
            None => {
                self.next_retry_at = Some(now + self.wait.take());
                false
            }
            Some(retry_at) if now >= retry_at => {
                self.next_retry_at = Some(now + self.wait.take());
                true
            }
            Some(_) => false,
        }
    }
}

/// Ask the project of `runtime_ctx` to wire again each link of node `id` an end refused, logging
/// a request the project did not take.
pub(super) fn ask_for_each_link_an_end_refused_to_be_wired_again(
    id: &NodeRunId,
    runtime_ctx: &RuntimeContext,
) {
    if let Err(refusal) = runtime_ctx
        .runtime()
        .request_each_link_of_a_node_an_end_refused_be_wired_again(id)
    {
        tracing::warn!(
            "[{id}] the links its far side refused could not be asked to be wired again: \
             {refusal}"
        );
    }
}

#[cfg(test)]
mod tests;
