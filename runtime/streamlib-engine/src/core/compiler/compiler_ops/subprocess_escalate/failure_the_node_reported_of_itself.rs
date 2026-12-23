// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper-placed node failing itself: the reason it gives over its bridge,
//! held until the engine's lifecycle loop shows the node in error.

use parking_lot::Mutex;

use super::port_stream_facts::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestFailTheNode;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseOk;
use crate::core::graph::{NodeFailure, NodeFailureCause};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::vulkan::rhi::device::device_loss::refuse_where_the_gpu_is_lost;

/// The first failure a node reported of itself, or its GPU work met. A lost GPU
/// replaces any other failure; every other later one is dropped.
#[derive(Debug, Default)]
pub(crate) struct FailureTheNodeReportedOfItself {
    failure_kept: Mutex<Option<NodeFailure>>,
}

impl FailureTheNodeReportedOfItself {
    /// Keep `reason`, which the node gave, unless it already failed.
    pub(crate) fn record(&self, reason: String) {
        self.keep(NodeFailure {
            cause: NodeFailureCause::FailedItself,
            words: reason,
        });
    }

    /// Keep that the node's GPU work failed for `reason`, unless the node
    /// already failed: as failed for the lost GPU where it is lost, which the
    /// work's own `reason` does not name, over any other failure.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn record_its_failed_gpu_work(&self, reason: String) {
        match refuse_where_the_gpu_is_lost() {
            Ok(()) => self.record(reason),
            Err(lost) => {
                tracing::error!("{lost}: a node's GPU work failed: {reason}");
                self.keep(NodeFailure {
                    cause: NodeFailureCause::TheGpuIsLost,
                    words: lost.to_string(),
                });
            }
        }
    }

    fn keep(&self, failure: NodeFailure) {
        let mut kept = self.failure_kept.lock();
        let replaces_the_one_kept = kept.as_ref().is_none_or(|kept_before| {
            failure.cause == NodeFailureCause::TheGpuIsLost
                && kept_before.cause != NodeFailureCause::TheGpuIsLost
        });
        if replaces_the_one_kept {
            *kept = Some(failure);
        }
    }

    /// Why the node failed itself, once it has.
    pub(crate) fn failure(&self) -> Option<NodeFailure> {
        self.failure_kept.lock().clone()
    }
}

/// Record the node's failure for the lifecycle loop to show.
pub(super) fn handle_fail_the_node(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestFailTheNode,
) -> EscalateResponse {
    what_the_node_reaches
        .failure_the_node_reported_of_itself
        .record(request.reason);
    EscalateResponse::Ok(EscalateResponseOk {
        request_id: rid,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_reason_a_node_gives_is_the_one_kept() {
        let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
        assert_eq!(
            what_the_node_reaches
                .failure_the_node_reported_of_itself
                .failure(),
            None
        );
        for (request_id, reason) in [("r-1", "the page stopped rendering"), ("r-2", "later")] {
            let answer = handle_fail_the_node(
                &what_the_node_reaches,
                request_id.to_string(),
                EscalateRequestFailTheNode {
                    reason: reason.to_string(),
                    request_id: request_id.to_string(),
                },
            );
            assert!(matches!(answer, EscalateResponse::Ok(ok) if ok.request_id == request_id));
        }
        assert_eq!(
            what_the_node_reaches
                .failure_the_node_reported_of_itself
                .failure(),
            Some(NodeFailure {
                cause: NodeFailureCause::FailedItself,
                words: "the page stopped rendering".to_string(),
            })
        );
    }

    /// Fail-without-fix: keep the loss as the node failing itself, and an edit
    /// makes the node anew on a GPU that is gone.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn gpu_work_failed_on_a_lost_gpu_is_kept_as_the_loss() {
        use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

        let failed_for =
            |reported: FailureTheNodeReportedOfItself| reported.failure().expect("the node failed");
        let on_the_gpu = FailureTheNodeReportedOfItself::default();
        on_the_gpu.record_its_failed_gpu_work("batch 0 did not complete".to_string());
        let kept = failed_for(on_the_gpu);
        assert_eq!(kept.cause, NodeFailureCause::FailedItself);
        assert_eq!(kept.words, "batch 0 did not complete");

        let on_the_lost_gpu = FailureTheNodeReportedOfItself::default();
        with_the_gpu_lost_on_this_thread(|| {
            on_the_lost_gpu.record_its_failed_gpu_work("batch 0 did not complete".to_string());
        });
        let kept = failed_for(on_the_lost_gpu);
        assert_eq!(kept.cause, NodeFailureCause::TheGpuIsLost);
        assert!(
            kept.words.contains("is lost (VK_ERROR_DEVICE_LOST)"),
            "{kept:?}"
        );
        assert!(!kept.cause.is_made_anew_by_an_edit());
    }

    /// Fail-without-fix: keep only the first failure, and a node whose batch
    /// failed just before the GPU was lost reads as failing itself.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_lost_gpu_is_kept_over_a_failure_reported_before_it() {
        use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

        let reported = FailureTheNodeReportedOfItself::default();
        reported.record("the page stopped rendering".to_string());
        with_the_gpu_lost_on_this_thread(|| {
            reported.record_its_failed_gpu_work("batch 1 did not complete".to_string());
        });
        let lost = reported.failure().expect("the node failed");
        assert_eq!(lost.cause, NodeFailureCause::TheGpuIsLost);

        reported.record("later".to_string());
        assert_eq!(reported.failure(), Some(lost));
    }
}
