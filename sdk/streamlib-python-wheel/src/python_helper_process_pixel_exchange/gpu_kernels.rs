// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;
use pyo3::types::PyDict;
use pyo3::types::PyList;

use super::{
    EngineThreadRunningABatch, HelperProcessGpuExchangeClient,
    escalate_round_trip_answered_whenever_the_parent_gets_to_it, escalate_round_trip_to_parent,
    hand_a_release_handle_to_the_release_worker, pooled_frame_an_acquire_answered, response_field,
};
use crate::python_helper_scheduling_loop::{AFrameAnswered, note_the_answer_to_a_frame};
use crate::python_node_context::{
    Exchanged, PassListTimesTheParentReplied, PythonPassListGpuTimes, ReflectedKernelBinding,
    SubmissionSplit, fixed_extent_rule_wire_entry, gpu_times_of_completed_batches_in,
    is_the_stand_in_of_a_pass_list_texture, raised_for_a_dropped_batch,
};

/// The binding shape a `register_*_kernel` response carries, in slot order.
///
/// All three register ops answer with the same array — a dispatch resolves by
/// name and only the shaders know which kind each name is — so all three read
/// it here.
fn reflected_kernel_bindings_in(
    response: &Bound<'_, PyAny>,
) -> PyResult<Vec<ReflectedKernelBinding>> {
    let mut reflected = Vec::new();
    for entry in response_field(response, "bindings")?.try_iter()? {
        let entry = entry?;
        reflected.push(ReflectedKernelBinding {
            name: entry.get_item("name")?.extract()?,
            kind: entry.get_item("kind")?.extract()?,
        });
    }
    Ok(reflected)
}

/// Everything a `register_graphics_kernel` carries beyond the op name.
///
/// A struct rather than seven adjacent `&str` arguments: swapping two shader
/// blobs or two entry points compiles clean and lands as a stage that will not
/// link, one round trip away from the call that got it wrong.
pub(crate) struct HelperProcessGraphicsKernelRegistration<'a, 'py> {
    pub(crate) label: &'a str,
    pub(crate) vertex_source: &'a str,
    pub(crate) vertex_spirv_hex: &'a str,
    pub(crate) vertex_entry_point: &'a str,
    pub(crate) fragment_source: &'a str,
    pub(crate) fragment_spirv_hex: &'a str,
    pub(crate) fragment_entry_point: &'a str,
    pub(crate) push_constant_size: u32,
    pub(crate) declared_bindings: &'a Bound<'py, PyList>,
    /// The sampler each named sampled-texture binding reads through.
    pub(crate) samplers: &'a Bound<'py, PyList>,
    pub(crate) pipeline_state: &'a Bound<'py, PyDict>,
}

/// The most times one graphics kernel is drawn in one pass list: a draw binds
/// through a descriptor set of its own.
pub(crate) const DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH: u32 = 16;

/// The batches drawing one graphics kernel that can be on the GPU at once
/// before another waits for one of them to finish.
const BATCHES_OF_ONE_GRAPHICS_KERNEL_IN_FLIGHT: u32 = 2;

/// The descriptor sets a helper registers each graphics kernel with: one for
/// every draw of each batch in flight.
pub(crate) const DESCRIPTOR_SETS_OF_ONE_GRAPHICS_KERNEL: u32 =
    DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH * BATCHES_OF_ONE_GRAPHICS_KERNEL_IN_FLIGHT;

/// One graphics draw as the wire carries it.
///
/// A struct rather than six adjacent `u32` arguments: an extent transposed with
/// an instance count compiles clean and renders the wrong thing.
pub(crate) struct HelperProcessGraphicsDraw<'a, 'py> {
    pub(crate) kernel_id: &'a str,
    pub(crate) bindings: &'a Bound<'py, PyList>,
    pub(crate) color_target_surface_ids: &'a Bound<'py, PyList>,
    /// One per color target, in order: whether the draw keeps the pixels the
    /// target holds rather than clearing it.
    pub(crate) keep_color_targets: &'a [bool],
    /// One per color target, in order: the mip level the draw renders into.
    /// Empty when every target is drawn at level 0.
    pub(crate) color_target_mip_levels: &'a [u32],
    /// One per color target, in order: the array layer the draw renders
    /// into, a cube's face. Empty when every target is drawn at layer 0.
    pub(crate) color_target_array_layers: &'a [u32],
    /// The depth target a depth-tested kernel draws against; `None` for a
    /// kernel with no depth attachment.
    pub(crate) depth_target_surface_id: Option<&'a str>,
    /// Whether the draw keeps the depth its depth target holds.
    pub(crate) keep_depth_target: bool,
    pub(crate) push_constants_hex: &'a str,
    /// The bytes of each uniform buffer the shaders declare.
    pub(crate) uniform_buffers: &'a [HelperProcessUniformBufferFill],
    pub(crate) vertex_count: u32,
    pub(crate) instance_count: u32,
    pub(crate) first_vertex: u32,
    pub(crate) first_instance: u32,
    pub(crate) extent_width: u32,
    pub(crate) extent_height: u32,
    /// The geometry buffer each vertex input binding pulls from, by binding
    /// index.
    pub(crate) vertex_buffer_surface_ids: &'a [String],
    /// What an indexed draw reads its indices from; `None` for a draw driven
    /// by `vertex_count`.
    pub(crate) indices: Option<HelperProcessGraphicsDrawIndices<'a>>,
}

