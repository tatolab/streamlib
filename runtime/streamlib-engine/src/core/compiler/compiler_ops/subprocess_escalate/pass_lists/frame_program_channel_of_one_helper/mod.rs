// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shared-memory channel one helper's retained frame programs hand each
//! tick's delta to the engine through, created at the helper's first
//! declaration of a retained program, which starts the worker answering
//! each tick on it.

use std::sync::{Mutex, PoisonError};

use crate::core::error::{Error, Result};
use crate::iceoryx2::{
    FrameProgramChannelOfTheEngine, FrameProgramChannelServiceNames, Iceoryx2Node,
};

/// What starts the worker answering each tick on a channel just created,
/// handed its engine side.
pub(crate) type StartTheFrameProgramWorker =
    Box<dyn FnOnce(FrameProgramChannelOfTheEngine) -> Result<()> + Send>;

/// One helper's channel, created once at its first retained declaration.
#[derive(Default)]
pub(crate) struct FrameProgramChannelOfOneHelper {
    opening: Mutex<FrameProgramChannelOpening>,
}

#[derive(Default)]
enum FrameProgramChannelOpening {
    /// The helper's bridge runs no frame program worker, so the helper is
    /// opened no channel.
    #[default]
    NoChannel,
    /// The channel is created at the helper's first retained declaration.
    CreatedAtTheFirstDeclaration(WhereTheChannelIsCreated),
    /// The channel was created, and its worker started.
    Created(FrameProgramChannelServiceNames),
    /// The channel could not be created or its worker could not start, for
    /// the reason kept here; every retained declaration is refused for it.
    Refused(String),
}

struct WhereTheChannelIsCreated {
    iceoryx2_node: Iceoryx2Node,
    node_run_id: String,
    start_the_worker: StartTheFrameProgramWorker,
}

impl FrameProgramChannelOfOneHelper {
    /// Create the channel of the helper running the node run `node_run_id`
    /// on `iceoryx2_node` at its first retained declaration, starting its
    /// worker through `start_the_worker`.
    pub(crate) fn create_at_the_first_retained_declaration(
        &self,
        iceoryx2_node: Iceoryx2Node,
        node_run_id: String,
        start_the_worker: StartTheFrameProgramWorker,
    ) {
        *self.locked() =
            FrameProgramChannelOpening::CreatedAtTheFirstDeclaration(WhereTheChannelIsCreated {
                iceoryx2_node,
                node_run_id,
                start_the_worker,
            });
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, FrameProgramChannelOpening> {
        self.opening.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The names of the channel's services, the channel created and its
    /// worker started on the first call; `None` for a helper whose bridge
    /// was given no iceoryx2 node, which is opened no channel. Refused where
    /// the channel cannot be created or its worker cannot start, and for the
    /// same reason at every call after.
    pub(crate) fn service_names_created_at_the_first_retained_declaration(
        &self,
    ) -> Result<Option<FrameProgramChannelServiceNames>> {
        let mut opening = self.locked();
        match &*opening {
            FrameProgramChannelOpening::NoChannel => return Ok(None),
            FrameProgramChannelOpening::Created(service_names) => {
                return Ok(Some(service_names.clone()));
            }
            FrameProgramChannelOpening::Refused(reason) => {
                return Err(Error::Runtime(reason.clone()));
            }
            FrameProgramChannelOpening::CreatedAtTheFirstDeclaration(_) => {}
        }
        let FrameProgramChannelOpening::CreatedAtTheFirstDeclaration(WhereTheChannelIsCreated {
            iceoryx2_node,
            node_run_id,
            start_the_worker,
        }) = std::mem::take(&mut *opening)
        else {
            // The match above returned for every other state.
            return Ok(None);
        };
        let created = iceoryx2_node
            .create_frame_program_channel_of_the_engine(
                FrameProgramChannelServiceNames::of_a_new_channel_of(&node_run_id),
            )
            .and_then(|engine_side| {
                let service_names = engine_side.service_names().clone();
                start_the_worker(engine_side).map_err(|refusal| {
                    Error::Runtime(format!(
                        "the frame program worker of '{node_run_id}' could not start, so no \
                         delta of its programs could be answered: {refusal}"
                    ))
                })?;
                Ok(service_names)
            });
        match created {
            Ok(service_names) => {
                *opening = FrameProgramChannelOpening::Created(service_names.clone());
                Ok(Some(service_names))
            }
            Err(refusal) => {
                let reason = refusal.to_string();
                *opening = FrameProgramChannelOpening::Refused(reason.clone());
                Err(Error::Runtime(reason))
            }
        }
    }
}

#[cfg(test)]
mod tests;
