// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graphics kernel's draw as the wire carries it, and the batch scope that
//! sends a frame's draws as one request.

use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::exceptions::PyRuntimeError;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::{
    DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH, HelperProcessGraphicsDraw,
    HelperProcessGraphicsDrawIndices, graphics_draw_wire_entry,
};

use super::geometry_buffer::PythonGeometryBuffer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::graphics_batch_gpu_times::PythonGraphicsBatchGpuTimes;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::kernel_wire_encoding::{
    WireBindingsOf, encode_lowercase_hex, index_type_to_wire, require_declared_push_constant_size,
    supplied_kernel_bindings_to_wire, uniform_buffer_fills_to_wire,
};
use super::kernels::PythonGraphicsKernel;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::kernels::{
    bound_surface_handles, bound_surface_id, order_tensor_device_writes_ahead_of_the_kernel,
};
use super::{gpu_unreachable_from_a_helper_process_error, left_by_a_propagating_exception};

/// The arguments of one draw, as `GraphicsKernel.draw` and
/// `GraphicsDrawBatch.draw` take them.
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
    pub(super) depth_target: Option<&'call Bound<'py, PyAny>>,
    pub(super) keep: Option<&'call Bound<'py, PyAny>>,
    pub(super) color_target_mip_levels: Option<Vec<u32>>,
    pub(super) color_target_array_layers: Option<Vec<u32>>,
}

/// The index type a draw's signature defaults to; a draw with no index buffer
/// refuses any other, since it would name indices it never reads.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const DEFAULT_INDEX_TYPE: &str = "uint32";

impl PythonGraphicsKernel {
    /// One draw of this kernel as the wire carries it.
    ///
    /// Shared by a draw on its own and a draw inside a batch, so a mistake is
    /// refused identically either way, in the caller's own stack rather than a
    /// round trip later.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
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
                    }),
                )
            }
            None => {
                if call.index_count.is_some()
                    || call.first_index != 0
                    || call.vertex_offset != 0
                    || call.index_type != DEFAULT_INDEX_TYPE
                {
                    return Err(PyValueError::new_err(
                        "index_type, index_count, first_index and vertex_offset describe the \
                         indices of an indexed draw, and this draw names no index_buffer",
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
        graphics_draw_wire_entry(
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
        )
    }
}

/// The surface ids `keep` names, each one of this draw's color targets or its
/// depth target: a kept surface the draw does not render into would keep
/// nothing, which is a mistake to name rather than ignore.
#[cfg(any(target_os = "linux", target_os = "macos"))]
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
#[cfg(any(target_os = "linux", target_os = "macos"))]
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

/// One recorded draw: the wire entry to send, and the kernel it names.
struct RecordedGraphicsDraw {
    /// Kept beside the entry, so counting a kernel's draws cannot drift from
    /// the entries it counts.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    kernel: Py<PythonGraphicsKernel>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    wire_entry: Py<PyDict>,
    /// Ordered when the batch runs, not when it records: torch can write
    /// between the two.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    bound_surface_handles: Vec<Py<PythonGpuSurfaceHandle>>,
    /// The targets and geometry buffers the entry names by id, held until the
    /// batch runs or is discarded: a buffer whose last reference went would
    /// otherwise be released in the parent before the batch names it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[expect(dead_code, reason = "held for its references, never read")]
    held_until_the_batch_runs: Vec<Py<PyAny>>,
}

/// One recorded copy: the surface ids the wire names, and both objects, held
/// until the batch runs or is discarded.
struct RecordedCopy {
    source_surface_id: String,
    destination_surface_id: String,
    #[expect(dead_code, reason = "held for its references, never read")]
    held_until_the_batch_runs: [Py<PyAny>; 2],
}

/// `copies` as the wire carries them, or `None` for none.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn wire_copies<'py>(
    python: Python<'py>,
    copies: &[RecordedCopy],
) -> PyResult<Option<Bound<'py, PyList>>> {
    if copies.is_empty() {
        return Ok(None);
    }
    let wire = PyList::empty(python);
    for copy in copies {
        let wire_copy = PyDict::new(python);
        wire_copy.set_item("source_surface_id", &copy.source_surface_id)?;
        wire_copy.set_item("destination_surface_id", &copy.destination_surface_id)?;
        wire.append(wire_copy)?;
    }
    Ok(Some(wire))
}

