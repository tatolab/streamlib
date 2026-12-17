// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::{AcquireAnswered, HelperCheckedOutSurface};
use crate::python_helper_process_pixel_exchange::{
    AcquiredTextureShape, HelperProcessGpuExchangeClient, NodeOutputPoolRequest,
};

use super::format_vocabulary::parse_texture_format_name;
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::gpu_unreachable_from_a_helper_process_error;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::pass_list_textures::{DeclaredTextureOfAList, ExportedThroughAPool};

mod gpu_context_full_access;
mod gpu_context_full_access_kernels;
#[cfg(target_os = "linux")]
mod gpu_context_full_access_surface_exchange_linux;
#[cfg(target_os = "macos")]
mod gpu_context_full_access_surface_exchange_macos;
mod gpu_context_full_access_surface_exchange_platform_refusals;
mod gpu_context_limited_access;
mod graphics_kernel_arguments;

pub(crate) use graphics_kernel_arguments::CREATE_GRAPHICS_KERNEL;

pub(crate) use gpu_context_full_access::PythonGpuContextFullAccess;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use gpu_context_full_access_surface_exchange_linux::export_a_raw_handle_once_ordered;
pub(crate) use gpu_context_limited_access::{
    PooledGpuFrameClaimHeldByARead, PythonGpuContextLimitedAccess,
};

pub(crate) fn gpu_operation_error(failure: impl std::fmt::Display) -> PyErr {
    PyRuntimeError::new_err(failure.to_string())
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    allow(unused_variables, reason = "only the Linux and macOS builds read it")
)]
#[expect(
    clippy::too_many_arguments,
    reason = "each is one field of the acquire the wire carries"
)]
fn acquire_texture_through_the_helper_process_exchange(
    helper_process_exchange_client: Option<&Arc<HelperProcessGpuExchangeClient>>,
    python: Python<'_>,
    width: u32,
    height: u32,
    format: &str,
    usage: &[String],
    mip_level_count: u32,
    shape: AcquiredTextureShape,
    node_output_pool: Option<NodeOutputPoolRequest<'_>>,
    copied_into_by_a_frame_program: bool,
    stays_in_the_node: bool,
) -> PyResult<PythonGpuSurfaceHandle> {
    let texture_format = parse_texture_format_name(format)?;
    #[cfg(target_os = "linux")]
    if let Some(exchange_client) = helper_process_exchange_client {
        let acquired = exchange_client.acquire_texture(
            python,
            width,
            height,
            texture_format,
            usage,
            mip_level_count,
            shape,
            node_output_pool,
            copied_into_by_a_frame_program,
            stays_in_the_node,
        )?;
        return Ok(PythonGpuSurfaceHandle::from_helper_acquired_texture(
            acquired,
        ));
    }
    #[cfg(target_os = "macos")]
    if let Some(exchange_client) = helper_process_exchange_client {
        let acquired = exchange_client.acquire_texture(
            python,
            width,
            height,
            texture_format,
            usage,
            mip_level_count,
            shape,
            node_output_pool,
            copied_into_by_a_frame_program,
            stays_in_the_node,
        )?;
        return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
            acquired,
        ));
    }
    let _ = texture_format;
    Err(gpu_unreachable_from_a_helper_process_error())
}

/// The handle of the frame a pass list published for a texture it exported
/// through `exported_through`, of the extent, format and usage `exported_as`
/// names, as `reply` names it: what an acquire from that pool would have
/// answered. The run that exported the
/// frame noted its descriptor, with the layout and completion value the run
/// left, so the handle notes nothing of its own.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn handle_of_a_frame_a_list_exported(
    exchange_client: &Arc<HelperProcessGpuExchangeClient>,
    python: Python<'_>,
    exported_as: &DeclaredTextureOfAList,
    exported_through: &ExportedThroughAPool,
    reply: &Bound<'_, PyAny>,
) -> PyResult<PythonGpuSurfaceHandle> {
    let answered = AcquireAnswered {
        handle_id: reply.get_item("handle_id")?.extract()?,
        gpu_pool_slot_frame: None,
        width: exported_as.width,
        height: exported_as.height,
        format: &exported_as.format,
        mip_level_count: 1,
        shape: AcquiredTextureShape::Flat,
    };
    let answered = exchange_client.texture_an_acquire_answered(
        python,
        answered,
        Some(NodeOutputPoolRequest {
            pool_key: &exported_through.output_pool_key,
            rotation_depth: exported_through.rotation_depth,
        }),
    )?;
    #[cfg(target_os = "linux")]
    return Ok(PythonGpuSurfaceHandle::from_helper_acquired_texture(
        answered,
    ));
    #[cfg(target_os = "macos")]
    return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
        answered,
    ));
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    expect(
        unused_variables,
        reason = "off Linux and macOS the request is refused before it reaches the parent"
    )
)]
fn acquire_storage_buffer_through_the_helper_process_exchange(
    helper_process_exchange_client: Option<&Arc<HelperProcessGpuExchangeClient>>,
    python: Python<'_>,
    shape: Vec<u64>,
    dtype: &str,
    node_output_pool: Option<NodeOutputPoolRequest<'_>>,
) -> PyResult<PythonGpuSurfaceHandle> {
    let tensor_layout = streamlib::sdk::rhi::TensorStorageBufferLayout::from_wire(shape, dtype)
        .map_err(|refusal| pyo3::exceptions::PyValueError::new_err(refusal.to_string()))?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(exchange_client) = helper_process_exchange_client {
        let acquired =
            exchange_client.acquire_storage_buffer(python, &tensor_layout, node_output_pool)?;
        return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
            HelperCheckedOutSurface::StorageBuffer(acquired),
        ));
    }
    Err(gpu_unreachable_from_a_helper_process_error())
}
