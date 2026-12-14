// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_helper_process_pixel_exchange::{
    AcquiredTextureShape, HelperProcessGpuExchangeClient, NodeOutputPoolRequest,
};

use super::format_vocabulary::parse_texture_format_name;
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::gpu_unreachable_from_a_helper_process_error;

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
        )?;
        return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
            acquired,
        ));
    }
    let _ = texture_format;
    Err(gpu_unreachable_from_a_helper_process_error())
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
