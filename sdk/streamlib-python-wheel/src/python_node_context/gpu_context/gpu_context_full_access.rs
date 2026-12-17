// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `GpuContextFullAccess`, the privileged GPU capability a `setup` or
//! `teardown` hook receives.

use crate::python_helper_process_pixel_exchange::AcquiredTextureShape;
use std::sync::Arc;

use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGpuExchangeClient, NodeOutputPoolRequest,
};
use crate::python_node_context::format_vocabulary::parse_pixel_format_name;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_node_context::frame_program::PythonFrameProgram;
use crate::python_node_context::gpu_surface_handle::PythonGpuSurfaceHandle;
use crate::python_node_context::pass_list::PythonPassList;
use crate::python_node_context::{
    escalate_scope_cannot_cross_the_process_boundary_error,
    gpu_unreachable_from_a_helper_process_error,
};

use super::{
    acquire_storage_buffer_through_the_helper_process_exchange,
    acquire_texture_through_the_helper_process_exchange,
};

/// The privileged GPU capability a `setup` / `teardown` hook receives.
///
/// Every method here is one escalate round trip to the parent, which runs
/// the privileged work against the engine's own capability and answers
/// with a handle. That is the shape, not a degradation of one: the
/// engine's escalate gate serializes runtime-wide and waits for device
/// idle before releasing, so each op arrives back already ordered.
///
/// What does not survive the process boundary is a *scope* spanning
/// several ops — see this capability's `escalate` refusal.
#[pyclass(name = "GpuContextFullAccess", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonGpuContextFullAccess {
    /// `None` means this helper was started without its GPU channels, and
    /// every method refuses by name.
    pub(in crate::python_node_context) helper_process_exchange_client:
        Option<Arc<HelperProcessGpuExchangeClient>>,
}

