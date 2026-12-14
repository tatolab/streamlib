// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;
use pyo3::types::PyDict;
use pyo3::types::PyList;

use super::{
    HelperProcessGpuExchangeClient, escalate_round_trip_to_parent,
    hand_a_release_handle_to_the_release_worker, response_field,
};
use crate::python_node_context::{
    ExchangedNs, GraphicsBatchTimesTheParentReplied, PythonGraphicsBatchGpuTimes,
    ReflectedKernelBinding, gpu_times_of_completed_batches_in, raised_for_a_dropped_batch,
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

/// The most times one graphics kernel is drawn in one draw batch: a draw binds
/// through a descriptor set of its own.
pub(crate) const DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH: u32 = 8;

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

/// One compute dispatch as the wire carries it.
///
/// The single-dispatch op and one entry of a batch are the same six fields, so
/// they are built here once — `#[serde(deny_unknown_fields)]` host-side means a
/// key that drifted in only one of two builders would be a hard refusal inside
/// a helper child.
pub(crate) fn compute_dispatch_wire_entry<'py>(
    python: Python<'py>,
    kernel_id: &str,
    bindings: &Bound<'_, PyAny>,
    push_constants_hex: &str,
    group_count: (u32, u32, u32),
) -> PyResult<Bound<'py, PyDict>> {
    let entry = PyDict::new(python);
    entry.set_item("kernel_id", kernel_id)?;
    entry.set_item("bindings", bindings)?;
    entry.set_item("push_constants_hex", push_constants_hex)?;
    entry.set_item("group_count_x", group_count.0)?;
    entry.set_item("group_count_y", group_count.1)?;
    entry.set_item("group_count_z", group_count.2)?;
    Ok(entry)
}

/// One draw of a `run_graphics_draw_batch` op, as the wire carries it.
pub(crate) fn graphics_draw_wire_entry<'py>(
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
            index_buffer.set_item("surface_uuid", indices.index_buffer_surface_id)?;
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
    let vertex_buffers = PyList::empty(python);
    for (binding, surface_id) in draw.vertex_buffer_surface_ids.iter().enumerate() {
        let vertex_buffer = PyDict::new(python);
        vertex_buffer.set_item("binding", binding)?;
        vertex_buffer.set_item("offset", "0")?;
        vertex_buffer.set_item("surface_uuid", surface_id)?;
        vertex_buffers.append(vertex_buffer)?;
    }

    let entry = PyDict::new(python);
    entry.set_item("kernel_id", draw.kernel_id)?;
    entry.set_item("bindings", draw.bindings)?;
    entry.set_item("color_target_uuids", draw.color_target_surface_ids)?;
    if !draw.color_target_mip_levels.is_empty() {
        entry.set_item("color_target_mip_levels", draw.color_target_mip_levels)?;
    }
    if !draw.color_target_array_layers.is_empty() {
        entry.set_item("color_target_array_layers", draw.color_target_array_layers)?;
    }
    if let Some(depth_target_surface_id) = draw.depth_target_surface_id {
        entry.set_item("depth_target_uuid", depth_target_surface_id)?;
    }
    entry.set_item("draw", &draw_call)?;
    entry.set_item("extent_width", draw.extent_width)?;
    entry.set_item("extent_height", draw.extent_height)?;
    // Which draw of its kernel in the batch this is; a batch drawing the
    // kernel again numbers each later draw one higher.
    entry.set_item("frame_index", 0u32)?;
    entry.set_item("keep_color_targets", draw.keep_color_targets)?;
    entry.set_item("keep_depth_target", draw.keep_depth_target)?;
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
    // `viewport` / `scissor` are omitted: the host fills them with the
    // render area, which is the whole target this op ever draws into.
    Ok(entry)
}

