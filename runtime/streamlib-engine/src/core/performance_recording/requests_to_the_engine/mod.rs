// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The requests a node in a process of its own makes to the engine. The process records each as a
//! block of its node, as long as it waited for the answer, and the engine records its own handling
//! of it, the two joined by a number each works out from what the request is known by.

use std::time::Duration;

use super::messages_of_a_node::MessageOnItsLink;
use crate::core::stable_short_id::fnv1a_64_hash_of_each_in_turn;

/// A request to the engine, as the process that makes it records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestToTheEngine {
    /// The same to the process that makes it and the engine that handles it, and never zero.
    pub(super) number: u64,
    /// How many bytes it took to send.
    pub(super) bytes: u32,
}

impl RequestToTheEngine {
    /// The request known by `request_id`, which no other of the runtime's is, of `bytes`.
    pub fn known_by(request_id: &str, bytes: usize) -> Self {
        Self {
            number: number_of_the_request(request_id),
            bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        }
    }

    /// Its number, for a request that carries that rather than what it is known by.
    pub fn number(self) -> u64 {
        self.number
    }

    pub(super) fn as_a_message(self) -> MessageOnItsLink {
        MessageOnItsLink(self.number)
    }
}

/// The number of the request known by `request_id`.
pub(crate) fn number_of_the_request(request_id: &str) -> u64 {
    fnv1a_64_hash_of_each_in_turn([b"request".as_slice(), request_id.as_bytes()]).max(1)
}

/// A request of a node's the engine handled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HandledRequest {
    /// What it asked for.
    pub(crate) op: String,
    /// Its [`RequestToTheEngine::number`]; `None` where its process does not say.
    pub(crate) number: Option<u64>,
    /// How many bytes of it the engine read.
    pub(crate) bytes: u64,
    /// How long it waited for those before it, once read; `None` where that is not known.
    pub(crate) waited_for_its_turn: Option<Duration>,
    /// How long after the engine began to handle it its answer was sent, for one the engine goes
    /// on handling after that.
    pub(crate) answered_after: Option<Duration>,
}

#[cfg(test)]
mod tests;
