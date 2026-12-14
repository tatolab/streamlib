// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::surface_bound_kernel_binding::publish_bound_surface_layouts_to_surface_share;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestFillMipChain;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;

/// Fill a texture's mip chain from its level 0 on a helper's behalf,
/// answering once the fill has retired with the layout the texture settled
/// in, so the helper's next kernel run names it.
pub(in super::super) fn handle_fill_mip_chain(
    sandbox: &GpuContextLimitedAccess,
    request_id: String,
    request: EscalateRequestFillMipChain,
) -> EscalateResponse {
    let EscalateRequestFillMipChain {
        request_id: _,
        surface_id,
    } = request;
    match sandbox.fill_mip_chain_of_surface(&surface_id) {
        Ok(settled) => {
            let texture_layouts_after_the_run = publish_bound_surface_layouts_to_surface_share(
                sandbox.surface_store(),
                std::slice::from_ref(&settled),
                |_| None,
            );
            EscalateResponse::Ok(EscalateResponseOk {
                request_id,
                handle_id: surface_id,
                texture_layouts_after_the_run: Some(texture_layouts_after_the_run),
                ..Default::default()
            })
        }
        Err(failure) => EscalateResponse::Err(EscalateResponseErr {
            request_id,
            message: format!("fill_mip_chain failed: {failure}"),
        }),
    }
}