/// How long a graphics batch the parent ran took, as its reply says, and its
/// round trip as this helper timed it, in milliseconds: the parent's decode,
/// resolution and CPU time up to the submission, its wait on the GPU, and its
/// whole handling, with when this helper sent it; the batch's number, and the
/// GPU times of the helper's earlier batches found complete since its last
/// reply. A time the reply leaves out is `None`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GraphicsBatchTimesTheParentReplied {
    pub(crate) batch_number: Option<u64>,
    pub(crate) gpu_times_of_completed_batches: Vec<PythonGraphicsBatchGpuTimes>,
    pub(crate) cpu_ms_through_the_submit: Option<f64>,
    pub(crate) gpu_wait_ms: Option<f64>,
    pub(crate) binding_resolution_ms: Option<f64>,
    pub(crate) parent_decode_ms: Option<f64>,
    pub(crate) parent_handled_ms: Option<f64>,
    pub(crate) round_trip_ms: Option<f64>,
    pub(crate) sent_at: Option<std::time::Instant>,
    /// When the request left for the parent and its reply came back, on the
    /// engine's monotonic clock.
    pub(crate) exchanged_ns: Option<ExchangedNs>,
}

/// When a batch's request left for the parent and its reply came back, in
/// nanoseconds on the engine's monotonic clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExchangedNs {
    pub(crate) sent: u64,
    pub(crate) returned: u64,
}

impl GraphicsBatchTimesTheParentReplied {
    /// The times of a batch with nothing to run, which never reaches the parent.
    fn of_an_empty_batch() -> Self {
        Self {
            batch_number: None,
            gpu_times_of_completed_batches: Vec::new(),
            cpu_ms_through_the_submit: Some(0.0),
            gpu_wait_ms: Some(0.0),
            binding_resolution_ms: Some(0.0),
            parent_decode_ms: Some(0.0),
            parent_handled_ms: Some(0.0),
            round_trip_ms: Some(0.0),
            sent_at: None,
            exchanged_ns: None,
        }
    }

    /// The round trip less the parent's handling: both sides' encoding, the
    /// socket each way, the parent's parse of the bytes, and the hand-offs
    /// between threads, GIL waits among them.
    pub(crate) fn wire_ms(&self) -> Option<f64> {
        Some(self.round_trip_ms? - self.parent_handled_ms?)
    }

    /// The parent's handling less its typed decode, resolution, CPU time
    /// through the submit and wait on the GPU: dispatching the op and what it
    /// does after the wait.
    pub(crate) fn parent_other_ms(&self) -> Option<f64> {
        Some(
            self.parent_handled_ms?
                - self.parent_decode_ms?
                - self.binding_resolution_ms?
                - self.cpu_ms_through_the_submit?
                - self.gpu_wait_ms?,
        )
    }
}

/// What a batch has recorded, and where its scope stands.
#[derive(Default)]
pub(super) struct GraphicsDrawBatchRecording {
    /// One entry per `draw()`, in the order they will run.
    draws: Vec<RecordedGraphicsDraw>,
    /// One entry per `copy_before_the_draws()`, run ahead of every draw in
    /// this order.
    copies_before_the_draws: Vec<RecordedCopy>,
    /// One entry per `copy_after_the_draws()`, run after every draw in this
    /// order.
    copies_after_the_draws: Vec<RecordedCopy>,
    /// Set on leaving the scope, however it was left. A batch is not reusable.
    closed: bool,
    /// When `__enter__` opened the scope, for how long the batch took to build;
    /// a batch nobody entered would collect draws no `__exit__` ever sends.
    entered_at: Option<std::time::Instant>,
    /// How long the batch took to build, from `__enter__` to its request
    /// leaving for the parent, set once the scope is left.
    building_ms: Option<f64>,
    /// How long the batch took, set once it has run.
    times: GraphicsBatchTimesTheParentReplied,
}

