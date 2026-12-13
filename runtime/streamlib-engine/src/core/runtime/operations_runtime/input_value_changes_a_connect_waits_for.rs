// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The input value changes a connect waits for while it judges and makes its link.

use std::sync::Arc;

use super::{
    ALinkConnected, ALinkConnectedOrSetAside, LiveGraphChangeOnOneComp, LoadedProjectInThisRuntime,
    connect_impl,
};
use crate::core::graph::LinkUniqueId;
use crate::core::{InputLinkPortRef, OutputLinkPortRef, Result};

/// The input value changes a connect waits for, so a type choice a set puts back never meets a
/// link made under the choice it replaced.
pub(in crate::core::runtime) enum InputValueChangesAConnectWaitsFor {
    /// The project's one input value change at a time, which the connect holds while it judges
    /// and makes its link.
    TheProjectsOne(Arc<parking_lot::Mutex<()>>),
    /// None: the connect's caller already holds the project's one input value change at a time.
    NoneItsCallerHoldsThem,
}

impl InputValueChangesAConnectWaitsFor {
    /// Wait for any input value change being made, and hold off the next until the answer drops.
    pub(in crate::core::runtime) fn held_while_a_link_is_made(
        &self,
    ) -> Option<parking_lot::MutexGuard<'_, ()>> {
        match self {
            Self::TheProjectsOne(one_at_a_time) => Some(one_at_a_time.lock()),
            Self::NoneItsCallerHoldsThem => None,
        }
    }
}

impl Default for InputValueChangesAConnectWaitsFor {
    fn default() -> Self {
        Self::TheProjectsOne(Arc::default())
    }
}

impl LoadedProjectInThisRuntime {
    /// Connect a link `from` to `to` made now, as `connect` does, in graph edits held for one
    /// commit, from code that already holds this project's one input value change at a time.
    pub(in crate::core::runtime) fn connect_while_no_input_value_changes(
        &self,
        from: OutputLinkPortRef,
        to: InputLinkPortRef,
    ) -> Result<LinkUniqueId> {
        let when_the_engine_cannot_wire_it = self.the_connect_an_edit_makes();
        self.in_one_commit_from_synchronous_code(move |change| async move {
            connect_impl(
                LiveGraphChangeOnOneComp {
                    one_input_value_change_at_a_time:
                        InputValueChangesAConnectWaitsFor::NoneItsCallerHoldsThem,
                    ..change
                },
                from,
                to,
                ALinkConnected::MadeNow,
                when_the_engine_cannot_wire_it,
            )
            .await
            .and_then(ALinkConnectedOrSetAside::connected)
        })
    }
}