/// What one uniform buffer of a draw is filled with: its name, as the shaders
/// name it, and its bytes as lowercase hex, laid out as the shaders lay it out.
pub(crate) struct HelperProcessUniformBufferFill {
    pub(crate) name: String,
    pub(crate) bytes_hex: String,
}

/// The index buffer of an indexed draw and the range of it the draw reads.
pub(crate) struct HelperProcessGraphicsDrawIndices<'a> {
    pub(crate) index_buffer_surface_id: &'a str,
    pub(crate) index_type: &'static str,
    pub(crate) index_count: u32,
    pub(crate) first_index: u32,
    pub(crate) vertex_offset: i32,
    pub(crate) ranges: Option<HelperProcessIndexRanges<'a>>,
}

/// The ranges of its indices a draw reads: `range_count` from `first_range`
/// of those the buffer holds.
pub(crate) struct HelperProcessIndexRanges<'a> {
    pub(crate) index_ranges_surface_id: &'a str,
    pub(crate) first_range: u32,
    pub(crate) range_count: u32,
}

/// Everything a `register_ray_tracing_kernel` carries beyond the op name.
pub(crate) struct HelperProcessRayTracingKernelRegistration<'a, 'py> {
    pub(crate) label: &'a str,
    pub(crate) stages: &'a Bound<'py, PyList>,
    pub(crate) groups: &'a Bound<'py, PyList>,
    pub(crate) declared_bindings: &'a Bound<'py, PyList>,
    pub(crate) max_recursion_depth: u32,
    pub(crate) push_constant_size: u32,
}

/// One dispatch pass of a `declare_frame_program` op, as the wire carries
/// it, each binding naming its surface by id until the list's resources are
/// numbered; `name` is the name it reports its GPU time under.
pub(crate) fn dispatch_pass_wire_entry<'py>(
    python: Python<'py>,
    kernel_id: &str,
    bindings: &Bound<'_, PyAny>,
    push_constants_hex: &str,
    group_count: (u32, u32, u32),
    name: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let entry = PyDict::new(python);
    entry.set_item("kind", "dispatch")?;
    if let Some(name) = name {
        entry.set_item("name", name)?;
    }
    entry.set_item("kernel_id", kernel_id)?;
    entry.set_item("bindings", bindings)?;
    entry.set_item("push_constants_hex", push_constants_hex)?;
    entry.set_item("group_count_x", group_count.0)?;
    entry.set_item("group_count_y", group_count.1)?;
    entry.set_item("group_count_z", group_count.2)?;
    Ok(entry)
}

/// One copy pass of a `declare_frame_program` op, its two sides named by
/// surface id until the list's resources are numbered.
pub(crate) fn copy_pass_wire_entry<'py>(
    python: Python<'py>,
    source_surface_id: &str,
    destination_surface_id: &str,
    name: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let entry = PyDict::new(python);
    entry.set_item("kind", "copy")?;
    if let Some(name) = name {
        entry.set_item("name", name)?;
    }
    entry.set_item("source", source_surface_id)?;
    entry.set_item("destination", destination_surface_id)?;
    Ok(entry)
}

/// One mip-chain fill pass of a `declare_frame_program` op, its texture named
/// by surface id until the list's resources are numbered.
pub(crate) fn mip_chain_fill_pass_wire_entry<'py>(
    python: Python<'py>,
    surface_id: &str,
    name: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let entry = PyDict::new(python);
    entry.set_item("kind", "fill_mip_chain")?;
    if let Some(name) = name {
        entry.set_item("name", name)?;
    }
    entry.set_item("resource", surface_id)?;
    Ok(entry)
}

/// The fields of a pass entry that name a surface until the list's resources
/// are numbered: the pass's own, and those of each binding, target and
/// geometry buffer it names.
const PASS_FIELDS_NAMING_A_RESOURCE: [&str; 5] =
    ["resource", "source", "destination", "scene", "corners"];

/// The fields of a pass holding a list of entries that each may name a
/// resource: its bindings, color targets and vertex buffers.
const PASS_FIELDS_HOLDING_ENTRIES: [&str; 3] = ["bindings", "color_targets", "vertex_buffers"];
/// The fields of a pass holding one entry that may name a resource: its
/// depth target, shading rates, index buffer and index ranges.
const PASS_FIELDS_HOLDING_ONE_ENTRY: [&str; 4] = [
    "depth_target",
    "shading_rates",
    "index_buffer",
    "index_ranges",
];

