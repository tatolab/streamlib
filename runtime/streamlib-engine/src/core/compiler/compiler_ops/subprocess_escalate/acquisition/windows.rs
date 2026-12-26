// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireImage;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseErr;
use crate::core::context::GpuContextLimitedAccess;

/// Refused by name: the image is one an OpenGL importer renders into, which crosses as a DMA-BUF.
pub(in super::super) fn handle_acquire_image(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestAcquireImage,
) -> EscalateResponse {
    EscalateResponse::Err(EscalateResponseErr {
        request_id,
        message: "acquire_image is not supported on Windows, which has no DMA-BUF: acquire a \
                  texture instead"
            .to_string(),
    })
}
