// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `GpuContextLimitedAccess`, the non-allocating GPU capability a node holds
//! for its whole life.

use crate::python_helper_process_pixel_exchange::AcquiredTextureShape;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib_scope::CallTooSlowForAFrame;

use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGpuExchangeClient, NodeOutputPoolRequest,
};
use crate::python_node_context::PythonGraphicsKernelRequest;
use crate::python_node_context::format_vocabulary::parse_pixel_format_name;
use crate::python_node_context::frame_program::PythonFrameProgram;
use crate::python_node_context::gpu_surface_check_out_lease::PythonGpuSurfaceCheckOutLease;
use crate::python_node_context::gpu_surface_handle::PythonGpuSurfaceHandle;
use crate::python_node_context::kernel_wire_encoding::{
    declared_compute_bindings_to_wire, encode_lowercase_hex, kernel_samplers_to_wire,
};
use crate::python_node_context::kernels::{PythonAccelerationStructureHandle, PythonComputeKernel};
use crate::python_node_context::pass_list::PythonPassList;
use crate::python_node_context::scene_of_triangle_meshes::build_scene_of_triangle_meshes_through_the_helper_process_exchange;
use crate::python_node_context::{
    PythonGeometryBuffer, create_geometry_buffer_through_the_helper_process_exchange,
    escalate_scope_cannot_cross_the_process_boundary_error,
    gpu_unreachable_from_a_helper_process_error,
};
use crate::python_node_scope::raised_while_a_frame_runs;

use super::graphics_kernel_arguments::GraphicsKernelArguments;
use super::{
    acquire_storage_buffer_through_the_helper_process_exchange,
    acquire_texture_through_the_helper_process_exchange,
};

/// The claim a read took on the pooled GPU frame it carried, which holds the
/// frame's slot against a rehand for as long as the read's payload is held.
pub(crate) struct PooledGpuFrameClaimHeldByARead(
    #[expect(
        dead_code,
        reason = "the claim is released by its own Drop; nothing reads it, and that is the point"
    )]
    Arc<crate::python_helper_process_pixel_exchange::GpuPoolSlotFrameClaimOfThisImporter>,
);

#[pyclass(name = "GpuContextLimitedAccess", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonGpuContextLimitedAccess {
    helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    /// Each graphics kernel asked for in a frame, by its registration, so asking again hands
    /// back the same request rather than building it again.
    graphics_kernel_requests: Mutex<HashMap<String, PythonGraphicsKernelRequest>>,
}

impl PythonGpuContextLimitedAccess {
    pub(crate) fn new_for_helper_process(
        helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> Self {
        Self {
            helper_process_exchange_client,
            graphics_kernel_requests: Mutex::default(),
        }
    }

    /// Take in the pooled GPU frame a read carried and claim it in the pool's
    /// claim table; `None` where no claim table covers the frame.
    pub(crate) fn note_and_claim_the_pooled_gpu_frame_a_read_carries(
        &self,
        python: Python<'_>,
        pooled_frame: streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody,
        beat_tick: Option<i64>,
    ) -> PyResult<Option<PooledGpuFrameClaimHeldByARead>> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return python
                .detach(|| {
                    let claim = exchange_client
                        .note_and_claim_the_pooled_gpu_frame_a_read_carries(pooled_frame)?;
                    exchange_client
                        .note_the_message_that_brought_a_pooled_gpu_frame(&pooled_frame, beat_tick);
                    Ok(claim)
                })
                .map(|claim| claim.map(PooledGpuFrameClaimHeldByARead));
        }
        let _ = (python, pooled_frame, beat_tick);
        Ok(None)
    }

    /// The surface id the pooled frame a read carried is published under;
    /// `None` where this helper holds no claim table covering it.
    pub(crate) fn published_frame_id_of_the_pooled_gpu_frame(
        &self,
        pooled_frame: &streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody,
    ) -> Option<String> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.published_frame_id_of_the_pooled_gpu_frame(pooled_frame);
        }
        let _ = pooled_frame;
        None
    }

    /// The descriptor a write naming the pooled GPU frame `published_frame_id`
    /// carries, as this helper last read or acquired the frame.
    pub(crate) fn descriptor_of_the_pooled_gpu_frame_named(
        &self,
        published_frame_id: &str,
    ) -> Option<streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.descriptor_of_the_pooled_gpu_frame_named(published_frame_id);
        }
        let _ = published_frame_id;
        None
    }
}