/// A copy of `pass` with each of its entries that may name a resource, the
/// pass itself and each of its bindings, targets and geometry buffers,
/// copied too and handed to `visit` in that order.
fn a_pass_copied_visiting_each_entry<'py>(
    python: Python<'py>,
    pass: &Bound<'py, PyDict>,
    visit: &mut impl FnMut(&Bound<'py, PyDict>) -> PyResult<()>,
) -> PyResult<Bound<'py, PyDict>> {
    let pass = pass.copy()?;
    visit(&pass)?;
    for field in PASS_FIELDS_HOLDING_ENTRIES {
        if let Some(entries) = pass.get_item(field)? {
            let copied = PyList::empty(python);
            for entry in entries.try_iter()? {
                let entry = entry?.cast_into::<PyDict>()?.copy()?;
                visit(&entry)?;
                copied.append(entry)?;
            }
            pass.set_item(field, copied)?;
        }
    }
    for field in PASS_FIELDS_HOLDING_ONE_ENTRY {
        if let Some(entry) = pass.get_item(field)? {
            let entry = entry.cast_into::<PyDict>()?.copy()?;
            visit(&entry)?;
            pass.set_item(field, entry)?;
        }
    }
    Ok(pass)
}

/// Hand `visit` each entry of `pass` that may name a resource, the pass
/// itself and each of its bindings, targets and geometry buffers, in that
/// order, copying nothing.
fn visit_each_entry_of_a_pass<'py>(
    pass: &Bound<'py, PyDict>,
    visit: &mut impl FnMut(&Bound<'py, PyDict>) -> PyResult<()>,
) -> PyResult<()> {
    visit(pass)?;
    for field in PASS_FIELDS_HOLDING_ENTRIES {
        if let Some(entries) = pass.get_item(field)? {
            for entry in entries.try_iter()? {
                visit(&entry?.cast_into::<PyDict>()?)?;
            }
        }
    }
    for field in PASS_FIELDS_HOLDING_ONE_ENTRY {
        if let Some(entry) = pass.get_item(field)? {
            visit(&entry.cast_into::<PyDict>()?)?;
        }
    }
    Ok(())
}

/// Note in `named` every surface id or stand-in a field of `pass` names, its
/// own and each of its bindings', targets' and geometry buffers'.
fn note_each_resource_a_pass_names(
    pass: &Bound<'_, PyDict>,
    named: &mut std::collections::HashSet<String>,
) -> PyResult<()> {
    visit_each_entry_of_a_pass(pass, &mut |entry| {
        for field in PASS_FIELDS_NAMING_A_RESOURCE {
            if let Some(surface_id) = entry
                .get_item(field)?
                .and_then(|resource| resource.extract::<String>().ok())
            {
                named.insert(surface_id);
            }
        }
        Ok(())
    })
}

/// In what order a list's resources are numbered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResourcesNumbered {
    /// Every resource in the order a pass first names it.
    AsFirstNamed,
    /// First each texture the engine holds that a pass names, in the order
    /// declared, so the engine holds them in that order, then every other in
    /// the order a pass first names it.
    HeldByTheEngineFirst,
}

/// `passes`, each surface they name by id replaced by its place in the
/// resources it answers, every surface named once, in the order `numbered`
/// says, then each of `also_named` no pass names; refused for the stand-in
/// of a texture `held_by_the_engine` does not hold, which another pass list
/// declared.
pub(crate) fn passes_with_their_resources_numbered<'py>(
    python: Python<'py>,
    passes: &[Bound<'py, PyDict>],
    held_by_the_engine: &[(String, Bound<'py, PyDict>)],
    also_named: &[String],
    numbered_as: ResourcesNumbered,
) -> PyResult<PassesWithTheirResourcesNumbered<'py>> {
    let mut surface_ids: Vec<String> = Vec::new();
    if numbered_as == ResourcesNumbered::HeldByTheEngineFirst {
        let mut named_by_a_pass = std::collections::HashSet::new();
        for pass in passes {
            note_each_resource_a_pass_names(pass, &mut named_by_a_pass)?;
        }
        surface_ids.extend(
            held_by_the_engine
                .iter()
                .map(|(stand_in, _)| stand_in)
                .filter(|stand_in| named_by_a_pass.contains(*stand_in))
                .cloned(),
        );
    }
    let mut number = |entry: &Bound<'py, PyDict>| -> PyResult<()> {
        for field in PASS_FIELDS_NAMING_A_RESOURCE {
            let Some(named) = entry.get_item(field)? else {
                continue;
            };
            let Ok(surface_id) = named.extract::<String>() else {
                continue;
            };
            let index = match surface_ids.iter().position(|known| *known == surface_id) {
                Some(index) => index,
                None => {
                    surface_ids.push(surface_id);
                    surface_ids.len() - 1
                }
            };
            entry.set_item(field, index)?;
        }
        Ok(())
    };
    let numbered = PyList::empty(python);
    for pass in passes {
        numbered.append(a_pass_copied_visiting_each_entry(
            python,
            pass,
            &mut number,
        )?)?;
    }
    for named in also_named {
        if !surface_ids.contains(named) {
            surface_ids.push(named.clone());
        }
    }
    let resources = PyList::empty(python);
    for surface_id in &surface_ids {
        match held_by_the_engine
            .iter()
            .find(|(stand_in, _)| stand_in == surface_id)
        {
            Some((_, resource)) => resources.append(resource)?,
            None if is_the_stand_in_of_a_pass_list_texture(surface_id) => {
                return Err(pyo3::exceptions::PyRuntimeError::new_err(
                    "a texture another pass list declared is bound in this one; a list binds \
                     only the transients, histories and exports it declares itself",
                ));
            }
            None => {
                let resource = PyDict::new(python);
                resource.set_item("surface_id", surface_id)?;
                resources.append(resource)?;
            }
        }
    }
    Ok(PassesWithTheirResourcesNumbered {
        resources,
        passes: numbered,
        named_by: surface_ids,
    })
}

