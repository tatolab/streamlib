// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The graphics and ray-tracing kernels and the acceleration structures
//! `GpuContextFullAccess` creates.

use std::sync::{Arc, Mutex};

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib_scope::CallTooSlowForAFrame;

use crate::python_helper_process_pixel_exchange::HelperProcessRayTracingKernelRegistration;
use crate::python_node_context::gpu_unreachable_from_a_helper_process_error;
use crate::python_node_context::kernel_wire_encoding::{
    RAY_TRACING_BINDING_KIND_WIRE_NAMES, RAY_TRACING_SHADER_STAGE_WIRE_BITS,
    declared_staged_kernel_bindings_to_wire, encode_little_endian_f32_hex,
    encode_little_endian_u32_hex, ray_tracing_shader_groups_to_wire, ray_tracing_stages_to_wire,
    tlas_instances_to_wire,
};
use crate::python_node_context::kernels::{
    PythonAccelerationStructureHandle, PythonGraphicsKernel, PythonRayTracingKernel,
};
use crate::python_node_context::scene_of_triangle_meshes::build_scene_of_triangle_meshes_through_the_helper_process_exchange;
use crate::python_node_context::{
    PythonGeometryBuffer, create_geometry_buffer_through_the_helper_process_exchange,
};
use crate::python_node_scope::raised_while_a_frame_runs;

use super::PythonGpuContextFullAccess;
use super::graphics_kernel_arguments::{CREATE_GRAPHICS_KERNEL, GraphicsKernelArguments};

