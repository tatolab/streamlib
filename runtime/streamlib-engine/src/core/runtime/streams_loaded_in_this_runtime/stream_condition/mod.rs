// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a stream cannot run, typed by what it is and where it applies, and a stream's condition
//! as a listing answers it: its load and health apart, with each diagnostic behind its health.

use std::fmt;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticOnTheWire, DiagnosticPlaceOnTheWire, StreamConditionOnTheWire, StreamHealthOnTheWire,
    StreamLoadOnTheWire,
};

use super::machine_state_directory::StreamFailureKind;
use super::project_stream_action_queue::StreamActionKind;
use crate::core::Error;

/// Why a stream cannot run: what its failure is, where it applies, in the runtime's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamFailure {
    /// What the failure is.
    pub kind: StreamFailureKind,
    /// Where it applies.
    pub place: DiagnosticPlaceOnTheWire,
    /// The runtime's words for it.
    pub words: String,
}

impl StreamFailure {
    /// A failure of `kind` of the stream as a whole, in `words`.
    pub fn of_the_stream(kind: StreamFailureKind, words: String) -> Self {
        Self {
            kind,
            place: DiagnosticPlaceOnTheWire::Stream,
            words,
        }
    }

    /// The failure as a diagnostic answers it.
    pub fn diagnostic(&self) -> DiagnosticOnTheWire {
        DiagnosticOnTheWire::of(
            self.kind.on_the_wire(),
            self.place.clone(),
            self.words.clone(),
        )
    }
}

impl fmt::Display for StreamFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.words)
    }
}

/// Why a stream's start was refused: what the failure is, and the refusal it was refused with.
#[derive(Debug)]
pub struct StreamStartRefusal {
    /// What the failure is.
    pub kind: StreamFailureKind,
    /// The refusal the start was refused with.
    pub refusal: Error,
}

impl StreamStartRefusal {
    /// A start refused with `refusal`, a failure of `kind`.
    pub fn as_a(kind: StreamFailureKind) -> impl FnOnce(Error) -> Self {
        move |refusal| Self { kind, refusal }
    }
}

impl fmt::Display for StreamStartRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.refusal.fmt(formatter)
    }
}

/// Its message is the refusal's own, so its source is the refusal's source, never the refusal,
/// which a reader of the chain would print twice.
impl std::error::Error for StreamStartRefusal {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&self.refusal)
    }
}

impl From<StreamStartRefusal> for Error {
    fn from(start_refusal: StreamStartRefusal) -> Self {
        start_refusal.refusal
    }
}

/// The condition of a stream with `load`: failed for `failure` when it has one,
/// its diagnostic first, else degraded while any of `diagnostics_while_loaded`, each of its
/// nodes', holds, else healthy. A failure a node already carries as its own diagnostic is
/// answered by that node's alone.
pub(crate) fn the_condition_of_a_stream(
    load: StreamLoadOnTheWire,
    failure: Option<DiagnosticOnTheWire>,
    diagnostics_while_loaded: Vec<DiagnosticOnTheWire>,
) -> StreamConditionOnTheWire {
    let health = if failure.is_some() {
        StreamHealthOnTheWire::Failed
    } else if diagnostics_while_loaded.is_empty() {
        StreamHealthOnTheWire::Healthy
    } else {
        StreamHealthOnTheWire::Degraded
    };
    let failure_a_node_carries = |failure: &DiagnosticOnTheWire| {
        diagnostics_while_loaded
            .iter()
            .any(|of_a_node| of_a_node.kind == failure.kind && of_a_node.place == failure.place)
    };
    let diagnostics = failure
        .filter(|failure| !failure_a_node_carries(failure))
        .into_iter()
        .chain(diagnostics_while_loaded)
        .collect();
    StreamConditionOnTheWire {
        load,
        health,
        diagnostics,
    }
}

/// The condition of a stream `listed` so while a stream action of `kind` works on it: loading
/// or unloading, as the action does. An action that loads or unloads it retries or ends what
/// failed, so it shows healthy.
pub(crate) fn the_condition_while_an_action_works_on_it(
    kind: StreamActionKind,
    listed: StreamConditionOnTheWire,
) -> StreamConditionOnTheWire {
    match kind {
        StreamActionKind::Open | StreamActionKind::Load | StreamActionKind::ReloadAtStart => {
            StreamConditionOnTheWire::healthy(StreamLoadOnTheWire::Loading)
        }
        StreamActionKind::Close | StreamActionKind::Remove | StreamActionKind::Delete => {
            StreamConditionOnTheWire::healthy(if listed.load == StreamLoadOnTheWire::Loaded {
                StreamLoadOnTheWire::Unloading
            } else {
                listed.load
            })
        }
        StreamActionKind::MakeTheVenvCurrent => listed,
    }
}

#[cfg(test)]
mod tests;