/// A list's passes with every resource they name numbered, and its resources
/// in that order.
pub(crate) struct PassesWithTheirResourcesNumbered<'py> {
    pub(crate) resources: Bound<'py, PyList>,
    pub(crate) passes: Bound<'py, PyList>,
    /// The surface id, or the stand-in of a texture the engine holds, each
    /// resource was named by, in the order they are numbered.
    pub(crate) named_by: Vec<String>,
}

/// The frame a pass list published for a texture it exports, by the stand-in
/// the list named the export by, as the reply states it.
pub(crate) struct FrameAPassListExported<'py> {
    pub(crate) stand_in: String,
    pub(crate) reply: Bound<'py, PyAny>,
}

/// Each frame `run_response` says the list published for a texture it
/// exports, by the stand-in of the resource it names in `named_by`.
fn frames_a_pass_list_exported<'py>(
    run_response: &Bound<'py, PyAny>,
    named_by: &[String],
) -> PyResult<Vec<FrameAPassListExported<'py>>> {
    let Ok(exported_frames) = run_response.get_item("exported_frames") else {
        return Ok(Vec::new());
    };
    if exported_frames.is_none() {
        return Ok(Vec::new());
    }
    let mut exported = Vec::new();
    for frame in exported_frames.try_iter()? {
        let frame = frame?;
        let resource: usize = frame.get_item("resource")?.extract()?;
        let stand_in = named_by.get(resource).cloned().ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err(format!(
                "the parent's reply names an exported frame for resource {resource}, and the \
                 list named {} resources",
                named_by.len()
            ))
        })?;
        exported.push(FrameAPassListExported {
            stand_in,
            reply: frame,
        });
    }
    Ok(exported)
}

/// One target of a draw pass as the wire carries it, its texture named by
/// surface id until the list's resources are numbered: kept, or cleared to
/// its kernel's own clear value.
fn target_wire_entry<'py>(
    python: Python<'py>,
    surface_id: &str,
    mip_level: u32,
    array_layer: u32,
    kept: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let target = PyDict::new(python);
    target.set_item("resource", surface_id)?;
    target.set_item("mip_level", mip_level)?;
    target.set_item("array_layer", array_layer)?;
    target.set_item("load", if kept { "load" } else { "clear" })?;
    target.set_item("store", "store")?;
    Ok(target)
}