#[pymethods]
impl PythonGpuContextFullAccess {
    /// Build a graphics kernel from Slang source, or from pre-compiled SPIR-V.
    ///
    /// Constructed once in `setup()`, drawn per frame in `process()`. The
    /// engine compiles both stages and reflects them at construction, taking
    /// its binding names from them — those names are what `draw` resolves
    /// against. Re-creating an identical kernel is free of compilation.
    ///
    /// `color_attachment_formats` names one to four color formats, one per
    /// output of the fragment stage in location order; every `draw` names one
    /// color target of each.
    ///
    /// `vertex_input` names the vertex buffers a draw binds, one mapping per
    /// buffer in binding order — `{"stride": …, "attributes": [{"location": …,
    /// "format": …, "offset": …}], "input_rate": "vertex"}`. Without it a
    /// vertex stage fabricates its positions from `SV_VulkanVertexID`.
    ///
    /// `depth_test` is the compare op a fragment's depth must pass against
    /// the depth target, such as `"less"`; with it every `draw` names a
    /// `depth_target` acquired as `depth32_float` with `depth_attachment`
    /// usage. A fragment that passes writes its depth unless `depth_write` is
    /// false. Without `depth_test` the kernel draws with no depth target.
    ///
    /// `samplers` chooses, by binding name, how a `sampled_texture` binding
    /// filters: `{"albedo": {"filter": "linear", "mipmap": "linear",
    /// "address": "repeat", "anisotropy": 16}}`, each key optional. A binding
    /// it leaves out samples bilinearly from level 0, clamped to the edge.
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
        reason = "the pipeline state is keyword arguments mirroring the wire's own flat shape"
    )]
    fn create_graphics_kernel(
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
    ) -> PyResult<PythonGraphicsKernel> {
        raised_while_a_frame_runs(CallTooSlowForAFrame::CreatesAKernel, CREATE_GRAPHICS_KERNEL)?;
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
            let op = arguments.registration_op(python)?;
            let (kernel_id, reflected_binding_kinds) =
                exchange_client.registered_graphics_kernel(python, &op)?;
            return Ok(PythonGraphicsKernel {
                kernel_id,
                push_constant_size,
                reflected_binding_kinds,
                helper_process_exchange_client: Arc::clone(exchange_client),
            });
        }
        let _ = (python, arguments);
        Err(gpu_unreachable_from_a_helper_process_error())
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

    /// Build a ray-tracing kernel from Slang sources, or from pre-compiled
    /// SPIR-V.
    ///
    /// `stages` is one mapping per shader module — `{"stage": "ray_gen",
    /// "source": …}` — and `groups` says how the shader binding table is laid
    /// out over them, each group naming its modules by index into `stages`.
    /// Two modules can fill the same stage, which is why a group points at an
    /// index rather than a name.
    #[pyo3(signature = (
        stages,
        groups,
        max_recursion_depth = 1,
        push_constant_size = 0,
        bindings = None,
        label = "",
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the registration the wire carries"
    )]
    fn create_ray_tracing_kernel(
        &self,
        python: Python<'_>,
        stages: &Bound<'_, PyAny>,
        groups: &Bound<'_, PyAny>,
        max_recursion_depth: u32,
        push_constant_size: u32,
        bindings: Option<&Bound<'_, PyDict>>,
        label: &str,
    ) -> PyResult<PythonRayTracingKernel> {
        raised_while_a_frame_runs(
            CallTooSlowForAFrame::CreatesAKernel,
            "create_ray_tracing_kernel",
        )?;
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let wire_stages = ray_tracing_stages_to_wire(python, stages)?;
            let wire_groups = ray_tracing_shader_groups_to_wire(python, groups, wire_stages.len())?;
            let declared = declared_staged_kernel_bindings_to_wire(
                python,
                bindings,
                "ray-tracing binding kind",
                RAY_TRACING_BINDING_KIND_WIRE_NAMES,
                "ray-tracing stage",
                RAY_TRACING_SHADER_STAGE_WIRE_BITS,
            )?;
            let (kernel_id, reflected_binding_kinds) = exchange_client
                .register_ray_tracing_kernel(
                    python,
                    &HelperProcessRayTracingKernelRegistration {
                        label,
                        stages: &wire_stages,
                        groups: &wire_groups,
                        declared_bindings: &declared,
                        max_recursion_depth,
                        push_constant_size,
                    },
                )?;
            return Ok(PythonRayTracingKernel {
                kernel_id,
                push_constant_size,
                reflected_binding_kinds,
                helper_process_exchange_client: Arc::clone(exchange_client),
            });
        }
        let _ = (
            python,
            stages,
            groups,
            max_recursion_depth,
            push_constant_size,
            bindings,
            label,
        );
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Build a bottom-level acceleration structure over triangle geometry.
    ///
    /// `vertices` is `[x, y, z, x, y, z, …]` and `indices` is three per
    /// triangle. The returned handle is what `build_tlas` places in a scene.
    #[pyo3(signature = (vertices, indices, label = ""))]
    fn build_triangles_blas(
        &self,
        python: Python<'_>,
        vertices: Vec<f32>,
        indices: Vec<u32>,
        label: &str,
    ) -> PyResult<PythonAccelerationStructureHandle> {
        if !vertices.len().is_multiple_of(3) {
            return Err(PyValueError::new_err(format!(
                "{} vertex floats were supplied; a vertex is three of them, interleaved as \
                 [x, y, z, x, y, z, …]",
                vertices.len()
            )));
        }
        if !indices.len().is_multiple_of(3) {
            return Err(PyValueError::new_err(format!(
                "{} indices were supplied; a triangle is three of them",
                indices.len()
            )));
        }
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let acceleration_structure_id = exchange_client.register_acceleration_structure_blas(
                python,
                label,
                &encode_little_endian_f32_hex(&vertices),
                &encode_little_endian_u32_hex(&indices),
            )?;
            return Ok(PythonAccelerationStructureHandle {
                acceleration_structure_id,
                is_top_level: false,
                structure_label: label.to_string(),
                placed_held: Mutex::new(None),
                helper_process_exchange_client: Some(Arc::clone(exchange_client)),
            });
        }
        let _ = (python, vertices, indices, label);
        Err(gpu_unreachable_from_a_helper_process_error())
    }

    /// Build the top-level acceleration structure a trace binds, over
    /// already-built bottom-level ones.
    ///
    /// Each instance is a mapping naming its `blas` and, optionally, the
    /// row-major 3×4 `transform` that places it, its 8-bit `mask`, its 24-bit
    /// `custom_index`, its `sbt_record_offset` and its geometry `flags`.
    /// The structure keeps every bottom-level one it references alive.
    #[pyo3(signature = (instances, label = ""))]
    fn build_tlas(
        &self,
        python: Python<'_>,
        instances: &Bound<'_, PyAny>,
        label: &str,
    ) -> PyResult<PythonAccelerationStructureHandle> {
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            let wire_instances = tlas_instances_to_wire(python, instances)?;
            let acceleration_structure_id = exchange_client.register_acceleration_structure_tlas(
                python,
                label,
                &wire_instances,
            )?;
            return Ok(PythonAccelerationStructureHandle {
                acceleration_structure_id,
                is_top_level: true,
                structure_label: label.to_string(),
                placed_held: Mutex::new(None),
                helper_process_exchange_client: Some(Arc::clone(exchange_client)),
            });
        }
        let _ = (python, instances, label);
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}
