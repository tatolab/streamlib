// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graphics kernel's draw as the wire carries it: one draw pass of a pass
//! list.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use pyo3::types::PyList;

use crate::python_helper_process_pixel_exchange::{
    HelperProcessGraphicsDraw, HelperProcessGraphicsDrawIndices, HelperProcessIndexRanges,
    draw_pass_wire_entry,
};

use super::geometry_buffer::PythonGeometryBuffer;
use super::kernel_wire_encoding::{
    WireBindingsOf, encode_lowercase_hex, index_type_to_wire, require_declared_push_constant_size,
    supplied_kernel_bindings_to_wire, uniform_buffer_fills_to_wire,
};
use super::kernels::PythonGraphicsKernel;
use super::kernels::bound_surface_id;

/// The arguments of one draw, as `GraphicsKernel.draw` and `PassList.draw`
/// take them.
pub(super) struct GraphicsDrawCall<'call, 'py> {
    pub(super) bindings: &'call Bound<'py, PyDict>,
    pub(super) color_targets: &'call Bound<'py, PyAny>,
    pub(super) extent: (u32, u32),
    pub(super) vertex_count: Option<u32>,
    pub(super) instance_count: u32,
    pub(super) first_vertex: u32,
    pub(super) first_instance: u32,
    pub(super) push_constants: Option<&'call [u8]>,
    pub(super) vertex_buffers: Vec<PyRef<'py, PythonGeometryBuffer>>,
    pub(super) index_buffer: Option<PyRef<'py, PythonGeometryBuffer>>,
    pub(super) index_type: &'call str,
    pub(super) index_count: Option<u32>,
    pub(super) first_index: u32,
    pub(super) vertex_offset: i32,
    pub(super) index_ranges: Option<PyRef<'py, PythonGeometryBuffer>>,
    pub(super) range_count: Option<u32>,
    pub(super) first_range: u32,
    pub(super) depth_target: Option<&'call Bound<'py, PyAny>>,
    pub(super) keep: Option<&'call Bound<'py, PyAny>>,
    pub(super) color_target_mip_levels: Option<Vec<u32>>,
    pub(super) color_target_array_layers: Option<Vec<u32>>,
    pub(super) shading_rates: Option<&'call Bound<'py, PyAny>>,
}

/// The index type a draw's signature defaults to; a draw with no index buffer
/// refuses any other, since it would name indices it never reads.
const DEFAULT_INDEX_TYPE: &str = "uint32";

/// The bytes one range takes in a buffer of index ranges: its first index and
/// how many, each a `uint32`.
const INDEX_RANGE_BYTES: u64 = 8;

/// The index ranges `call` reads: those its buffer of them holds past
/// `first_range` unless it names how many.
fn index_ranges_read_by<'call>(
    call: &'call GraphicsDrawCall<'_, '_>,
) -> PyResult<Option<HelperProcessIndexRanges<'call>>> {
    let Some(index_ranges) = &call.index_ranges else {
        if call.range_count.is_some() || call.first_range != 0 {
            return Err(PyValueError::new_err(
                "range_count and first_range say which of `index_ranges` a draw reads, and this \
                 draw names no index_ranges",
            ));
        }
        return Ok(None);
    };
    let held = index_ranges.byte_size / INDEX_RANGE_BYTES;
    let range_count = match call.range_count {
        Some(range_count) => range_count,
        None => u32::try_from(held.saturating_sub(call.first_range.into())).map_err(|_| {
            PyValueError::new_err(format!(
                "index_ranges holds {held} ranges, more than one draw reads; pass `range_count`"
            ))
        })?,
    };
    Ok(Some(HelperProcessIndexRanges {
        index_ranges_surface_id: &index_ranges.surface_id,
        first_range: call.first_range,
        range_count,
    }))
}

