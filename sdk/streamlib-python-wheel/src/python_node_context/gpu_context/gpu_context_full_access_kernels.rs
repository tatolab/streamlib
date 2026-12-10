// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The graphics and ray-tracing kernels and the acceleration structures
//! `GpuContextFullAccess` creates.

use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib_scope::CallTooSlowForAFrame;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGraphicsKernelRegistration, HelperProcessRayTracingKernelRegistration,
    graphics_kernel_registration_op,
};
use crate::python_node_context::gpu_unreachable_from_a_helper_process_error;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_node_context::kernel_wire_encoding::{
    GRAPHICS_BINDING_KIND_WIRE_NAMES, GRAPHICS_SHADER_STAGE_WIRE_BITS,
    GraphicsPipelineStateArguments, RAY_TRACING_BINDING_KIND_WIRE_NAMES,
    RAY_TRACING_SHADER_STAGE_WIRE_BITS, declared_staged_kernel_bindings_to_wire,
    encode_little_endian_f32_hex, encode_little_endian_u32_hex, encode_lowercase_hex,
    graphics_pipeline_state_to_wire, kernel_samplers_to_wire, ray_tracing_shader_groups_to_wire,
    ray_tracing_stages_to_wire, tlas_instances_to_wire,
};
use crate::python_node_context::kernels::{
    PythonAccelerationStructureHandle, PythonGraphicsKernel, PythonRayTracingKernel,
};
use crate::python_node_context::{
    PythonGeometryBuffer, create_geometry_buffer_through_the_helper_process_exchange,
};
use crate::python_node_scope::raised_while_a_frame_runs;

use super::PythonGpuContextFullAccess;

#[pymethods]
impl PythonGpuContextFullAccess {
    /// Build a graphics kernel from Slang source, or from pre-compiled SPIR-V.
    ///
    /// Constructed once in `setup()`, drawn per frame in `process()`. The
    /// engine compiles both stages and reflects them at construction, taking
    /// its binding names from them — those names are what `draw` resolves
    /// against. Re-creating an identical kernel is free of compilation.
    ///
    /// `color_attachment_formats` names one to four colour formats, one per
    /// output of the fragment stage in location order; every `draw` names one
    /// colour target of each.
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
        raised_while_a_frame_runs(
            CallTooSlowForAFrame::CreatesAKernel,
            "create_graphics_kernel",
        )?;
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
        #[cfg(any(target_os = "linux", target_os = "macos"))]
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
    /// `usage` is some of `"vertex"` and `"index"`: a draw binds the buffer in
    /// those roles and is refused in any other. Allowed while a frame runs; it
    /// lives as long as the returned object does, and `write` fills it again.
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
        #[cfg(any(target_os = "linux", target_os = "macos"))]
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
        #[cfg(any(target_os = "linux", target_os = "macos"))]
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
        #[cfg(any(target_os = "linux", target_os = "macos"))]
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
                helper_process_exchange_client: Some(Arc::clone(exchange_client)),
            });
        }
        let _ = (python, instances, label);
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// The arguments `create_graphics_kernel` and `request_graphics_kernel` both
/// take, as Python passed them.
pub(crate) struct GraphicsKernelArguments<'a, 'py> {
    pub(crate) color_attachment_formats: Vec<String>,
    pub(crate) vertex_source: Option<&'a str>,
    pub(crate) vertex_spirv: Option<&'a [u8]>,
    pub(crate) vertex_entry_point: &'a str,
    pub(crate) fragment_source: Option<&'a str>,
    pub(crate) fragment_spirv: Option<&'a [u8]>,
    pub(crate) fragment_entry_point: &'a str,
    pub(crate) push_constant_size: u32,
    pub(crate) bindings: Option<&'a Bound<'py, PyDict>>,
    pub(crate) label: &'a str,
    pub(crate) topology: &'a str,
    pub(crate) polygon_mode: &'a str,
    pub(crate) cull_mode: &'a str,
    pub(crate) front_face: &'a str,
    pub(crate) line_width: f32,
    pub(crate) color_write_channels: &'a str,
    pub(crate) color_blend: Option<&'a Bound<'py, PyDict>>,
    pub(crate) dynamic_state: &'a str,
    pub(crate) vertex_input: Option<&'a Bound<'py, PyAny>>,
    pub(crate) depth_test: Option<&'a str>,
    pub(crate) depth_write: Option<bool>,
    pub(crate) samplers: Option<&'a Bound<'py, PyDict>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl<'py> GraphicsKernelArguments<'_, 'py> {
    /// The `register_graphics_kernel` op these arguments make, refused here for
    /// a binding, sampler or pipeline state the wire cannot carry.
    pub(crate) fn registration_op(&self, python: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let declared = declared_staged_kernel_bindings_to_wire(
            python,
            self.bindings,
            "graphics binding kind",
            GRAPHICS_BINDING_KIND_WIRE_NAMES,
            "graphics stage",
            GRAPHICS_SHADER_STAGE_WIRE_BITS,
        )?;
        let wire_samplers = kernel_samplers_to_wire(python, self.samplers)?;
        let pipeline_state = graphics_pipeline_state_to_wire(
            python,
            &GraphicsPipelineStateArguments {
                color_attachment_formats: &self.color_attachment_formats,
                topology: self.topology,
                polygon_mode: self.polygon_mode,
                cull_mode: self.cull_mode,
                front_face: self.front_face,
                line_width: self.line_width,
                color_write_channels: self.color_write_channels,
                color_blend: self.color_blend,
                dynamic_state: self.dynamic_state,
                vertex_input: self.vertex_input,
                depth_test: self.depth_test,
                depth_write: self.depth_write,
            },
        )?;
        // Neither and both are refused engine-side, in the one place the rule
        // is written; forwarding both fields keeps the wheel from becoming a
        // second spelling of it that can drift.
        let vertex_spirv_hex = self
            .vertex_spirv
            .map(encode_lowercase_hex)
            .unwrap_or_default();
        let fragment_spirv_hex = self
            .fragment_spirv
            .map(encode_lowercase_hex)
            .unwrap_or_default();
        graphics_kernel_registration_op(
            python,
            &HelperProcessGraphicsKernelRegistration {
                label: self.label,
                vertex_source: self.vertex_source.unwrap_or_default(),
                vertex_spirv_hex: &vertex_spirv_hex,
                vertex_entry_point: self.vertex_entry_point,
                fragment_source: self.fragment_source.unwrap_or_default(),
                fragment_spirv_hex: &fragment_spirv_hex,
                fragment_entry_point: self.fragment_entry_point,
                push_constant_size: self.push_constant_size,
                declared_bindings: &declared,
                samplers: &wire_samplers,
                pipeline_state: &pipeline_state,
            },
        )
    }
}
