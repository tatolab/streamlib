// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What one node of a loaded project holds inside it, read apart from the project's graph.

use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::ReadNodeContentsToolResult;
use uuid::Uuid;

use super::LoadedProjectInThisRuntime;
use crate::core::graph::{GraphNodeWithComponents, NodeContentsOfOneReport, StateComponent};
use crate::core::{Error, Result};

impl LoadedProjectInThisRuntime {
    /// What `node` holds inside it, as it last reported. Refused for a node the project does not
    /// hold.
    pub(crate) fn what_a_node_holds(&self, node: Uuid) -> Result<ReadNodeContentsToolResult> {
        let held = self.compiler.scope_reading(|graph| {
            let node = graph.node_by_uuid(node).ok_or_else(|| {
                Error::NodeNotFound(format!(
                    "the project holds no node {node}, so no contents of it are read"
                ))
            })?;
            Ok::<_, Error>(
                node.get::<StateComponent>()
                    .and_then(|state| state.clone_inner().contents_of_the_node()),
            )
        })?;
        Ok(match held {
            Some(NodeContentsOfOneReport { rows, revision }) => ReadNodeContentsToolResult {
                revision: Some(revision.to_string()),
                contents: rows,
            },
            None => ReadNodeContentsToolResult {
                revision: None,
                contents: Arc::new([]),
            },
        })
    }
}