/// A frame's draws recorded as one: one request and one submission.
///
/// A frame of four passes drawn one by one pays the round trip and the
/// submission four times; inside this scope it pays each once. A later draw
/// reads what an earlier one rendered. Leaving the scope normally runs the
/// batch; leaving it by a raise runs nothing, because half a frame is not what
/// the author wrote.
///
/// The scope returns once the engine's queue has the batch, not once the GPU
/// has drawn it: every reader of a target, a later batch, a readback, another
/// process, is ordered after the batch's writes complete. The batch's GPU
/// times arrive with a later batch's reply, in `gpu_times_of_completed_batches`,
/// named by this batch's `batch_number`. A frame past the project's budget of
/// frames in flight raises `FrameDroppedAtTheFramesInFlightBudget` here.
#[pyclass(name = "GraphicsDrawBatch", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonGraphicsDrawBatch {
    /// `None` means this helper was started without its GPU channels.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    pub(super) recording: Mutex<GraphicsDrawBatchRecording>,
}

/// Why a draw into a batch that has already run is refused.
const THIS_BATCH_HAS_ALREADY_RUN: &str = "this batch has already run; open a new \
     `graphics_draw_batch()` scope for the next frame";

/// Why a draw into a batch nobody entered is refused.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const THIS_BATCH_WAS_NEVER_ENTERED: &str = "this batch was never entered, so nothing would ever \
     run it; use it as `with ctx.gpu_limited_access.graphics_draw_batch() as frame:`";

impl GraphicsDrawBatchRecording {
    /// Refuse adding to a batch that has run, or that nobody entered.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn refuse_unless_open(&self) -> PyResult<()> {
        if self.closed {
            return Err(PyRuntimeError::new_err(THIS_BATCH_HAS_ALREADY_RUN));
        }
        if self.entered_at.is_none() {
            return Err(PyRuntimeError::new_err(THIS_BATCH_WAS_NEVER_ENTERED));
        }
        Ok(())
    }
}

#[pymethods]
impl PythonGraphicsDrawBatch {
    fn __enter__(python_self: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        {
            let mut recording = python_self.recording.lock();
            if recording.closed {
                return Err(PyRuntimeError::new_err(THIS_BATCH_HAS_ALREADY_RUN));
            }
            if recording.entered_at.is_some() {
                // An inner scope's exit would run the outer scope's draws,
                // which the outer scope could then no longer discard.
                return Err(PyRuntimeError::new_err(
                    "this batch is already entered; a batch is one `with` scope, so open a new \
                     `graphics_draw_batch()` for a second",
                ));
            }
            recording.entered_at = Some(std::time::Instant::now());
        }
        Ok(python_self)
    }

    /// Run everything recorded, unless the block was left by a raise.
    ///
    /// Returns `False` always: discarding the batch never suppresses the
    /// exception that discarded it.
    #[pyo3(signature = (exception_type = None, exception = None, traceback = None))]
    fn __exit__(
        &self,
        python: Python<'_>,
        exception_type: Option<&Bound<'_, PyAny>>,
        exception: Option<&Bound<'_, PyAny>>,
        traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let _ = (exception, traceback);
        let left_by_a_raise = left_by_a_propagating_exception(exception_type);
        let (recorded, copies_before, copies_after) = {
            let mut recording = self.recording.lock();
            recording.closed = true;
            (
                std::mem::take(&mut recording.draws),
                std::mem::take(&mut recording.copies_before_the_draws),
                std::mem::take(&mut recording.copies_after_the_draws),
            )
        };
        if left_by_a_raise {
            return Ok(false);
        }
        let times = if recorded.is_empty() && copies_before.is_empty() && copies_after.is_empty() {
            GraphicsBatchTimesTheParentReplied::of_an_empty_batch()
        } else {
            self.run(python, recorded, copies_before, copies_after)?
        };
        let mut recording = self.recording.lock();
        let built_at = times.sent_at.unwrap_or_else(std::time::Instant::now);
        recording.building_ms = recording
            .entered_at
            .map(|entered_at| milliseconds_between(entered_at, built_at));
        recording.times = times;
        Ok(false)
    }