/// One draw pass of a `declare_frame_program` op, as the wire carries it,
/// each surface named by id until the list's resources are numbered.
pub(crate) fn draw_pass_wire_entry<'py>(
    python: Python<'py>,
    draw: &HelperProcessGraphicsDraw<'_, 'py>,
) -> PyResult<Bound<'py, PyDict>> {
    let draw_call = PyDict::new(python);
    draw_call.set_item("vertex_count", draw.vertex_count)?;
    draw_call.set_item("instance_count", draw.instance_count)?;
    draw_call.set_item("first_vertex", draw.first_vertex)?;
    draw_call.set_item("first_instance", draw.first_instance)?;
    // Every field is present because the wire shape is regular; the host
    // reads the ones the draw's kind uses.
    let index_buffer = match &draw.indices {
        Some(indices) => {
            draw_call.set_item("kind", "draw_indexed")?;
            draw_call.set_item("first_index", indices.first_index)?;
            draw_call.set_item("index_count", indices.index_count)?;
            draw_call.set_item("vertex_offset", indices.vertex_offset)?;
            let index_buffer = PyDict::new(python);
            index_buffer.set_item("resource", indices.index_buffer_surface_id)?;
            index_buffer.set_item("offset", "0")?;
            index_buffer.set_item("index_type", indices.index_type)?;
            Some(index_buffer)
        }
        None => {
            draw_call.set_item("kind", "draw")?;
            draw_call.set_item("first_index", 0u32)?;
            draw_call.set_item("index_count", 0u32)?;
            draw_call.set_item("vertex_offset", 0i32)?;
            None
        }
    };
    let ranges = draw.indices.as_ref().and_then(|read| read.ranges.as_ref());
    draw_call.set_item("first_range", ranges.map_or(0, |read| read.first_range))?;
    draw_call.set_item("range_count", ranges.map_or(0, |read| read.range_count))?;
    let vertex_buffers = PyList::empty(python);
    for (binding, surface_id) in draw.vertex_buffer_surface_ids.iter().enumerate() {
        let vertex_buffer = PyDict::new(python);
        vertex_buffer.set_item("binding", binding)?;
        vertex_buffer.set_item("offset", "0")?;
        vertex_buffer.set_item("resource", surface_id)?;
        vertex_buffers.append(vertex_buffer)?;
    }
    let color_targets = PyList::empty(python);
    for (index, surface_id) in draw.color_target_surface_ids.iter().enumerate() {
        let surface_id: String = surface_id.extract()?;
        color_targets.append(target_wire_entry(
            python,
            &surface_id,
            draw.color_target_mip_levels
                .get(index)
                .copied()
                .unwrap_or(0),
            draw.color_target_array_layers
                .get(index)
                .copied()
                .unwrap_or(0),
            draw.keep_color_targets.get(index).copied().unwrap_or(false),
        )?)?;
    }

    let entry = PyDict::new(python);
    entry.set_item("kind", "draw")?;
    entry.set_item("kernel_id", draw.kernel_id)?;
    entry.set_item("bindings", draw.bindings)?;
    entry.set_item("color_targets", color_targets)?;
    if let Some(depth_target_surface_id) = draw.depth_target_surface_id {
        entry.set_item(
            "depth_target",
            target_wire_entry(
                python,
                depth_target_surface_id,
                0,
                0,
                draw.keep_depth_target,
            )?,
        )?;
    }
    entry.set_item("draw", &draw_call)?;
    entry.set_item(
        "render_area",
        fixed_extent_rule_wire_entry(python, draw.extent_width, draw.extent_height)?,
    )?;
    entry.set_item("push_constants_hex", draw.push_constants_hex)?;
    if !draw.uniform_buffers.is_empty() {
        let uniform_buffers = PyList::empty(python);
        for fill in draw.uniform_buffers {
            let uniform_buffer = PyDict::new(python);
            uniform_buffer.set_item("name", &fill.name)?;
            uniform_buffer.set_item("bytes_hex", &fill.bytes_hex)?;
            uniform_buffers.append(uniform_buffer)?;
        }
        entry.set_item("uniform_buffers", uniform_buffers)?;
    }
    entry.set_item("vertex_buffers", vertex_buffers)?;
    if let Some(index_buffer) = index_buffer {
        entry.set_item("index_buffer", index_buffer)?;
    }
    if let Some(ranges) = ranges {
        let index_ranges = PyDict::new(python);
        index_ranges.set_item("resource", ranges.index_ranges_surface_id)?;
        entry.set_item("index_ranges", index_ranges)?;
    }
    // `viewport` / `scissor` are omitted: the host fills them with the
    // render area, which is the whole target this op ever draws into.
    Ok(entry)
}

/// The most GPU times of lone passes, each a draw, a dispatch, a copy or a
/// mip-chain fill run as a list of its own, kept for the next `pass_list()` to
/// hand on: a node that never records a pass list never takes them, so the
/// oldest are let go of.
pub(crate) const MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_LIST: usize = 8;

