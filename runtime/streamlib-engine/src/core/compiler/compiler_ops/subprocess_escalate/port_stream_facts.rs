// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's stream-facts ops: replacing an output port's facts, and reading
//! the facts of the output port feeding one of its inputs. Neither reads a
//! payload.

use std::sync::Arc;

use super::failure_the_node_reported_of_itself::FailureTheNodeReportedOfItself;
use super::frame_program_epochs_of_one_node::FrameProgramEpochsOfOneNode;
use super::node_background_work_reports::NodeBackgroundWorkReports;
use super::node_contents_reports::NodeContentsReports;
use super::node_not_ready_reports::NodeNotReadyReports;
use super::process_raising_the_node_reports::ProcessRaisingTheNodeReports;
use super::shared_native_service_lease::SharedNativeServiceLeasesOfOneHelper;
use crate::core::bytes_read_from_a_helper_process::BytesReadFromAHelperProcess;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestReadInboundLinkStreamFacts, EscalateRequestSetOutputPortStreamFacts,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::texture_pools_and_rings::node_output_surface_pool::OutputFramesKeptByTheOutputLinksOfOneNode;
use crate::core::graph::{
    ComputedValueBuildsItsHelperReports, HowOneReadersHelperRanEachFunctionNode,
    WhetherANodeWorksOnTheGpu,
};
use crate::core::output_port_stream_facts::{
    StreamFactsOfOutputPorts, UpstreamStreamFactsByInboundLink,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct WhatAHelperPlacedNodeReaches {
    pub(crate) stream_facts_of_its_output_ports: Arc<StreamFactsOfOutputPorts>,
    pub(crate) upstream_stream_facts_by_its_inbound_links: Arc<UpstreamStreamFactsByInboundLink>,
    pub(crate) shared_native_service_leases: Arc<SharedNativeServiceLeasesOfOneHelper>,
    pub(crate) failure_the_node_reported_of_itself: Arc<FailureTheNodeReportedOfItself>,
    pub(crate) process_raising_the_node_reports: Arc<ProcessRaisingTheNodeReports>,
    pub(crate) how_its_islands_ran_each_function_node: Arc<HowOneReadersHelperRanEachFunctionNode>,
    pub(crate) node_not_ready_reports: Arc<NodeNotReadyReports>,
    pub(crate) node_contents_reports: Arc<NodeContentsReports>,
    pub(crate) node_background_work_reports: Arc<NodeBackgroundWorkReports>,
    pub(crate) computed_value_builds_its_helper_reports: Arc<ComputedValueBuildsItsHelperReports>,
    pub(crate) output_frames_kept_by_its_output_links:
        Arc<OutputFramesKeptByTheOutputLinksOfOneNode>,
    /// The node's own keys of its project's store; `None` for a helper no node's context spawned.
    pub(crate) store_of_the_node: Option<crate::core::context::StoreOfOneNodeOpenedOnFirstUse>,
    /// The id and the latest epoch of each frame program the node declared,
    /// which outlive the helper that declared them.
    pub(crate) frame_program_epochs: Arc<FrameProgramEpochsOfOneNode>,
    /// How the node writes its device's frames on its project's beat; `None` for a helper no
    /// node's context spawned.
    pub(crate) device_frames_on_the_projects_beat:
        Option<crate::core::context::DeviceFramesOnTheProjectsBeat>,
    /// How each tick the node's frame programs submit is published as one of its project's
    /// render submissions; `None` for a helper no node's context spawned.
    pub(crate) render_submissions_of_the_node:
        Option<crate::core::context::RenderSubmissionsOfOneNode>,
    /// The clock of the node's project, whose compile point compiles the node's frame program
    /// ticks while the node is on its beat; `None` for a helper no node's context spawned.
    pub(crate) project_clock_of_the_node: Option<Arc<crate::core::context::ProjectClock>>,
    /// The process the node's helper runs in; `None` until it is spawned, and a texture asked
    /// for on it is refused.
    pub(crate) process_id_of_the_helper: Option<u32>,
    /// What the engine reads from the helper's process over all of its sockets.
    pub(crate) bytes_read_from_the_helper: Arc<BytesReadFromAHelperProcess>,
    /// Noted at the helper's first request of the GPU.
    pub(crate) works_on_the_gpu: WhetherANodeWorksOnTheGpu,
    /// How long the GPU took over the node's pass lists, as the engine measures it.
    pub(crate) graphics_time_of_the_node: Arc<crate::core::graph::GraphicsTimeMeasuredOfANode>,
}

#[cfg(test)]
impl WhatAHelperPlacedNodeReaches {
    /// What a helper reaches whose requests a test makes from this process.
    pub(crate) fn of_a_helper_answered_in_this_process() -> Self {
        Self {
            process_id_of_the_helper: Some(std::process::id()),
            ..Self::default()
        }
    }
}

/// Replace the stream facts the helper's output port carries.
pub(super) fn handle_set_output_port_stream_facts(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestSetOutputPortStreamFacts,
) -> EscalateResponse {
    let EscalateRequestSetOutputPortStreamFacts {
        request_id: _,
        port,
        stream_facts,
    } = request;
    match what_the_node_reaches
        .stream_facts_of_its_output_ports
        .replace_facts_of(&port, stream_facts)
    {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: refusal.to_string(),
        }),
    }
}

