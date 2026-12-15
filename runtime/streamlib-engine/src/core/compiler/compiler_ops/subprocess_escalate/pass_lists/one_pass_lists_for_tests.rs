// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `declare_frame_program` op of one copy or one mip-chain fill, as a
//! helper's `copy_surface_to_surface()` and `fill_mip_chain()` send it.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestFillMipChainPass,
    EscalateRequestFrameProgramResource, EscalateRequestPass,
};

/// The list of one copy of `source_surface_id` into `destination_surface_id`
/// under `request_id`.
pub(in super::super) fn a_copy_of(
    request_id: &str,
    source_surface_id: &str,
    destination_surface_id: &str,
) -> EscalateRequest {
    EscalateRequest::DeclareFrameProgram(EscalateRequestDeclareFrameProgram {
        resources: [source_surface_id, destination_surface_id]
            .map(|surface_id| {
                EscalateRequestFrameProgramResource::SurfaceId(surface_id.to_string())
            })
            .to_vec(),
        passes: vec![EscalateRequestPass::Copy(EscalateRequestCopyPass {
            name: None,
            source: 0,
            destination: 1,
            enable_bit: None,
        })],
        selectors: Vec::new(),
        extent: None,
        frame_number: None,
        request_id: request_id.to_string(),
        program: None,
    })
}

/// The list of one fill of `surface_id`'s mip chain under `request_id`.
pub(in super::super) fn a_mip_chain_fill_of(request_id: &str, surface_id: &str) -> EscalateRequest {
    EscalateRequest::DeclareFrameProgram(EscalateRequestDeclareFrameProgram {
        resources: vec![EscalateRequestFrameProgramResource::SurfaceId(
            surface_id.to_string(),
        )],
        passes: vec![EscalateRequestPass::FillMipChain(
            EscalateRequestFillMipChainPass {
                name: None,
                resource: 0,
                enable_bit: None,
            },
        )],
        selectors: Vec::new(),
        extent: None,
        frame_number: None,
        request_id: request_id.to_string(),
        program: None,
    })
}
