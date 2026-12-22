// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What drives a project's beat on its real clock: the beat's own timer, when the clock names no
//! source, the frames a node's device delivers, each frame one tick, or the pictures a presenter
//! such as the app's viewer shows, each one tick.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// The source a real clock names for its beat, written `{"node": "<node name>"}` or
/// `"presenter"`.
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
    /// The pictures a presenter shows, as it reports each through `report_presentation`: the
    /// project ticks at the display's own rate, in phase with it. One presenter drives the beat
    /// at a time; another may once that one falls silent.
    Presenter,
}

/// A beat source as it is read, before an empty node name is refused.
#[derive(Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum ProjectBeatSourceOnTheWire {
    /// The frames the device of the node of this name delivers.
    Node(String),
    /// The pictures a presenter shows, as it reports each through `report_presentation`.
    Presenter,
}

impl TryFrom<ProjectBeatSourceOnTheWire> for ProjectBeatSource {
    type Error = String;

    fn try_from(read: ProjectBeatSourceOnTheWire) -> Result<Self, Self::Error> {
        match read {
            ProjectBeatSourceOnTheWire::Node(node_name) if node_name.trim().is_empty() => {
                Err("a beat source names its node, and this one names none".to_string())
            }
            ProjectBeatSourceOnTheWire::Node(node_name) => Ok(Self::Node(node_name)),
            ProjectBeatSourceOnTheWire::Presenter => Ok(Self::Presenter),
        }
    }
}

/// Whether a presenter's reports drive the beat of the project it presents, as one of them is
/// answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BeatAsAPresenterFindsIt {
    /// This presenter's presentations drive it.
    DrivenByThisPresenter,
    /// Another presenter's drive it; this one's may once that one falls silent.
    DrivenByAnotherPresenter,
    /// The project's clock names no presenter as its beat's source, or the project is not
    /// started, so no report changes anything until its project is loaded again.
    NotDrivenByPresenters,
}

/// The `report_presentation` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReportPresentationToolResult {
    /// The project's id.
    pub project_id: String,
    /// Whether the presenter's reports drive the project's beat.
    pub beat: BeatAsAPresenterFindsIt,
}