impl HelperProcessGpuExchangeClient {
    /// Build a compute kernel in the parent and take back its id plus the
    /// binding shape reflection found.
    ///
    /// The shape comes back because dispatch resolves by name and only the
    /// shader knows which kind each name is — without it this side would have
    /// to guess a kind for every binding it supplies.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the registration the wire carries"
    )]
    pub(crate) fn register_compute_kernel(
        &self,
        python: Python<'_>,
        source: &str,
        spv_hex: &str,
        entry_point: &str,
        push_constant_size: u32,
        declared_bindings: &Bound<'_, PyAny>,
        samplers: &Bound<'_, PyList>,
    ) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
        let op = PyDict::new(python);
        op.set_item("op", "register_compute_kernel")?;
        op.set_item("source", source)?;
        op.set_item("stage", "compute")?;
        op.set_item("entry_point", entry_point)?;
        op.set_item("spv_hex", spv_hex)?;
        op.set_item("push_constant_size", push_constant_size)?;
        op.set_item("bindings", declared_bindings)?;
        op.set_item("samplers", samplers)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let kernel_id: String = response_field(&response, "handle_id")?.extract()?;
        match reflected_kernel_bindings_in(&response) {
            Ok(bindings) => Ok((kernel_id, bindings)),
            Err(unreadable) => {
                // The parent holds the registration whether or not its answer
                // reads, and no kernel object will ever release it.
                self.release_compute_kernel(python, &kernel_id);
                Err(unreadable)
            }
        }
    }

    /// Build a graphics kernel in the parent from `op`, a registration as
    /// [`graphics_kernel_registration_op`] writes it, and take back its id plus
    /// the binding shape reflection found across both stages, waiting at most
    /// the bridge's bound on any escalate.
    pub(crate) fn registered_graphics_kernel(
        &self,
        python: Python<'_>,
        op: &Bound<'_, PyDict>,
    ) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
        graphics_kernel_registered_in(escalate_round_trip_to_parent(
            python,
            &self.escalate_request_to_parent,
            op,
        )?)
    }

    /// [`Self::registered_graphics_kernel`] for a build asked off the frame,
    /// waited on until the parent answers it however long that takes: the
    /// parent builds one helper's kernels one at a time, so a build asked
    /// with many others waits out every build ahead of it, and a deadline
    /// counted from the ask would give up on one the parent is still to get
    /// to. The waiting thread is the build's own; a channel that closes still
    /// ends the wait.
    pub(crate) fn graphics_kernel_registered_whenever_the_parent_builds_it(
        &self,
        python: Python<'_>,
        op: &Bound<'_, PyDict>,
    ) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
        graphics_kernel_registered_in(escalate_round_trip_answered_whenever_the_parent_gets_to_it(
            python,
            &self.escalate_request_to_parent,
            op,
        )?)
    }

    /// Record `passes`, each built by one of the `*_pass_wire_entry`
    /// builders, as one `declare_frame_program` op in the parent declaring a
    /// one-shot, which names no program and is run once: one submission for
    /// the lot, counted in the call of the node's per-frame function running
    /// now, where one runs.
    ///
    /// Returns once the parent's queue has the list where everything it
    /// writes carries its completion, and once its work is done otherwise.
    /// Each target it writes that another process reads, and each tensor it
    /// binds, names the completion value its readers wait for, which this
    /// side records on the frame it publishes. Hands back the times the parent's
    /// reply carries, from its decode to its submit, the list's number and the
    /// GPU times of this helper's earlier lists found complete since, and the
    /// round trip as this side timed it from when it sent the request. A list
    /// the parent dropped, its frame past the project's budget of frames in
    /// flight, raises `FrameDroppedAtTheFramesInFlightBudget`. The pixel
    /// buffers a reply names read after it, and the batches it names
    /// completed, are noted for a write of a pixel buffer to wait on, as
    /// [`super::PixelBufferReadsOfThisHelpersLists`] says; for a list refused or
    /// never answered, which may run all the same, every surface it names is.
    pub(crate) fn declare_frame_program<'py>(
        &self,
        python: Python<'py>,
        passes: &[Bound<'py, PyDict>],
        held_by_the_engine: &[(String, Bound<'py, PyDict>)],
    ) -> PyResult<(
        PassListTimesTheParentReplied,
        Vec<FrameAPassListExported<'py>>,
    )> {
        for pass in passes {
            if let Some(written) = pass.get_item("destination")? {
                self.note_the_engine_writes_a_brought_frame(&written.extract::<String>()?);
            }
        }
        let PassesWithTheirResourcesNumbered {
            resources,
            passes,
            named_by,
        } = passes_with_their_resources_numbered(
            python,
            passes,
            held_by_the_engine,
            &[],
            ResourcesNumbered::AsFirstNamed,
        )?;
        let op = PyDict::new(python);
        op.set_item("op", "declare_frame_program")?;
        if let Some(frame_number) =
            crate::python_helper_scheduling_loop::the_frame_this_helper_runs()
        {
            op.set_item("frame_number", frame_number.get())?;
        }
        op.set_item("resources", resources)?;
        op.set_item("passes", passes)?;
        let (run_response, exchanged) = Exchanged::around(|| {
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)
        })
        .inspect_err(|_| {
            self.pixel_buffer_reads_of_this_helpers_lists
                .note_a_run_no_answer_named_the_reads_of(
                    EngineThreadRunningABatch::EscalateWorker,
                    named_by
                        .iter()
                        .filter(|named_by| {
                            !is_the_stand_in_of_a_pass_list_texture(named_by.as_str())
                        })
                        .cloned()
                        .collect(),
                );
        })?;
        let field = |name: &str| run_response.get_item(name).ok();
        let batch_number = field("batch_number").and_then(|number| number.extract::<u64>().ok());
        let gpu_times_of_completed_batches = gpu_times_of_completed_batches_in(&run_response);
        self.pixel_buffer_reads_of_this_helpers_lists
            .note_an_answer(
                EngineThreadRunningABatch::EscalateWorker,
                batch_number,
                gpu_times_of_completed_batches
                    .iter()
                    .map(|completed| completed.batch_number),
                field("pixel_buffers_read_after_the_reply")
                    .and_then(|pixel_buffers| pixel_buffers.extract::<Vec<String>>().ok())
                    .unwrap_or_default(),
            );
        if field("dropped_at_the_frames_in_flight_budget")
            .and_then(|dropped| dropped.extract::<bool>().ok())
            == Some(true)
        {
            note_the_answer_to_a_frame(AFrameAnswered::DroppedForWantOfRoom);
            return Err(raised_for_a_dropped_batch(batch_number));
        }
        note_the_answer_to_a_frame(AFrameAnswered::WithFramesInFlight(
            field("frames_in_flight")
                .and_then(|frames| frames.extract::<u32>().ok())
                .unwrap_or(0),
        ));
        // Each exported frame is noted before the run's layouts are applied,
        // so the layout and completion value the run names for it land on the
        // descriptor its writes carry downstream.
        let exported = frames_a_pass_list_exported(&run_response, &named_by)?;
        for frame in &exported {
            let published_frame_id: String = frame.reply.get_item("handle_id")?.extract()?;
            self.note_the_pooled_frame_an_acquire_answered(
                &published_frame_id,
                pooled_frame_an_acquire_answered(&frame.reply).as_ref(),
            )?;
        }
        self.note_the_texture_layouts_a_run_left(&run_response);
        self.note_the_tensor_completions_a_run_signals(&run_response);
        let milliseconds = |name: &str| field(name).and_then(|ms| ms.extract::<f64>().ok());
        let times = PassListTimesTheParentReplied {
            batch_number,
            gpu_times_of_completed_batches,
            split: SubmissionSplit {
                cpu_ms_through_the_submit: milliseconds("cpu_ms_through_the_submit"),
                gpu_wait_ms: milliseconds("gpu_wait_ms"),
                binding_resolution_ms: milliseconds("binding_resolution_ms"),
                parent_decode_ms: milliseconds("parent_decode_ms"),
                parent_handled_ms: milliseconds("parent_handled_ms"),
                exchanged: Some(exchanged),
            },
        };
        Ok((times, exported))
    }

    /// Record `pass` alone as a one-shot `declare_frame_program` op, for a
    /// call that hands no GPU times on: the times its reply carries are kept
    /// for the next list's reply to hand on.
    pub(crate) fn run_one_pass(
        &self,
        python: Python<'_>,
        pass: &Bound<'_, PyDict>,
    ) -> PyResult<()> {
        let (replied, _) = self.declare_frame_program(python, std::slice::from_ref(pass), &[])?;
        self.keep_the_gpu_times_for_the_next_list(replied.gpu_times_of_completed_batches);
        Ok(())
    }

    /// Keep `gpu_times`, which a reply carried to a call that hands none on,
    /// for the next list's reply to hand on: at most the newest
    /// [`MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_LIST`], the oldest let go of first.
    pub(crate) fn keep_the_gpu_times_for_the_next_list(
        &self,
        gpu_times: Vec<PythonPassListGpuTimes>,
    ) {
        let mut kept = self.gpu_times_no_list_handed_on_yet.lock();
        kept.extend(gpu_times);
        let past_the_most_kept = kept
            .len()
            .saturating_sub(MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_LIST);
        kept.drain(..past_the_most_kept);
    }

    /// The GPU times kept for the next list, then `carried_by_its_reply`:
    /// what a list's reply hands on.
    pub(crate) fn gpu_times_kept_then(
        &self,
        carried_by_its_reply: Vec<PythonPassListGpuTimes>,
    ) -> Vec<PythonPassListGpuTimes> {
        let mut gpu_times = std::mem::take(&mut *self.gpu_times_no_list_handed_on_yet.lock());
        gpu_times.extend(carried_by_its_reply);
        gpu_times
    }

    /// Build a ray-tracing kernel in the parent and take back its id plus the
    /// binding shape reflection found across every stage.
    pub(crate) fn register_ray_tracing_kernel(
        &self,
        python: Python<'_>,
        registration: &HelperProcessRayTracingKernelRegistration<'_, '_>,
    ) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
        let op = PyDict::new(python);
        op.set_item("op", "register_ray_tracing_kernel")?;
        op.set_item("label", registration.label)?;
        op.set_item("stages", registration.stages)?;
        op.set_item("groups", registration.groups)?;
        op.set_item("bindings", registration.declared_bindings)?;
        op.set_item("max_recursion_depth", registration.max_recursion_depth)?;
        op.set_item("push_constant_size", registration.push_constant_size)?;
        // Empty asserts nothing; the host adopts the reflected stage mask.
        op.set_item("push_constant_stages", 0u32)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let kernel_id: String = response_field(&response, "handle_id")?.extract()?;
        Ok((kernel_id, reflected_kernel_bindings_in(&response)?))
    }

    /// Trace one grid with a registered ray-tracing kernel.
    ///
    /// Returns when the parent's trace has retired: the host submits and
    /// waits before answering, so the writes are visible on receipt.
    pub(crate) fn run_ray_tracing_kernel(
        &self,
        python: Python<'_>,
        kernel_id: &str,
        bindings: &Bound<'_, PyList>,
        push_constants_hex: &str,
        grid: (u32, u32, u32),
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "run_ray_tracing_kernel")?;
        op.set_item("kernel_id", kernel_id)?;
        op.set_item("bindings", bindings)?;
        op.set_item("push_constants_hex", push_constants_hex)?;
        op.set_item("width", grid.0)?;
        op.set_item("height", grid.1)?;
        op.set_item("depth", grid.2)?;
        let run_response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        self.note_the_texture_layouts_a_run_left(&run_response);
        Ok(())
    }

    /// Build a triangle-geometry bottom-level acceleration structure in the
    /// parent and take back the id it registered the result under.
    pub(crate) fn register_acceleration_structure_blas(
        &self,
        python: Python<'_>,
        label: &str,
        vertices_hex: &str,
        indices_hex: &str,
    ) -> PyResult<String> {
        let op = PyDict::new(python);
        op.set_item("op", "register_acceleration_structure_blas")?;
        op.set_item("label", label)?;
        op.set_item("vertices_hex", vertices_hex)?;
        op.set_item("indices_hex", indices_hex)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        response_field(&response, "handle_id")?.extract()
    }

    /// Build a top-level acceleration structure over already-built bottom-level
    /// ones and take back the id it registered the result under.
    pub(crate) fn register_acceleration_structure_tlas(
        &self,
        python: Python<'_>,
        label: &str,
        instances: &Bound<'_, PyList>,
    ) -> PyResult<String> {
        let op = PyDict::new(python);
        op.set_item("op", "register_acceleration_structure_tlas")?;
        op.set_item("label", label)?;
        op.set_item("instances", instances)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        response_field(&response, "handle_id")?.extract()
    }

    /// Hand a geometry buffer this helper created back to the parent, which
    /// frees it once no draw holds it.
    pub(crate) fn release_geometry_buffer(&self, python: Python<'_>, surface_id: &str) {
        self.release_to_the_parent_logging_a_failure(
            python,
            surface_id,
            "geometry buffer",
            "its device memory",
        );
    }

    /// Hand an acceleration structure this helper built back to the parent,
    /// which drops the registry's strong reference and with it the device
    /// memory the structure holds.
    pub(crate) fn release_acceleration_structure(
        &self,
        python: Python<'_>,
        acceleration_structure_id: &str,
    ) {
        self.release_to_the_parent_logging_a_failure(
            python,
            acceleration_structure_id,
            "acceleration structure",
            "its device memory",
        );
    }

    /// Hand one registration of a compute kernel back to the parent, whose
    /// cache drops the kernel, and its pipeline, with its last registration.
    pub(crate) fn release_compute_kernel(&self, python: Python<'_>, kernel_id: &str) {
        self.release_to_the_parent_logging_a_failure(
            python,
            kernel_id,
            "compute kernel",
            "its pipeline",
        );
    }

    /// Best-effort: a release runs from a close or a drop, which has no caller
    /// to raise into — so a failure is logged, never raised.
    fn release_to_the_parent_logging_a_failure(
        &self,
        python: Python<'_>,
        handle_id: &str,
        what_the_handle_names: &str,
        what_stays_allocated: &str,
    ) {
        if let Err(release_failure) = hand_a_release_handle_to_the_release_worker(
            python,
            &self.release_to_parent_without_waiting,
            handle_id,
        ) {
            tracing::warn!(
                "releasing {what_the_handle_names} {handle_id} to the parent failed \
                 ({release_failure}); {what_stays_allocated} stays allocated until the runtime \
                 stops"
            );
        }
    }
}

