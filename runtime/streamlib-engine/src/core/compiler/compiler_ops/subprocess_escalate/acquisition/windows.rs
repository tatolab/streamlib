// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::escalate_op_unavailable_on_this_platform;
use super::super::handle_lifecycle::{EscalateHandleRegistry, RegisteredHandle};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireImage;
use crate::core::context::{GpuContextFullAccess, GpuContextLimitedAccess};
use crate::core::error::{Error, Result};
use crate::core::rhi::{TextureFormat, TextureShape, TextureUsages};

pub(super) fn allocate_registered_texture_for_helper(
    _full: &GpuContextFullAccess,
    _width: u32,
    _height: u32,
    _parsed_format: TextureFormat,
    _parsed_usage: TextureUsages,
    _mip_level_count: u32,
    _shape: TextureShape,
) -> Result<(String, RegisteredHandle)> {
    Err(Error::NotSupported(
        "a texture cannot cross to a node running in a process of its own on Windows yet"
            .to_string(),
    ))
}

pub(in super::super) fn handle_acquire_image(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestAcquireImage,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "acquire_image")
}