/// The most GPU times of lone draws kept for the next batch to hand on: a
/// node that only draws alone never takes them, so the oldest are let go of.
pub(crate) const MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_BATCH: usize = 8;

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

    /// Dispatch a registered compute kernel with its bindings supplied by name.
    ///
    /// Returns when the parent's dispatch has retired: compute is synchronous
    /// host-side, so the writes are visible on return and no timeline value
    /// crosses back for this side to wait on.
    pub(crate) fn run_compute_kernel(
        &self,
        python: Python<'_>,
        kernel_id: &str,
        bindings: &Bound<'_, PyAny>,
        push_constants_hex: &str,
        group_count: (u32, u32, u32),
    ) -> PyResult<()> {
        let op = compute_dispatch_wire_entry(
            python,
            kernel_id,
            bindings,
            push_constants_hex,
            group_count,
        )?;
        op.set_item("op", "run_compute_kernel")?;
        // Sent as its own op rather than a batch of one: a single dispatch's
        // refusal names the binding, never "dispatch 0 of this batch". The
        // host runs both ops on the same recording machinery.
        let run_response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        self.note_the_texture_layouts_a_run_left(&run_response);
        Ok(())
    }

    /// Run several registered dispatches as one recording in the parent.
    ///
    /// Each entry comes from [`compute_dispatch_wire_entry`], the same builder
    /// the single-dispatch op uses.
    ///
    /// One round trip, not one per dispatch: the whole point is that N passes
    /// cost one submission and one stall, and sending them separately would
    /// pay both N times over before the parent ever saw a batch.
    pub(crate) fn run_compute_kernel_batch(
        &self,
        python: Python<'_>,
        dispatches: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "run_compute_kernel_batch")?;
        op.set_item("dispatches", dispatches)?;
        let run_response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        self.note_the_texture_layouts_a_run_left(&run_response);
        Ok(())
    }

    /// Build a graphics kernel in the parent from `op`, a registration as
    /// [`graphics_kernel_registration_op`] writes it, and take back its id plus
    /// the binding shape reflection found across both stages. Waits only the
    /// calling thread, which may be one other than the frame's.
    pub(crate) fn registered_graphics_kernel(
        &self,
        python: Python<'_>,
        op: &Bound<'_, PyDict>,
    ) -> PyResult<(String, Vec<ReflectedKernelBinding>)> {
        let response = escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, op)?;
        let kernel_id: String = response_field(&response, "handle_id")?.extract()?;
        Ok((kernel_id, reflected_kernel_bindings_in(&response)?))
    }

    /// Render a batch of offscreen passes with registered graphics kernels,
    /// each entry built by [`graphics_draw_wire_entry`]: one submission for
    /// the lot, a single draw being a batch of one, counted in the call of the
    /// node's per-frame function running now, where one runs.
    ///
    /// Returns once the parent's queue has the batch. Each target it writes
    /// that another process reads names the completion value its readers wait
    /// for, which this side records on the frame it publishes. Hands back the
    /// times the parent's reply carries, from its decode to its submit, the
    /// batch's number and the GPU times of this helper's earlier batches found
    /// complete since, and the round trip as this side timed it from when it
    /// sent the request. A batch the parent dropped, its frame past the
    /// project's budget of frames in flight, raises
    /// `FrameDroppedAtTheFramesInFlightBudget`.
    pub(crate) fn run_graphics_draw_batch(
        &self,
        python: Python<'_>,
        draws: &Bound<'_, PyAny>,
        copies_before_the_draws: Option<&Bound<'_, PyList>>,
        copies_after_the_draws: Option<&Bound<'_, PyList>>,
    ) -> PyResult<GraphicsBatchTimesTheParentReplied> {
        let op = PyDict::new(python);
        op.set_item("op", "run_graphics_draw_batch")?;
        if let Some(frame_number) =
            crate::python_helper_scheduling_loop::the_frame_this_helper_runs()
        {
            op.set_item("frame_number", frame_number.get())?;
        }
        op.set_item("draws", draws)?;
        if let Some(copies_before_the_draws) = copies_before_the_draws {
            op.set_item("copies_before_the_draws", copies_before_the_draws)?;
        }
        if let Some(copies_after_the_draws) = copies_after_the_draws {
            op.set_item("copies_after_the_draws", copies_after_the_draws)?;
        }
        let sent = std::time::Instant::now();
        let sent_ns = crate::python_logging::monotonic_clock_now_ns();
        let run_response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let returned_ns = crate::python_logging::monotonic_clock_now_ns();
        let round_trip_ms = sent.elapsed().as_secs_f64() * 1000.0;
        let field = |name: &str| run_response.get_item(name).ok();
        let batch_number = field("batch_number").and_then(|number| number.extract::<u64>().ok());
        if field("dropped_at_the_frames_in_flight_budget")
            .and_then(|dropped| dropped.extract::<bool>().ok())
            == Some(true)
        {
            return Err(raised_for_a_dropped_batch(batch_number));
        }
        self.note_the_texture_layouts_a_run_left(&run_response);
        let milliseconds = |name: &str| field(name).and_then(|ms| ms.extract::<f64>().ok());
        Ok(GraphicsBatchTimesTheParentReplied {
            batch_number,
            gpu_times_of_completed_batches: gpu_times_of_completed_batches_in(&run_response),
            cpu_ms_through_the_submit: milliseconds("cpu_ms_through_the_submit"),
            gpu_wait_ms: milliseconds("gpu_wait_ms"),
            binding_resolution_ms: milliseconds("binding_resolution_ms"),
            parent_decode_ms: milliseconds("parent_decode_ms"),
            parent_handled_ms: milliseconds("parent_handled_ms"),
            round_trip_ms: Some(round_trip_ms),
            sent_at: Some(sent),
            exchanged_ns: Some(ExchangedNs {
                sent: sent_ns,
                returned: returned_ns,
            }),
        })
    }

    /// Keep `gpu_times`, which a reply carried to a call that hands none on,
    /// for the next batch's reply to hand on: at most the newest
    /// [`MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_BATCH`], the oldest let go of first.
    pub(crate) fn keep_the_gpu_times_for_the_next_batch(
        &self,
        gpu_times: Vec<PythonGraphicsBatchGpuTimes>,
    ) {
        let mut kept = self.gpu_times_no_batch_handed_on_yet.lock();
        kept.extend(gpu_times);
        let past_the_most_kept = kept
            .len()
            .saturating_sub(MOST_GPU_TIMES_KEPT_FOR_THE_NEXT_BATCH);
        kept.drain(..past_the_most_kept);
    }

    /// The GPU times kept for the next batch, then `carried_by_its_reply`:
    /// what a batch's reply hands on.
    pub(crate) fn gpu_times_kept_then(
        &self,
        carried_by_its_reply: Vec<PythonGraphicsBatchGpuTimes>,
    ) -> Vec<PythonGraphicsBatchGpuTimes> {
        let mut gpu_times = std::mem::take(&mut *self.gpu_times_no_batch_handed_on_yet.lock());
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