/// `registration` as the `register_graphics_kernel` op the wire carries.
pub(crate) fn graphics_kernel_registration_op<'py>(
    python: Python<'py>,
    registration: &HelperProcessGraphicsKernelRegistration<'_, 'py>,
) -> PyResult<Bound<'py, PyDict>> {
    let op = PyDict::new(python);
    op.set_item("op", "register_graphics_kernel")?;
    op.set_item("label", registration.label)?;
    op.set_item("vertex_source", registration.vertex_source)?;
    op.set_item("vertex_spv_hex", registration.vertex_spirv_hex)?;
    op.set_item("vertex_entry_point", registration.vertex_entry_point)?;
    op.set_item("fragment_source", registration.fragment_source)?;
    op.set_item("fragment_spv_hex", registration.fragment_spirv_hex)?;
    op.set_item("fragment_entry_point", registration.fragment_entry_point)?;
    op.set_item("bindings", registration.declared_bindings)?;
    op.set_item("samplers", registration.samplers)?;
    op.set_item("pipeline_state", registration.pipeline_state)?;
    op.set_item("push_constant_size", registration.push_constant_size)?;
    // An empty stage mask asserts nothing and the host adopts what the
    // shaders reflect, which is the only source this side has for it.
    op.set_item("push_constant_stages", 0u32)?;
    // The engine picks each draw's set, so no slot number reaches Python.
    op.set_item(
        "descriptor_sets_in_flight",
        DESCRIPTOR_SETS_OF_ONE_GRAPHICS_KERNEL,
    )?;
    Ok(op)
}

/// The kernel id and binding shape a `register_graphics_kernel` answer names.
fn graphics_kernel_registered_in(
    response: Bound<'_, PyAny>,
) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
    let kernel_id: String = response_field(&response, "handle_id")?.extract()?;
    Ok((kernel_id, reflected_kernel_bindings_in(&response)?))
}