#[pymethods]
impl PythonGpuContextLimitedAccess {
    /// Acquire a pixel buffer from the pre-reserved pool.
    ///
    /// The pool lives with the engine: the parent allocates and checks the
    /// buffer into surface-share, and this process checks it out and imports
    /// the mapping — same handle, same views.
    #[pyo3(signature = (width, height, format = "bgra"))]
    fn acquire_pixel_buffer(
        &self,
        python: Python<'_>,
        width: u32,
        height: u32,
        format: &str,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        let pixel_format = parse_pixel_format_name(format)?;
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

    /// Acquire a device texture of `format` with `usage`.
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
    /// doors reach its pixels as any texture's. On Linux and Windows the engine allocates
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

    /// Create a buffer a graphics draw pulls vertices or indices from, of
    /// `byte_size` bytes, or of `data`'s length, with `data` written at its
    /// start and every other byte zero.
    ///
    /// `usage` is some of `"vertex"` and `"index"`, the roles a draw binds the
    /// buffer in, `"acceleration_structure_input"`, which
    /// `build_scene_of_triangle_meshes` reads, and `"storage"`, a storage
    /// buffer binding a kernel reads or writes, named beside another and never
    /// beside `"index"`; any other use is refused.
    /// Allowed while a frame runs; it lives as long as the returned object
    /// does, and `write` fills it again.
    #[pyo3(signature = (data, usage, byte_size = None))]
    fn create_geometry_buffer(
        &self,
        python: Python<'_>,
        data: Option<&[u8]>,
        usage: Vec<String>,
        byte_size: Option<u64>,
    ) -> PyResult<PythonGeometryBuffer> {
        create_geometry_buffer_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            data,
            &usage,
            byte_size,
        )
    }

