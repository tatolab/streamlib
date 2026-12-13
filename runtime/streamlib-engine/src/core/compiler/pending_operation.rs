// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::graph::{LinkUniqueId, NodeRunId, WhyTheNodeLeaves};

#[derive(Debug, Clone)]
pub(crate) enum PendingOperation {
    AddNode(NodeRunId),

    /// Take a node out of the running graph, stopping it, and why it leaves.
    RemoveNode(NodeRunId, WhyTheNodeLeaves),

    /// Wire a link that exists in the Graph but isn't wired yet.
    AddLink(LinkUniqueId),

    /// Unwire and remove a link that is currently wired.
    RemoveLink(LinkUniqueId),

    /// Judge again each link the type choices of a node reach, since one of its inputs changed:
    /// a link whose two ends no longer connect is unwired and kept, carrying nothing, and one
    /// that connects again is wired again. Neither node is rebuilt. A link that is a call inside
    /// an island has no channel to close: it is marked, and runs on until the project starts again.
    JudgeTheLinksTheTypeChoicesOfTheNodeReach(NodeRunId),

    /// Place anew the island of a shader node whose first viewer opened or last viewer closed:
    /// a viewer reads its Image, so it leaves the island it was fused into while one does, and
    /// fuses again once none does. Only the islands it reaches change; nothing else restarts.
    PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(NodeRunId),

    /// Make a failed node anew in place: stop it, unwire its links and forget its build, then
    /// build and wire it again, while every other node keeps running. A node that is not failed,
    /// or failed for a cause no edit makes anew, is left as it is.
    MakeAFailedNodeAnew(NodeRunId),

    /// Move a function node whose call crashed or stalled its reader's helper,
    /// and every function node downstream of it, out of that reader's islands
    /// into a helper process of its own.
    PromoteAFunctionNodeOutOfTheIslandsOfTheReaderItCrashed {
        function_node_id: NodeRunId,
        reader_id: NodeRunId,
        promotion_request_number: u64,
        reason: String,
    },
}

impl std::fmt::Display for PendingOperation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PendingOperation::AddNode(id) => write!(f, "AddNode({})", id),
            PendingOperation::RemoveNode(id, _) => write!(f, "RemoveNode({})", id),
            PendingOperation::AddLink(id) => write!(f, "AddLink({})", id),
            PendingOperation::RemoveLink(id) => write!(f, "RemoveLink({})", id),
            PendingOperation::JudgeTheLinksTheTypeChoicesOfTheNodeReach(id) => {
                write!(f, "JudgeTheLinksTheTypeChoicesOfTheNodeReach({id})")
            }
            PendingOperation::PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(id) => {
                write!(
                    f,
                    "PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged({id})"
                )
            }
            PendingOperation::MakeAFailedNodeAnew(id) => write!(f, "MakeAFailedNodeAnew({id})"),
            PendingOperation::PromoteAFunctionNodeOutOfTheIslandsOfTheReaderItCrashed {
                function_node_id,
                reader_id,
                ..
            } => write!(
                f,
                "PromoteAFunctionNodeOutOfTheIslandsOfTheReaderItCrashed({function_node_id} out of {reader_id})"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pending_operation_display() {
        let op = PendingOperation::AddNode("proc_1".into());
        assert_eq!(format!("{}", op), "AddNode(proc_1)");
    }
}