    /// The number this batch is counted under among the batches this helper
    /// sent, which the GPU times of a later batch name it by. `None` until the
    /// batch has run, for a batch with nothing to run, or after a raise
    /// discarded it.
    #[getter]
    fn batch_number(&self) -> Option<u64> {
        self.recording.lock().times.batch_number
    }

    /// The GPU times of this helper's earlier batches found complete since
    /// the last batch's reply, each named by its `batch_number`; a batch's
    /// own arrive with a later batch's reply, since this one returned once the
    /// engine's queue had it. Empty until the batch has run, or after a raise
    /// discarded it.
    #[getter]
    fn gpu_times_of_completed_batches(&self) -> Vec<PythonGraphicsBatchGpuTimes> {
        self.recording
            .lock()
            .times
            .gpu_times_of_completed_batches
            .clone()
    }

    /// How long the engine's CPU spent on this batch until it handed the
    /// recording to the queue, recording included, in milliseconds. `None` until the batch has run, or
    /// after a raise discarded it.
    #[getter]
    fn cpu_ms_through_the_submit(&self) -> Option<f64> {
        self.recording.lock().times.cpu_ms_through_the_submit
    }

    /// How long the engine's reply waited on the GPU after handing this batch
    /// to the queue, in milliseconds: next to nothing for a batch answered at
    /// its submit, and the GPU's own execution and whatever its queue held
    /// ahead of the batch for one whose target another process reads with no
    /// completion value to wait for. `None` until the batch has run, or after
    /// a raise discarded it.
    #[getter]
    fn gpu_wait_ms(&self) -> Option<f64> {
        self.recording.lock().times.gpu_wait_ms
    }

    /// How long this batch took to build, from entering the scope to its
    /// request leaving for the engine, in milliseconds. `None` until the batch
    /// has run, or after a raise discarded it.
    #[getter]
    fn building_ms(&self) -> Option<f64> {
        self.recording.lock().building_ms
    }

    /// How long the engine took to decode this batch's parsed request into its
    /// typed op, in milliseconds; parsing the bytes is on the wire. `None` until the batch has run, or after a raise
    /// discarded it.
    #[getter]
    fn parent_decode_ms(&self) -> Option<f64> {
        self.recording.lock().times.parent_decode_ms
    }

    /// How long the engine took to resolve this batch's kernels, bindings,
    /// geometry, attachments and copies before recording it, in milliseconds.
    /// `None` until the batch has run, or after a raise discarded it.
    #[getter]
    fn binding_resolution_ms(&self) -> Option<f64> {
        self.recording.lock().times.binding_resolution_ms
    }

    /// How long this batch spent on the wire and in hand-offs, in
    /// milliseconds: its round trip less the engine's handling of it, so both
    /// sides' encoding, the socket each way, the engine's parse of the bytes,
    /// and the hand-offs between threads and GIL waits on each side. `None`
    /// until the batch has run, or after a raise discarded it.
    #[getter]
    fn wire_ms(&self) -> Option<f64> {
        self.recording.lock().times.wire_ms()
    }

    /// When this batch's request left for the engine, in nanoseconds on the
    /// engine's monotonic clock, as `monotonic_now_ns()` reads it. `None` until
    /// the batch has run, for a batch with nothing to run, or after a raise
    /// discarded it.
    #[getter]
    fn sent_ns(&self) -> Option<u64> {
        Some(self.recording.lock().times.exchanged_ns?.sent)
    }

    /// When this batch's reply came back from the engine, on the clock
    /// `sent_ns` reads. `None` as `sent_ns` is.
    #[getter]
    fn returned_ns(&self) -> Option<u64> {
        Some(self.recording.lock().times.exchanged_ns?.returned)
    }