    /// Build the top-level acceleration structure a trace, or a dispatch
    /// tracing rays inline, binds, over the meshes of a geometry buffer.
    ///
    /// `vertices` was created with `"acceleration_structure_input"` among its
    /// usages, and holds corners of `stride` bytes, three to a triangle, each
    /// with its position, three `float32`s, `position_offset` bytes in. Each
    /// of `meshes` is a `(first corner, corner count)` of them. `placed` is a
    /// record of 56 bytes for each mesh placed: its row-major 3×4 transform as
    /// twelve `float32`s, then its place in `meshes` and its 8-bit mask, each a
    /// `uint32`. Allowed while a frame runs, and waits for none: what runs
    /// after it traces the scene built. The scene keeps nothing of `vertices`,
    /// and its handle's `place` moves its meshes. Those whose places
    /// `built_again` holds may be built again by a pass list's
    /// `build_meshes_again` as their corners move. `boxes` may say where each
    /// mesh's corners lie, a record of 24 bytes for each of `meshes`: the
    /// lowest and then the highest corner of the box around them, three
    /// `float32`s each. A recording tells by it how far the placed meshes
    /// overlap, and nothing is drawn or traced by it.
    #[pyo3(signature = (vertices, stride, meshes, placed, *, position_offset = 0, label = "", built_again = Vec::new(), boxes = None))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the Python signature, one argument each"
    )]
    fn build_scene_of_triangle_meshes(
        &self,
        python: Python<'_>,
        vertices: &PythonGeometryBuffer,
        stride: u32,
        meshes: Vec<(u32, u32)>,
        placed: &[u8],
        position_offset: u32,
        label: &str,
        built_again: Vec<u32>,
        boxes: Option<&[u8]>,
    ) -> PyResult<PythonAccelerationStructureHandle> {
        build_scene_of_triangle_meshes_through_the_helper_process_exchange(
            self.helper_process_exchange_client.as_ref(),
            python,
            vertices,
            stride,
            &meshes,
            placed,
            position_offset,
            label,
            &built_again,
            boxes.unwrap_or_default(),
        )
    }

    /// Build a compute kernel from Slang source, or from pre-compiled SPIR-V.
    ///
    /// Built in a node's body, or in a computed value's build so the kernel is
    /// built again when an input it reads changes; the kernel a build replaces
    /// is released when its `close()` runs. The engine compiles `source` and
    /// reflects the shader at construction, taking its binding names from
    /// it — those names are what `dispatch` resolves against. Re-creating an
    /// identical kernel is free of compilation.
    ///
    /// `samplers` chooses, by binding name, how a `sampled_texture` binding
    /// filters: `{"albedo": {"filter": "linear", "mipmap": "linear",
    /// "address": "repeat", "anisotropy": 16}}`, each key optional. A binding
    /// it leaves out samples bilinearly from level 0, clamped to the edge.
    #[pyo3(signature = (source = None, spirv = None, push_constant_size = 0, bindings = None, entry_point = "main", samplers = None))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the registration the wire carries"
    )]
    fn create_compute_kernel(
        &self,
        python: Python<'_>,
        source: Option<&str>,
        spirv: Option<&[u8]>,
        push_constant_size: u32,
        bindings: Option<&Bound<'_, PyDict>>,
        entry_point: &str,
        samplers: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<PythonComputeKernel> {
        raised_while_a_frame_runs(
            CallTooSlowForAFrame::CreatesAKernel,
            "create_compute_kernel",
        )?;
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let declared = declared_compute_bindings_to_wire(python, bindings)?;
            let wire_samplers = kernel_samplers_to_wire(python, samplers)?;
            // Neither and both are refused engine-side, in the one place the
            // rule is written; forwarding both fields keeps the wheel from
            // becoming a second spelling of it that can drift.
            let spirv_hex = spirv.map(encode_lowercase_hex).unwrap_or_default();
            let (kernel_id, reflected_binding_kinds) = exchange_client.register_compute_kernel(
                python,
                source.unwrap_or_default(),
                &spirv_hex,
                entry_point,
                push_constant_size,
                declared.as_any(),
                &wire_samplers,
            )?;
            return Ok(PythonComputeKernel::registered(
                kernel_id,
                push_constant_size,
                reflected_binding_kinds,
                Arc::clone(exchange_client),
            ));
        }
        let _ = (
            python,
            source,
            spirv,
            push_constant_size,
            bindings,
            entry_point,
            samplers,
        );
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Ask for a graphics kernel to be built off the frame, with the arguments
    /// `GpuContextFullAccess.create_graphics_kernel` takes, and get the request
    /// back at once.
    ///
    /// For a kernel a node learns it needs only while it runs, such as a
    /// material a scene brings: allowed in the per-frame function, where
    /// `create_graphics_kernel` is refused. The engine compiles and builds it
    /// on a thread of its own, so neither this frame nor any draw waits for
    /// it. The request's `state` reads `"building"`, then `"ready"`, when
    /// `kernel()` hands back a kernel that draws as any other, or `"refused"`,
    /// when `refusal` says why; a frame draws something else until then.
    /// Asking again with the same arguments hands back the same request, so a
    /// frame may ask every time it runs.
    #[pyo3(signature = (
        color_attachment_formats,
        vertex_source = None,
        vertex_spirv = None,
        vertex_entry_point = "main",
        fragment_source = None,
        fragment_spirv = None,
        fragment_entry_point = "main",
        push_constant_size = 0,
        bindings = None,
        label = "",
        topology = "triangle_list",
        polygon_mode = "fill",
        cull_mode = "none",
        front_face = "counter_clockwise",
        line_width = 1.0,
        color_write_channels = "rgba",
        color_blend = None,
        dynamic_state = "viewport_scissor",
        vertex_input = None,
        depth_test = None,
        depth_write = None,
        samplers = None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the same keyword arguments as create_graphics_kernel, which mirror the wire"
    )]
    fn request_graphics_kernel(
        &self,
        python: Python<'_>,
        color_attachment_formats: Vec<String>,
        vertex_source: Option<&str>,
        vertex_spirv: Option<&[u8]>,
        vertex_entry_point: &str,
        fragment_source: Option<&str>,
        fragment_spirv: Option<&[u8]>,
        fragment_entry_point: &str,
        push_constant_size: u32,
        bindings: Option<&Bound<'_, PyDict>>,
        label: &str,
        topology: &str,
        polygon_mode: &str,
        cull_mode: &str,
        front_face: &str,
        line_width: f32,
        color_write_channels: &str,
        color_blend: Option<&Bound<'_, PyDict>>,
        dynamic_state: &str,
        vertex_input: Option<&Bound<'_, PyAny>>,
        depth_test: Option<&str>,
        depth_write: Option<bool>,
        samplers: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<PythonGraphicsKernelRequest> {
        let arguments = GraphicsKernelArguments {
            color_attachment_formats,
            vertex_source,
            vertex_spirv,
            vertex_entry_point,
            fragment_source,
            fragment_spirv,
            fragment_entry_point,
            push_constant_size,
            bindings,
            label,
            topology,
            polygon_mode,
            cull_mode,
            front_face,
            line_width,
            color_write_channels,
            color_blend,
            dynamic_state,
            vertex_input,
            depth_test,
            depth_write,
            samplers,
        };
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let registration = arguments.registration_op(python)?;
            let key = registration.repr()?.to_string();
            let mut requests = self
                .graphics_kernel_requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let request = requests.entry(key).or_insert_with(|| {
                PythonGraphicsKernelRequest::building(
                    registration.unbind(),
                    push_constant_size,
                    Arc::clone(exchange_client),
                )
            });
            return Ok(request.sharing_the_build_of());
        }
        let _ = (python, arguments);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Open a scope that records a frame's GPU work as one pass list.
    ///
    /// `kernel.draw()` and `kernel.dispatch()` each send one pass;
    /// `frame.draw(kernel, ...)`, `frame.dispatch(kernel, ...)`,
    /// `frame.copy(...)` and `frame.fill_mip_chain(...)` inside this scope
    /// record one each, in call order, and leaving the scope sends them all as
    /// a single request: one round trip and one submission for the frame. A
    /// list holding a draw returns once the engine's queue has it; any other
    /// once its work is done.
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
    fn frame_program(&self, python: Python<'_>, name: &str) -> PyResult<Py<PythonFrameProgram>> {
        PythonFrameProgram::of_this_node(
            python,
            name,
            self.helper_process_exchange_client.as_ref().map(Arc::clone),
        )
    }

    /// Run `privileged_callback` with a temporary full-access GPU capability.
    ///
    /// Refused, and it is the shape rather than the reach that refuses it —
    /// the same answer `ctx.gpu_full_access.escalate` gives, because it is
    /// the same door.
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
            "ctx.gpu_full_access",
        ))
    }

    fn resolve_surface(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<PythonGpuSurfaceHandle> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let checked_out = exchange_client.resolve_surface(python, surface_id)?;
            return Ok(PythonGpuSurfaceHandle::from_helper_checked_out_surface(
                checked_out,
            ));
        }
        let _ = (python, surface_id);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Claim a published surface against producer reuse until the returned
    /// lease is dropped.
    ///
    /// The cheap half of [`resolve_surface`]: it holds the frame still without
    /// importing its memory, so an object that wants only the pixels it was
    /// handed to stay put can keep the lease in a field and let its own
    /// lifetime do the releasing.
    ///
    /// [`resolve_surface`]: PythonGpuContextLimitedAccess::resolve_surface
    fn claim_surface_against_producer_reuse(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<PythonGpuSurfaceCheckOutLease> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let claimed = python
                .detach(|| exchange_client.claim_surface_against_producer_reuse(surface_id))?;
            return Ok(PythonGpuSurfaceCheckOutLease {
                claimed_surface_id: surface_id.to_string(),
                held_against_producer_reuse: claimed,
            });
        }
        let _ = (python, surface_id);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Whether an edit written back into this surface publishes at all —
    /// the engine's one answer for every write door: a write-back belongs
    /// to a pooled frame whose allocation is its only backing, or to a
    /// registered texture that takes a recorded copy in; a frame backed by
    /// neither answers `False`.
    /// `writable()` refuses on this answer; `cpu()` hands its array out
    /// read-only on it.
    fn surface_can_take_write_back(&self, python: Python<'_>, surface_id: &str) -> PyResult<bool> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.surface_can_take_write_back(python, surface_id);
        }
        let _ = (python, surface_id);
        Err(gpu_unreachable_from_a_helper_process_error())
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
}
