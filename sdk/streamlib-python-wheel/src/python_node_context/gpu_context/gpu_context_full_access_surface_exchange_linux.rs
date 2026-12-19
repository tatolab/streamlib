// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surfaces `GpuContextFullAccess` exports to, and imports from, another
//! process or API on Linux: DMA-BUF and opaque-fd exports, and DMA-BUF imports.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_helper_process_pixel_exchange::SurfaceHandedOutAsARawHandle;
use crate::python_helper_process_pixel_exchange::foreign_dma_buf_plane_layout;
use crate::python_node_context::format_vocabulary::parse_pixel_format_name;
use crate::python_node_context::gpu_surface_check_out_lease::PythonOpaqueFdAllocationExport;
use crate::python_node_context::gpu_surface_handle::PythonGpuSurfaceHandle;
use crate::python_node_context::gpu_unreachable_from_a_helper_process_error;

use super::PythonGpuContextFullAccess;

#[pymethods]
impl PythonGpuContextFullAccess {
    /// Export a DMA-BUF file descriptor for `surface`, for native code that
    /// speaks DMA-BUF — EGL, a V4L2 output device, another process.
    ///
    /// Returns `(fd, byte_size)`. **The caller owns the fd** and must close
    /// it, or hand it to something that takes ownership.
    ///
    /// The fds arrived here over SCM_RIGHTS when the surface was checked out,
    /// and they are the same ones a host-side export would mint. The engine
    /// orders the export first, a texture's after its writes and a pixel
    /// buffer's after this node's copies out of it, as
    /// [`HelperProcessGpuExchangeClient::order_a_raw_handle_export`] states.
    fn export_dma_buf(
        &self,
        python: Python<'_>,
        surface: &PythonGpuSurfaceHandle,
    ) -> PyResult<(i32, u64)> {
        let owned_memory = surface.owned_memory()?;
        export_a_raw_handle_once_ordered(
            python,
            self.helper_process_exchange_client.as_deref(),
            owned_memory.surface_whose_raw_handle_export_the_engine_orders(),
            || python.detach(|| owned_memory.export_dma_buf()),
        )
    }

    /// Export the OPAQUE_FD memory handle for `surface` — a texture or a
    /// pixel buffer — for native code that runs its own Vulkan or CUDA
    /// external-memory import against the allocation.
    ///
    /// Returns a [`PythonOpaqueFdAllocationExport`]. **The caller owns the
    /// fd** — a successful foreign import adopts it; close it after a
    /// failed one. Consume a texture's as an image: a linear mapping over
    /// OPTIMAL-tiled memory yields block-linear bytes, never pixels.
    ///
    /// The fd arrived here over SCM_RIGHTS when the surface was checked out.
    /// The engine orders the export first, a texture's after its writes and
    /// a pixel buffer's after this node's copies out of it, as
    /// [`HelperProcessGpuExchangeClient::order_a_raw_handle_export`] states.
    fn export_opaque_fd(
        &self,
        python: Python<'_>,
        surface: &PythonGpuSurfaceHandle,
    ) -> PyResult<PythonOpaqueFdAllocationExport> {
        let owned_memory = surface.owned_memory()?;
        export_a_raw_handle_once_ordered(
            python,
            self.helper_process_exchange_client.as_deref(),
            owned_memory.surface_whose_raw_handle_export_the_engine_orders(),
            || python.detach(|| owned_memory.export_opaque_fd()),
        )
        .map(Into::into)
    }

    /// Import a foreign DMA-BUF file descriptor as a surface this graph can
    /// resolve. The caller keeps ownership of `fd` — the kernel dups it on
    /// the SCM_RIGHTS crossing — and may close it once this returns.
    ///
    /// `plane_offsets` and `plane_strides` state where each plane of `format`
    /// sits inside the `byte_size`-byte allocation; without them one plane's
    /// pitch is `byte_size / height` and several planes sit tightly packed.
    #[pyo3(signature = (
        fd,
        width,
        height,
        format = "bgra",
        byte_size = None,
        plane_offsets = None,
        plane_strides = None,
        drm_format_modifier = 0,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one stated property of the foreign allocation"
    )]
    fn import_dma_buf(
        &self,
        python: Python<'_>,
        fd: i32,
        width: u32,
        height: u32,
        format: &str,
        byte_size: Option<u64>,
        plane_offsets: Option<Vec<u64>>,
        plane_strides: Option<Vec<u64>>,
        drm_format_modifier: u64,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        let pixel_format = parse_pixel_format_name(format)?;
        let (allocation_byte_size, planes) = foreign_dma_buf_plane_layout(
            pixel_format,
            width,
            height,
            byte_size,
            plane_offsets,
            plane_strides,
            drm_format_modifier,
        )
        .map_err(PyValueError::new_err)?;
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let checked_out = exchange_client.import_foreign_dma_buf(
                python,
                fd,
                width,
                height,
                pixel_format,
                allocation_byte_size,
                &planes,
            )?;
            return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
                HelperCheckedOutSurface::PixelBuffer(checked_out),
            ));
        }
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// Hand out a raw handle through `export` once the engine has ordered the
/// export of `surface`, as
/// [`HelperProcessGpuExchangeClient::order_a_raw_handle_export`] states.
/// Where there is no surface to order, or the helper has no exchange client,
/// `export` runs at once. A refusal of the ordering raises, and nothing is
/// handed out.
pub(crate) fn export_a_raw_handle_once_ordered<Exported>(
    python: Python<'_>,
    exchange_client: Option<&HelperProcessGpuExchangeClient>,
    surface: Option<SurfaceHandedOutAsARawHandle<'_>>,
    export: impl FnOnce() -> PyResult<Exported>,
) -> PyResult<Exported> {
    if let (Some(exchange_client), Some(surface)) = (exchange_client, surface) {
        exchange_client.order_a_raw_handle_export(python, surface)?;
    }
    export()
}
