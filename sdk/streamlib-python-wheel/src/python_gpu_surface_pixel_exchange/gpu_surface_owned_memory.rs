// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The memory behind a GPU surface handle, shared by the handle and every
//! DLPack capsule minted from it.

use std::sync::Arc;

use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::python_cuda_pixel_exchange::CudaStreamsWritingOneSurface;
use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::python_helper_process_pixel_exchange::HelperCpuReadbackExport;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use super::pending_staged_write_back_to_surface::PendingStagedWriteBackToSurface;

/// The engine value plus the surface-store release it owes, held behind
/// an `Arc` shared by the Python handle and every DLPack capsule minted
/// from it.
///
/// Release runs in `Drop` rather than on `close()` precisely so a tensor
/// that outlives its frame keeps addressing live memory: the last holder
/// settles the debt, whether that is the handle or a capsule Python is
/// still holding.
pub(crate) struct GpuSurfaceOwnedMemory {
    pub(super) checked_out_surface: HelperCheckedOutSurface,
    /// The readback staging whose mapping this surface's host views address,
    /// kept as long as they are: another handle over the surface can let go
    /// of it first.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) cpu_readback_export: std::sync::OnceLock<Arc<HelperCpuReadbackExport>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) minted_surface_id: Option<String>,
    /// The one staged edit outstanding against this surface, whichever
    /// door staged it.
    ///
    /// It lives here, not on the handle or the scope, because the thing it
    /// is about is the *surface*: the handle's CPU door and every
    /// device-tensor scope that handle mints all publish over these same
    /// pixels out of different stagings, and each staging was filled
    /// before the others' edits existed. One cell they all reach is what
    /// makes the second door's refusal reach the first door's edit.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) pending_staged_write_back: PendingStagedWriteBackToSurface,
    /// Whether a device-tensor scope over this surface is entered. A second
    /// one would share the first's staging and its pending edit, and its
    /// exit would publish the first's edit early and leave the first's
    /// later writes unarmed.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) a_device_tensor_scope_is_entered: std::sync::atomic::AtomicBool,
    /// The streams whose writes to a device staging of this surface a
    /// write-back waits for. A tensor surface has no staging, and keeps its
    /// own.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) cuda_streams_writing_its_stagings: CudaStreamsWritingOneSurface,
}

impl GpuSurfaceOwnedMemory {
    pub(crate) fn new(
        checked_out_surface: HelperCheckedOutSurface,
        #[cfg_attr(
            target_os = "macos",
            expect(
                unused_variables,
                reason = "only the Linux and Windows device and CPU-readback exports name the surface by its id"
            )
        )]
        minted_surface_id: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            checked_out_surface,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            cpu_readback_export: std::sync::OnceLock::new(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            minted_surface_id,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            pending_staged_write_back: PendingStagedWriteBackToSurface::new_unarmed(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            a_device_tensor_scope_is_entered: std::sync::atomic::AtomicBool::new(false),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            cuda_streams_writing_its_stagings: CudaStreamsWritingOneSurface::default(),
        })
    }

    /// The tensor storage buffer this surface is, if it is one.
    pub(crate) fn tensor_storage_buffer(
        &self,
    ) -> Option<&crate::python_helper_process_pixel_exchange::HelperCheckedOutStorageBuffer> {
        self.checked_out_surface.tensor_storage_buffer()
    }

    /// Take `streams`, each a `cudaStream_t` as an integer, as every CUDA
    /// stream that writes this surface's device tensors, so ordering their
    /// writes waits for those alone.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn name_the_cuda_streams_writing_it(&self, streams: Vec<usize>) {
        match self.tensor_storage_buffer() {
            Some(storage_buffer) => storage_buffer.cuda_streams_writing_it.name(streams),
            None => self.cuda_streams_writing_its_stagings.name(streams),
        }
    }

    /// Return once no list of this helper still copies out of this surface on
    /// the GPU, where it is a pixel buffer this helper acquired, before it is
    /// written outside the engine's queue, as the CPU writes it through its own
    /// mapping; any other surface returns at once.
    pub(crate) fn wait_for_this_helpers_gpu_reads_before_a_write_outside_the_engine(
        &self,
        python: Python<'_>,
    ) -> PyResult<()> {
        match &self.checked_out_surface {
            HelperCheckedOutSurface::PixelBuffer(pixel_surface) => pixel_surface
                .wait_for_this_helpers_gpu_reads_before_a_write_outside_the_engine(python),
            _ => Ok(()),
        }
    }

    /// No export staging exists on macOS: a surface is its IOSurface's own
    /// mapping.
    #[cfg(target_os = "macos")]
    pub(crate) fn cpu_reach_goes_through_the_export_staging(&self) -> bool {
        false
    }
}