    /// How long the engine spent on this batch outside its decode,
    /// resolution, recording and wait on the GPU, in milliseconds: dispatching
    /// the op and its work after the submit. `None` until the batch has run, or
    /// after a raise discarded it.
    #[getter]
    fn parent_other_ms(&self) -> Option<f64> {
        self.recording.lock().times.parent_other_ms()
    }

    /// Add a copy of `source`'s pixels into `destination` to this batch, run
    /// ahead of every draw of it in the same submission, so a draw reads what
    /// it copied: a copy of one format and extent, as `copy_surface_to_surface`
    /// makes one. Each takes a surface handle or its id. A copy adds no entry
    /// to the batch's `gpu_time_of_each_draw_ms`.
    fn copy_before_the_draws(
        &self,
        source: &Bound<'_, PyAny>,
        destination: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.record_a_copy(source, destination, |recording| {
            &mut recording.copies_before_the_draws
        })
    }

    /// Add a copy of `source`'s pixels into `destination` to this batch, run
    /// after every draw of it in the same submission: a copy of one format and
    /// extent, as `copy_surface_to_surface` makes one, whose source may be a
    /// surface this batch's draws write. Each takes a surface handle or its
    /// id. A copy adds no entry to the batch's `gpu_time_of_each_draw_ms`.
    fn copy_after_the_draws(
        &self,
        source: &Bound<'_, PyAny>,
        destination: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.record_a_copy(source, destination, |recording| {
            &mut recording.copies_after_the_draws
        })
    }

    /// Add a draw of `kernel` to this batch; it takes what `kernel.draw()`
    /// takes, and is checked here, so a mistake refuses at this line rather
    /// than when the scope closes.
    ///
    /// One kernel may be drawn up to eight times in one batch, each draw
    /// through a descriptor set of its own; a ninth draw of it raises.
    #[pyo3(signature = (
        kernel,
        bindings,
        color_targets,
        extent,
        vertex_count = None,
        instance_count = 1,
        first_vertex = 0,
        first_instance = 0,
        push_constants = None,
        vertex_buffers = Vec::new(),
        index_buffer = None,
        index_type = "uint32",
        index_count = None,
        first_index = 0,
        vertex_offset = 0,
        depth_target = None,
        keep = None,
        color_target_mip_levels = None,
        color_target_array_layers = None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the draw the wire carries; a bundle would hide them"
    )]
    fn draw(
        &self,
        python: Python<'_>,
        kernel: &Bound<'_, PythonGraphicsKernel>,
        bindings: &Bound<'_, PyDict>,
        color_targets: &Bound<'_, PyAny>,
        extent: (u32, u32),
        vertex_count: Option<u32>,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
        push_constants: Option<&[u8]>,
        vertex_buffers: Vec<Bound<'_, PythonGeometryBuffer>>,
        index_buffer: Option<Bound<'_, PythonGeometryBuffer>>,
        index_type: &str,
        index_count: Option<u32>,
        first_index: u32,
        vertex_offset: i32,
        depth_target: Option<&Bound<'_, PyAny>>,
        keep: Option<&Bound<'_, PyAny>>,
        color_target_mip_levels: Option<Vec<u32>>,
        color_target_array_layers: Option<Vec<u32>>,
    ) -> PyResult<()> {
        // Taken into a list once, so the targets validated are the targets
        // held, even when the caller passed an iterator.
        let color_targets = PyList::new(
            python,
            color_targets.try_iter()?.collect::<PyResult<Vec<_>>>()?,
        )?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let held_until_the_batch_runs: Vec<Py<PyAny>> = color_targets
            .iter()
            .chain(depth_target.cloned())
            .chain(
                vertex_buffers
                    .iter()
                    .map(|buffer| buffer.clone().into_any()),
            )
            .chain(index_buffer.iter().map(|buffer| buffer.clone().into_any()))
            .map(Bound::unbind)
            .collect();
        let call = GraphicsDrawCall {
            bindings,
            color_targets: color_targets.as_any(),
            extent,
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
            push_constants,
            vertex_buffers: vertex_buffers.iter().map(Bound::borrow).collect(),
            index_buffer: index_buffer.as_ref().map(Bound::borrow),
            index_type,
            index_count,
            first_index,
            vertex_offset,
            depth_target,
            keep,
            color_target_mip_levels,
            color_target_array_layers,
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            // Scope state first, and the lock dropped before validation, which
            // calls back into the interpreter over caller-supplied objects.
            self.recording.lock().refuse_unless_open()?;
            let wire_entry = kernel.get().validated_wire_draw(python, &call)?;

            let mut recording = self.recording.lock();
            // Re-checked: validating ran user code, and another thread may
            // have left the scope meanwhile.
            if recording.closed {
                return Err(PyRuntimeError::new_err(THIS_BATCH_HAS_ALREADY_RUN));
            }
            // Each draw of one kernel binds through a descriptor set of its own.
            let draws_of_this_kernel = recording
                .draws
                .iter()
                .filter(|already| already.kernel.get().kernel_id == kernel.get().kernel_id)
                .count();
            let frame_index = u32::try_from(draws_of_this_kernel)
                .ok()
                .filter(|frame_index| *frame_index < DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH)
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "this kernel is already drawn {draws_of_this_kernel} times in this \
                         batch, the most one batch draws a kernel. Draw it again in a second \
                         batch"
                    ))
                })?;
            wire_entry.set_item("frame_index", frame_index)?;
            recording.draws.push(RecordedGraphicsDraw {
                kernel: kernel.clone().unbind(),
                wire_entry: wire_entry.unbind(),
                bound_surface_handles: bound_surface_handles(bindings),
                held_until_the_batch_runs,
            });
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, kernel, call);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

