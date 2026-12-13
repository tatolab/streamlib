// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A running node asked to edit what it holds inside it, such as a prim of a scene: the node
//! makes the edit and answers the new value of each input it keeps the edit in, which its
//! caller then sets as any other input value is set.

use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use serde_json::{Map, Value};
use uuid::Uuid;

use super::LoadedProjectInThisRuntime;
use crate::core::error::WhyANodeOfAProjectIsNotRunning;
use crate::core::graph::{
    GraphNodeWithComponents, NodeInstanceComponent, OutOfProcessLinkWiringComponent,
};
use crate::core::nodes::NotHandedToTheFarSide;
use crate::core::runtime::projects_loaded_in_this_runtime::node_of_a_project_not_running::the_refusal_of_a_reach_for_a_node_not_running;
use crate::core::{Error, Result};

/// How long a node is given to answer an edit of what it holds before the edit is refused.
const A_NODE_ANSWERS_A_CONTENTS_EDIT_WITHIN: Duration = Duration::from_secs(5);

impl LoadedProjectInThisRuntime {
    /// Ask `node`, running in its helper process, to edit what it holds inside it as `edit`
    /// says, answering the new value of each of its inputs it keeps the edit in, by input. The
    /// graph is read only to find the node; the node is asked with the lock released. Refused
    /// for a node the project does not hold, one that does not run, one in the runtime's own
    /// process, one that edits no contents, and with the node's own words for an edit it
    /// refuses.
    pub(crate) fn edit_the_contents_of_a_running_node(
        &self,
        node: Uuid,
        edit: &Map<String, Value>,
    ) -> Result<Map<String, Value>> {
        let (node_name, link_wiring) = {
            let graph = self.compiler.graph_lock().read();
            let Some(edited) = graph.node_by_uuid(node) else {
                return Err(Error::NodeNotFound(format!(
                    "the project holds no node {node}, so no contents of it are edited"
                )));
            };
            let node_name = edited.display_name.clone();
            match edited.get::<OutOfProcessLinkWiringComponent>() {
                Some(link_wiring) => (node_name, Arc::clone(&link_wiring.0)),
                None if edited.get::<NodeInstanceComponent>().is_some() => {
                    return Err(Error::NotSupported(format!(
                        "`{node_name}` runs in the runtime's own process, and only a node in a \
                         helper process edits what it holds inside it"
                    )));
                }
                None => {
                    return Err(the_refusal_of_a_reach_for_a_node_not_running(
                        edited,
                        self.why_a_node_of_this_project_that_has_not_failed_does_not_run(),
                        format!("`{node_name}` does not run, so it edits nothing it holds"),
                    ));
                }
            }
        };
        let answered = link_wiring
            .ask_the_node_of_a_far_side_past_its_setup_command_to_edit_its_contents(edit)
            .map_err(|not_asked| match not_asked {
                NotHandedToTheFarSide::NotSetUpYet => Error::NodeOfAProjectIsNotRunning {
                    not_running_because: WhyANodeOfAProjectIsNotRunning::Preparing,
                    runtime_words: format!(
                        "`{node_name}` does not run yet, so it edits nothing it holds: its \
                         helper is still being set up"
                    ),
                },
                NotHandedToTheFarSide::Refused(refusal) => refusal,
            })?;
        match answered.recv_timeout(A_NODE_ANSWERS_A_CONTENTS_EDIT_WITHIN) {
            Ok(Ok(input_values)) => Ok(input_values),
            Ok(Err(why_the_node_refused)) => Err(Error::Runtime(format!(
                "`{node_name}` refused the edit: {why_the_node_refused}"
            ))),
            // The answer still owed is dropped when it lands or the helper is given up on; a
            // node that made the edit late keeps it only until it sees no value set follow.
            Err(RecvTimeoutError::Timeout) => Err(Error::Runtime(format!(
                "`{node_name}` did not answer the edit within {} s",
                A_NODE_ANSWERS_A_CONTENTS_EDIT_WITHIN.as_secs()
            ))),
            Err(RecvTimeoutError::Disconnected) => Err(Error::Runtime(format!(
                "`{node_name}` gave no answer to the edit: its helper was given up on"
            ))),
        }
    }
}
