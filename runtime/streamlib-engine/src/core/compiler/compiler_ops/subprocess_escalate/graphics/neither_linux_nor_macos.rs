// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::escalate_op_unavailable_on_this_platform;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCreateGeometryBuffer, EscalateRequestOrderAStorageBufferRewrite,
    EscalateRequestRefillGeometryBuffer, EscalateRequestRegisterGraphicsKernel,
    EscalateRequestWaitForTheGpuReadsOfAPixelBuffer,
};
use crate::core::context::GpuContextLimitedAccess;

pub(in super::super) fn handle_register_graphics_kernel(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestRegisterGraphicsKernel,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "register_graphics_kernel")
}

pub(in super::super) fn handle_create_geometry_buffer(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestCreateGeometryBuffer,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "create_geometry_buffer")
}

pub(in super::super) fn handle_refill_geometry_buffer(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestRefillGeometryBuffer,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "refill_geometry_buffer")
}

pub(in super::super) fn handle_order_a_storage_buffer_rewrite(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestOrderAStorageBufferRewrite,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "order_a_storage_buffer_rewrite")
}

pub(in super::super) fn handle_wait_for_the_gpu_reads_of_a_pixel_buffer(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestWaitForTheGpuReadsOfAPixelBuffer,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "wait_for_the_gpu_reads_of_a_pixel_buffer")
}