impl PythonGraphicsDrawBatch {
    /// Record a copy of `source` into `destination` onto the list `copies_of`
    /// picks from the recording.
    fn record_a_copy(
        &self,
        source: &Bound<'_, PyAny>,
        destination: &Bound<'_, PyAny>,
        copies_of: impl FnOnce(&mut GraphicsDrawBatchRecording) -> &mut Vec<RecordedCopy>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let source_surface_id = bound_surface_id("the copy's source", source)?;
            let destination_surface_id = bound_surface_id("the copy's destination", destination)?;
            let mut recording = self.recording.lock();
            recording.refuse_unless_open()?;
            copies_of(&mut recording).push(RecordedCopy {
                source_surface_id,
                destination_surface_id,
                held_until_the_batch_runs: [source.clone().unbind(), destination.clone().unbind()],
            });
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (source, destination, copies_of);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }

    /// Send everything recorded as one op, handing back what its reply says.
    fn run(
        &self,
        python: Python<'_>,
        recorded: Vec<RecordedGraphicsDraw>,
        copies_before: Vec<RecordedCopy>,
        copies_after: Vec<RecordedCopy>,
    ) -> PyResult<GraphicsBatchTimesTheParentReplied> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            for entry in &recorded {
                order_tensor_device_writes_ahead_of_the_kernel(
                    python,
                    &entry.bound_surface_handles,
                )?;
            }
            let draws = PyList::new(
                python,
                recorded.iter().map(|entry| entry.wire_entry.bind(python)),
            )?;
            let copies_before_the_draws = wire_copies(python, &copies_before)?;
            let copies_after_the_draws = wire_copies(python, &copies_after)?;
            let mut replied = exchange_client.run_graphics_draw_batch(
                python,
                draws.as_any(),
                copies_before_the_draws.as_ref(),
                copies_after_the_draws.as_ref(),
            )?;
            replied.gpu_times_of_completed_batches =
                exchange_client.gpu_times_kept_then(replied.gpu_times_of_completed_batches);
            return Ok(replied);
        }
        let _ = (python, recorded, copies_before, copies_after);
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// The milliseconds from `earlier` to `later`.
fn milliseconds_between(earlier: std::time::Instant, later: std::time::Instant) -> f64 {
    later.saturating_duration_since(earlier).as_secs_f64() * 1000.0
}
