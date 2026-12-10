// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The arguments both GPU capabilities build a graphics kernel from, and the registration they
//! make: `create_graphics_kernel` builds it at once, `request_graphics_kernel` off the frame.

use pyo3::prelude::*;
use pyo3::types::PyDict;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGraphicsKernelRegistration, graphics_kernel_registration_op,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_node_context::kernel_wire_encoding::{
    GRAPHICS_BINDING_KIND_WIRE_NAMES, GRAPHICS_SHADER_STAGE_WIRE_BITS,
    GraphicsPipelineStateArguments, declared_staged_kernel_bindings_to_wire, encode_lowercase_hex,
    graphics_pipeline_state_to_wire, kernel_samplers_to_wire,
};

/// The name of the call that builds a graphics kernel at once, refused in a frame.
pub(crate) const CREATE_GRAPHICS_KERNEL: &str = "create_graphics_kernel";

/// The arguments `create_graphics_kernel` and `request_graphics_kernel` both
/// take, as Python passed them.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    expect(
        dead_code,
        reason = "only the Linux and macOS builds read the arguments"
    )
)]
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
