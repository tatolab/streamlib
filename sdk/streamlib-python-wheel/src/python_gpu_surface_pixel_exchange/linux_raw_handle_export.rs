// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The file descriptors a surface's memory is handed to native code as.

use pyo3::prelude::*;

use super::gpu_surface_owned_memory::GpuSurfaceOwnedMemory;
use crate::python_helper_process_pixel_exchange::{
    HelperCheckedOutSurface, OpaqueFdAllocationExportDescription, SurfaceHandedOutAsARawHandle,
};

impl GpuSurfaceOwnedMemory {
    /// The texture or pixel buffer this surface checked out, whose raw-handle
    /// export the engine orders as
    /// [`HelperProcessGpuExchangeClient::order_a_raw_handle_export`] states.
    /// `None` for any other surface, whose export the engine does not order.
    pub(crate) fn surface_whose_raw_handle_export_the_engine_orders(
        &self,
    ) -> Option<SurfaceHandedOutAsARawHandle<'_>> {
        match &self.checked_out_surface {
            HelperCheckedOutSurface::Texture(texture_surface) => Some(
                SurfaceHandedOutAsARawHandle::Texture(&texture_surface.surface_id),
            ),
            HelperCheckedOutSurface::PixelBuffer(pixel_surface) => Some(
                SurfaceHandedOutAsARawHandle::PixelBuffer(&pixel_surface.surface_id),
            ),
            _ => None,
        }
    }

    /// A DMA-BUF fd for this surface's first plane, plus its byte size.
    ///
    /// A checked-out surface answers from the fds it was handed at
    /// check-out — they are the engine's own export, dup'd by the kernel
    /// on the way over, so there is nothing to ask the parent for.
    pub(crate) fn export_dma_buf(&self) -> PyResult<(i32, u64)> {
        self.checked_out_surface.export_dma_buf()
    }

    /// The OPAQUE_FD memory handle plus its allocation-stable shape —
    /// the raw-handle twin of [`Self::export_dma_buf`], answered from the
    /// same checked-out fds.
    pub(crate) fn export_opaque_fd(&self) -> PyResult<OpaqueFdAllocationExportDescription> {
        self.checked_out_surface.export_opaque_fd()
    }
}
