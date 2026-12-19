// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What drives a project's beat on its real clock: the beat's own timer, when the clock names no
//! source, or the frames a node's device delivers, each frame one tick.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// The source a real clock names for its beat, written `{"node": "<node name>"}`.
///
/// While the source delivers, each of its frames is one tick of the beat. While it delivers
/// nothing, before its first frame or once it falls silent, the beat's own timer drives the
/// ticks at the beat's rate, counted on from the source's last tick.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", try_from = "ProjectBeatSourceOnTheWire")]
pub enum ProjectBeatSource {
    /// The frames the device of the node of this name delivers: the node that runs under the name,
    /// `<comp>/<name>` in a project, else the one node whose own name it is. When no node has it,
    /// or nodes of several comps share it, it names none, a warning says so, and the beat's timer
    /// drives the beat.
    Node(String),
}

/// A beat source as it is read, before an empty node name is refused.
#[derive(Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum ProjectBeatSourceOnTheWire {
    Node(String),
}

impl TryFrom<ProjectBeatSourceOnTheWire> for ProjectBeatSource {
    type Error = String;

    fn try_from(read: ProjectBeatSourceOnTheWire) -> Result<Self, Self::Error> {
        match read {
            ProjectBeatSourceOnTheWire::Node(node_name) if node_name.trim().is_empty() => {
                Err("a beat source names its node, and this one names none".to_string())
            }
            ProjectBeatSourceOnTheWire::Node(node_name) => Ok(Self::Node(node_name)),
        }
    }
}

impl ProjectBeatSource {
    /// The name of the node whose device frames drive the beat.
    pub fn node_name(&self) -> &str {
        match self {
            Self::Node(node_name) => node_name,
        }
    }
}
