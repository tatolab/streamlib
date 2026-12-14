// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `run_passes` op of one copy or one mip-chain fill, as a helper's
//! `copy_surface_to_surface()` and `fill_mip_chain()` send it.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestFillMipChainPass, EscalateRequestPass,
    EscalateRequestPassListResource, EscalateRequestRunPasses,
};

/// The list of one copy of `source_surface_id` into `destination_surface_id`
/// under `request_id`.
pub(in super::super) fn a_copy_of(
    request_id: &str,
    source_surface_id: &str,
    destination_surface_id: &str,
) -> EscalateRequest {
    EscalateRequest::RunPasses(EscalateRequestRunPasses {
        resources: [source_surface_id, destination_surface_id]
            .map(|surface_id| EscalateRequestPassListResource {
                surface_id: surface_id.to_string(),
            })
            .to_vec(),
        passes: vec![EscalateRequestPass::Copy(EscalateRequestCopyPass {
            name: None,
            source: 0,
            destination: 1,
        })],
        frame_number: None,
        request_id: request_id.to_string(),
    })
}

/// The list of one fill of `surface_id`'s mip chain under `request_id`.
pub(in super::super) fn a_mip_chain_fill_of(request_id: &str, surface_id: &str) -> EscalateRequest {
    EscalateRequest::RunPasses(EscalateRequestRunPasses {
        resources: vec![EscalateRequestPassListResource {
            surface_id: surface_id.to_string(),
        }],
        passes: vec![EscalateRequestPass::FillMipChain(
            EscalateRequestFillMipChainPass {
                name: None,
                resource: 0,
            },
        )],
        frame_number: None,
        request_id: request_id.to_string(),
    })
}