/// Answer with the current facts of the output port feeding the helper's input
/// port, or with none.
pub(super) fn handle_read_inbound_link_stream_facts(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestReadInboundLinkStreamFacts,
) -> EscalateResponse {
    let EscalateRequestReadInboundLinkStreamFacts {
        request_id: _,
        port,
        inbound_link,
    } = request;
    match what_the_node_reaches
        .upstream_stream_facts_by_its_inbound_links
        .stream_facts_of_inbound_link(&port, inbound_link.as_deref())
    {
        Ok(stream_facts) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            stream_facts,
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: refusal.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
    use crate::core::descriptors::{PacketsStreamFacts, PortStreamFacts};
    use crate::core::graph::PortInfo;
    use crate::iceoryx2::InboundLinkName;

    fn output_port_named(name: &str) -> PortInfo {
        PortInfo::declared_by_no_node_type(
            name,
            Some(crate::core::descriptors::ResolvedPin {
                pin_type: crate::core::descriptors::PinType::EncodedVideo { codecs: Vec::new() },
                flow: crate::core::descriptors::PinFlow::Stream,
            }),
        )
    }

    fn dispatched(
        what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
        request: serde_json::Value,
    ) -> EscalateResponse {
        match serde_json::from_value::<EscalateRequest>(request)
            .expect("the request decodes from its wire form")
        {
            EscalateRequest::SetOutputPortStreamFacts(request) => {
                handle_set_output_port_stream_facts(
                    what_the_node_reaches,
                    request.request_id.clone(),
                    request,
                )
            }
            EscalateRequest::ReadInboundLinkStreamFacts(request) => {
                handle_read_inbound_link_stream_facts(
                    what_the_node_reaches,
                    request.request_id.clone(),
                    request,
                )
            }
            other => panic!("not a stream-facts op: {other:?}"),
        }
    }

    #[test]
    fn a_helpers_set_replaces_its_ports_facts_and_a_downstream_read_sees_them() {
        let what_the_writer_reaches = WhatAHelperPlacedNodeReaches {
            stream_facts_of_its_output_ports: Arc::new(StreamFactsOfOutputPorts::as_declared_by(
                &[output_port_named("encoded_video")],
                None,
            )),
            ..Default::default()
        };
        let what_the_reader_reaches = WhatAHelperPlacedNodeReaches::default();
        what_the_reader_reaches
            .upstream_stream_facts_by_its_inbound_links
            .record_inbound_link(
                "video_in",
                &crate::core::graph::LinkUniqueId::from("link-1"),
                InboundLinkName::from("encoder/encoded_video"),
                "encoded_video",
                Arc::clone(&what_the_writer_reaches.stream_facts_of_its_output_ports),
            );

        let set = dispatched(
            &what_the_writer_reaches,
            json!({
                "op": "set_output_port_stream_facts",
                "request_id": "set-1",
                "port": "encoded_video",
                "stream_facts": {"family": "packets", "rfc6381_codec": "avc1.64001f", "coded_width": 1280, "coded_height": 720},
            }),
        );
        assert!(matches!(set, EscalateResponse::Ok(_)), "got {set:?}");

        let read = dispatched(
            &what_the_reader_reaches,
            json!({
                "op": "read_inbound_link_stream_facts",
                "request_id": "read-1",
                "port": "video_in",
            }),
        );
        let EscalateResponse::Ok(answer) = read else {
            panic!("the read is answered ok; got {read:?}");
        };
        assert_eq!(
            answer.stream_facts,
            Some(PortStreamFacts::Packets(PacketsStreamFacts {
                rfc6381_codec: Some("avc1.64001f".into()),
                coded_width: Some(1280),
                coded_height: Some(720),
                ..PacketsStreamFacts::default()
            }))
        );
    }

    #[test]
    fn a_set_of_facts_of_another_pin_type_is_refused_naming_the_port_and_both_types() {
        let what_the_node_reaches = WhatAHelperPlacedNodeReaches {
            stream_facts_of_its_output_ports: Arc::new(StreamFactsOfOutputPorts::as_declared_by(
                &[output_port_named("encoded")],
                None,
            )),
            ..Default::default()
        };
        let refused = dispatched(
            &what_the_node_reaches,
            json!({
                "op": "set_output_port_stream_facts",
                "request_id": "set-2",
                "port": "encoded",
                "stream_facts": {"family": "image", "frame_rate": {"numerator": 30, "denominator": 1}},
            }),
        );
        let EscalateResponse::Err(refusal) = refused else {
            panic!("facts of another pin type are refused; got {refused:?}");
        };
        assert_eq!(refusal.request_id, "set-2");
        assert!(
            refusal.message.contains("encoded") && refusal.message.contains("Texture"),
            "got {}",
            refusal.message
        );
        assert_eq!(
            what_the_node_reaches
                .stream_facts_of_its_output_ports
                .current_facts_of("encoded"),
            None
        );
    }
}