impl PythonGraphicsKernel {
    /// One draw of this kernel as the wire carries it.
    ///
    /// Shared by a draw on its own and a draw inside a batch, so a mistake is
    /// refused identically either way, in the caller's own stack rather than a
    /// round trip later.
    pub(super) fn validated_wire_draw<'py>(
        &self,
        python: Python<'py>,
        call: &GraphicsDrawCall<'_, 'py>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let vertex_buffer_surface_ids: Vec<String> = call
            .vertex_buffers
            .iter()
            .map(|vertex_buffer| vertex_buffer.surface_id.clone())
            .collect();
        let (vertex_count, indices) = match &call.index_buffer {
            Some(index_buffer) => {
                if call.vertex_count.is_some() || call.first_vertex != 0 {
                    return Err(PyValueError::new_err(
                        "an indexed draw reads `index_count` indices from `first_index`, each \
                         offset by `vertex_offset`; `vertex_count` and `first_vertex` are for a \
                         draw with no index_buffer",
                    ));
                }
                let (index_type, index_size) = index_type_to_wire(call.index_type)?;
                let index_count = match call.index_count {
                    Some(index_count) => index_count,
                    None => indices_held_past(
                        index_buffer.byte_size / index_size,
                        call.first_index,
                        index_type,
                    )?,
                };
                (
                    0,
                    Some(HelperProcessGraphicsDrawIndices {
                        index_buffer_surface_id: &index_buffer.surface_id,
                        index_type,
                        index_count,
                        first_index: call.first_index,
                        vertex_offset: call.vertex_offset,
                        ranges: index_ranges_read_by(call)?,
                    }),
                )
            }
            None => {
                if call.index_count.is_some()
                    || call.first_index != 0
                    || call.vertex_offset != 0
                    || call.index_type != DEFAULT_INDEX_TYPE
                    || call.index_ranges.is_some()
                    || call.range_count.is_some()
                    || call.first_range != 0
                {
                    return Err(PyValueError::new_err(
                        "index_type, index_count, first_index, vertex_offset, index_ranges, \
                         range_count and first_range describe the indices of an indexed draw, and \
                         this draw names no index_buffer",
                    ));
                }
                let vertex_count = call.vertex_count.ok_or_else(|| {
                    PyValueError::new_err(
                        "a draw with no index_buffer reads `vertex_count` vertices; pass it",
                    )
                })?;
                (vertex_count, None)
            }
        };
        let push_constants = call.push_constants.unwrap_or_default();
        require_declared_push_constant_size(self.push_constant_size, push_constants)?;
        let mut color_target_surface_ids = Vec::new();
        for (index, target) in call.color_targets.try_iter()?.enumerate() {
            color_target_surface_ids.push(bound_surface_id(
                &format!("color target {index}"),
                &target?,
            )?);
        }
        let color_target_mip_levels = call.color_target_mip_levels.as_deref().unwrap_or_default();
        if !color_target_mip_levels.is_empty()
            && color_target_mip_levels.len() != color_target_surface_ids.len()
        {
            return Err(PyValueError::new_err(format!(
                "color_target_mip_levels names {} levels for {} color targets; it names one \
                 per target, in order",
                color_target_mip_levels.len(),
                color_target_surface_ids.len()
            )));
        }
        let color_target_array_layers = call
            .color_target_array_layers
            .as_deref()
            .unwrap_or_default();
        if !color_target_array_layers.is_empty()
            && color_target_array_layers.len() != color_target_surface_ids.len()
        {
            return Err(PyValueError::new_err(format!(
                "color_target_array_layers names {} faces for {} color targets; it names one \
                 per target, in order",
                color_target_array_layers.len(),
                color_target_surface_ids.len()
            )));
        }
        let depth_target_surface_id = call
            .depth_target
            .map(|target| bound_surface_id("depth target", target))
            .transpose()?;
        let kept_surface_ids = match call.keep {
            Some(keep) => kept_target_surface_ids(
                keep,
                &color_target_surface_ids,
                depth_target_surface_id.as_deref(),
            )?,
            None => Vec::new(),
        };
        let keep_color_targets: Vec<bool> = color_target_surface_ids
            .iter()
            .map(|surface_id| kept_surface_ids.contains(surface_id))
            .collect();
        let keep_depth_target = depth_target_surface_id
            .as_ref()
            .is_some_and(|surface_id| kept_surface_ids.contains(surface_id));
        let target_surface_ids = PyList::new(python, &color_target_surface_ids)?;
        let uniform_buffers =
            uniform_buffer_fills_to_wire(&self.reflected_binding_kinds, call.bindings)?;
        let wire_bindings = supplied_kernel_bindings_to_wire(
            python,
            &self.reflected_binding_kinds,
            call.bindings,
            WireBindingsOf::GraphicsDraw,
        )?;
        for declared in &self.reflected_binding_kinds {
            if !call.bindings.contains(&declared.name)? {
                return Err(PyValueError::new_err(format!(
                    "the shaders declare binding `{}`, and it was not supplied to this draw; \
                     bindings do not persist between draws, so pass it in `bindings`",
                    declared.name
                )));
            }
        }
        let entry = draw_pass_wire_entry(
            python,
            &HelperProcessGraphicsDraw {
                kernel_id: &self.kernel_id,
                bindings: &wire_bindings,
                color_target_surface_ids: &target_surface_ids,
                keep_color_targets: &keep_color_targets,
                color_target_mip_levels,
                color_target_array_layers,
                depth_target_surface_id: depth_target_surface_id.as_deref(),
                keep_depth_target,
                push_constants_hex: &encode_lowercase_hex(push_constants),
                uniform_buffers: &uniform_buffers,
                vertex_count,
                instance_count: call.instance_count,
                first_vertex: call.first_vertex,
                first_instance: call.first_instance,
                extent_width: call.extent.0,
                extent_height: call.extent.1,
                vertex_buffer_surface_ids: &vertex_buffer_surface_ids,
                indices,
            },
        )?;
        if let Some(shading_rates) = call.shading_rates {
            let rates = PyDict::new(python);
            rates.set_item(
                "resource",
                bound_surface_id("shading rates", shading_rates)?,
            )?;
            entry.set_item("shading_rates", rates)?;
        }
        Ok(entry)
    }
}