#[pymethods]
impl PythonGpuContextFullAccess {
    /// Acquire a pixel buffer through the privileged path.
    #[pyo3(signature = (width, height, format = "bgra"))]
    fn acquire_pixel_buffer(
        &self,
        python: Python<'_>,
        width: u32,
        height: u32,
        format: &str,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        let pixel_format = parse_pixel_format_name(format)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let checked_out = exchange_client.acquire_pixel_buffer(
                python,
                width,
                height,
                pixel_format.wire_name(),
            )?;
            return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
                HelperCheckedOutSurface::PixelBuffer(checked_out),
            ));
        }
        let _ = (python, width, height, pixel_format);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Acquire a pooled device texture through the privileged path.
    ///
    /// `mip_level_count` above 1 gives it a mip chain, up to the full chain
    /// halving down to 1x1. A chained texture stays in the engine: a draw
    /// renders into one of its levels, `fill_mip_chain` fills the levels below
    /// 0 from level 0, and a kernel samples it, but it has no pixels this node
    /// can read and is never published.
    ///
    /// `cube` makes it the six square faces of a cube, in the order +X, -X,
    /// +Y, -Y, +Z, -Z, each with the texture's levels. A cube stays in the
    /// engine the same way: a draw renders into one face of one level, named
    /// by `color_target_array_layers`, and a kernel samples it by direction.
    ///
    /// `depth` makes it a volume of `depth` slices, each `width` x `height`,
    /// with one mip level, such as a color transform's 3D lookup table. A
    /// volume stays in the engine too: a draw renders into one slice, named by
    /// `color_target_array_layers`, and a kernel samples it as a `Sampler3D`.
    ///
    /// `copied_into_by_a_frame_program` marks a flat texture of one level that
    /// a frame program's copies write into, such as a frame an input landed
    /// for a later frame to pick: the node may hold up to 32 of one shape,
    /// counted apart from its other one-offs, and the 33rd is refused by name.
    ///
    /// `stays_in_the_node` marks a texture this node never publishes. The CPU
    /// doors reach its pixels as any texture's. On Linux the engine allocates
    /// it without sharing it, and no node in another process can open it; on
    /// macOS it stays over its IOSurface like any other texture.
    #[allow(
        clippy::too_many_arguments,
        reason = "pyo3 maps each Python keyword argument to its own parameter"
    )]
    #[pyo3(signature = (width, height, format, usage, mip_level_count = 1, cube = false, depth = None, copied_into_by_a_frame_program = false, stays_in_the_node = false))]
    fn acquire_texture(
        &self,
        python: Python<'_>,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
        mip_level_count: u32,
        cube: bool,
        depth: Option<u32>,
        copied_into_by_a_frame_program: bool,
        stays_in_the_node: bool,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        acquire_texture_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            width,
            height,
            format,
            &usage,
            mip_level_count,
            AcquiredTextureShape::of(cube, depth)?,
            None,
            copied_into_by_a_frame_program,
            stays_in_the_node,
        )
    }

    /// The texture this frame publishes into, from the node output pool
    /// named `pool_key`: a fresh `<slot>#<generation>` per call, never a slot a
    /// consumer still holds.
    ///
    /// The pool rotates through `rotation_depth` slots, grows while consumers
    /// hold frames, and at its cap refuses by name — the producer drops its
    /// own frame rather than wait.
    #[allow(
        clippy::too_many_arguments,
        reason = "pyo3 maps each Python keyword argument to its own parameter"
    )]
    #[pyo3(name = "acquire_texture_from_node_output_pool")]
    fn acquire_texture_from_node_output_pool(
        &self,
        python: Python<'_>,
        pool_key: &str,
        rotation_depth: u32,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        acquire_texture_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            width,
            height,
            format,
            &usage,
            1,
            AcquiredTextureShape::Flat,
            Some(NodeOutputPoolRequest {
                pool_key,
                rotation_depth,
            }),
            false,
            false,
        )
    }

    /// Acquire a tensor storage buffer of `shape` and `dtype` (`float32`,
    /// `float16`, `uint8`, `int32`), named by the surface id the engine minted
    /// for it. `torch.from_dlpack` reads and writes it on the GPU in place.
    fn acquire_storage_buffer(
        &self,
        python: Python<'_>,
        shape: Vec<u64>,
        dtype: &str,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        acquire_storage_buffer_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            shape,
            dtype,
            None,
        )
    }

    /// The tensor this frame publishes into, from the node output pool
    /// named `pool_key`: a fresh `<slot>#<generation>` per call, never a slot a
    /// consumer still holds; at the pool's cap, refused by name.
    #[pyo3(name = "acquire_storage_buffer_from_node_output_pool")]
    fn acquire_storage_buffer_from_node_output_pool(
        &self,
        python: Python<'_>,
        pool_key: &str,
        rotation_depth: u32,
        shape: Vec<u64>,
        dtype: &str,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        acquire_storage_buffer_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            shape,
            dtype,
            Some(NodeOutputPoolRequest {
                pool_key,
                rotation_depth,
            }),
        )
    }

    /// Convert `source_surface_id`'s YCbCr pixels (NV12 or YUYV) into
    /// `destination_surface`, an `rgba8_unorm` texture of the same extent
    /// allocated with `storage_binding` usage, returning once the
    /// destination's next reader would see them.
    ///
    /// `color_info` names the source's primaries, transfer, matrix and range;
    /// an axis it leaves unset takes the engine's YCbCr default. The source's
    /// transfer curve is kept.
    #[pyo3(signature = (source_surface_id, destination_surface, color_info = None))]
    fn convert_surface_into(
        &self,
        python: Python<'_>,
        source_surface_id: &str,
        destination_surface: &PythonGpuSurfaceHandle,
        color_info: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.convert_surface_into(
                python,
                source_surface_id,
                &destination_surface.surface_id()?,
                color_info,
            );
        }
        let _ = (python, source_surface_id, destination_surface, color_info);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Fill every level of `texture`'s mip chain below 0 from its level 0,
    /// returning once the chain's next sampler would see them.
    ///
    /// Each level is the linearly filtered half of the one above it. A texture of
    /// one level, one never written, and a retired frame each raise naming
    /// the reason.
    ///
    /// A fill is a pass list of one: called inside the node's per-frame
    /// function it belongs to that call's frame, so a frame past the project's
    /// budget of frames on the GPU raises
    /// `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
    fn fill_mip_chain(&self, python: Python<'_>, texture: &PythonGpuSurfaceHandle) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.fill_mip_chain(python, &texture.surface_id()?);
        }
        let _ = (python, texture);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Copy `source_surface_id`'s pixels into `destination_surface`, same
    /// format and extent, returning once the destination's next reader would
    /// see them.
    ///
    /// The engine picks the copy the two backings need and converts nothing:
    /// a format or extent mismatch, a retired frame, and a destination that
    /// cannot take a write-back each raise naming the reason.
    ///
    /// A copy is a pass list of one: called inside the node's per-frame
    /// function it belongs to that call's frame, so a frame past the project's
    /// budget of frames on the GPU raises
    /// `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
    fn copy_surface_to_surface(
        &self,
        python: Python<'_>,
        source_surface_id: &str,
        destination_surface: &PythonGpuSurfaceHandle,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.copy_surface_to_surface(
                python,
                source_surface_id,
                &destination_surface.surface_id()?,
            );
        }
        let _ = (python, source_surface_id, destination_surface);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Open a scope that records GPU work as one pass list, as
    /// `ctx.gpu_limited_access.pass_list()` does: several dispatches cost one
    /// round trip, one submission and one stall instead of N of each, and a
    /// list holding no draw returns with every write visible.
    fn pass_list(&self) -> PythonPassList {
        PythonPassList::new(self.helper_process_exchange_client.as_ref().map(Arc::clone))
    }

    /// The retained frame program this node keeps under `name`: declared
    /// once with `with program.declare() as declaration:`, through every
    /// builder `pass_list()` has, and run each frame with `with
    /// program.frame() as frame:`, which sends the engine only the values
    /// the frame sets, through shared memory. A node keeps one program
    /// object per name: asking again answers the same one, on either
    /// capability.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn frame_program(&self, python: Python<'_>, name: &str) -> PyResult<Py<PythonFrameProgram>> {
        PythonFrameProgram::of_this_node(
            python,
            name,
            self.helper_process_exchange_client.as_ref().map(Arc::clone),
        )
    }

    #[expect(
        clippy::unused_self,
        reason = "the refusal is this capability's whole answer for escalation"
    )]
    #[expect(
        unused_variables,
        reason = "the Python-visible parameter name is the API; stubtest compares it"
    )]
    fn escalate(&self, privileged_callback: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        Err(escalate_scope_cannot_cross_the_process_boundary_error(
            "ctx.gpu_limited_access",
        ))
    }

    /// Block until the GPU device is idle.
    fn wait_device_idle(&self, python: Python<'_>) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.wait_device_idle(python);
        }
        let _ = python;
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}