/// The surface ids `keep` names, each one of this draw's color targets or its
/// depth target: a kept surface the draw does not render into would keep
/// nothing, which is a mistake to name rather than ignore.
fn kept_target_surface_ids(
    keep: &Bound<'_, PyAny>,
    color_target_surface_ids: &[String],
    depth_target_surface_id: Option<&str>,
) -> PyResult<Vec<String>> {
    // A string is iterable too, and would be read one character at a time.
    if keep.is_instance_of::<pyo3::types::PyString>() {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "keep is a list of targets, such as `keep=[color_target]`, not one surface id",
        ));
    }
    let mut kept = Vec::new();
    for (index, target) in keep.try_iter()?.enumerate() {
        let surface_id = bound_surface_id(&format!("kept target {index}"), &target?)?;
        let one_of_the_targets = color_target_surface_ids.contains(&surface_id)
            || depth_target_surface_id == Some(surface_id.as_str());
        if !one_of_the_targets {
            return Err(PyValueError::new_err(format!(
                "keep names {surface_id:?}, which is neither a color target nor the depth \
                 target of this draw; keep lists the targets whose pixels the draw draws over"
            )));
        }
        kept.push(surface_id);
    }
    Ok(kept)
}

/// How many indices an indexed draw reads when it names no `index_count`:
/// every one the buffer holds from `first_index` on.
fn indices_held_past(indices_held: u64, first_index: u32, index_type: &str) -> PyResult<u32> {
    let remaining = indices_held
        .checked_sub(u64::from(first_index))
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "first_index {first_index} is past the {indices_held} {index_type} indices the \
                 index buffer holds"
            ))
        })?;
    u32::try_from(remaining).map_err(|_| {
        PyValueError::new_err(format!(
            "the index buffer holds {remaining} indices past first_index, more than one draw \
             reads; pass index_count"
        ))
    })
}
