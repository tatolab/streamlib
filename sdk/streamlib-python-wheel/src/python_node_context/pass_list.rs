// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass list scope a node records its GPU work through: draws,
//! dispatches, copies and mip-chain fills, in the order it names them, sent as
//! one request and recorded as one submission.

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
    DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH, copy_pass_wire_entry, dispatch_pass_wire_entry,
    mip_chain_fill_pass_wire_entry,
};

use super::geometry_buffer::PythonGeometryBuffer;
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::graphics_draws::GraphicsDrawCall;
use super::kernels::{PythonComputeKernel, PythonGraphicsKernel};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::kernels::{
    bound_surface_handles, bound_surface_id, order_tensor_device_writes_ahead_of_the_kernel,
};
use super::pass_list_gpu_times::PythonPassListGpuTimes;
use super::pass_list_textures::{
    DeclaredTextureOfAList, ExportedThroughAPool, PassListIdentity, PythonPassListTexture,
    TemporalHistoryView, TextureTheEngineHoldsForAList,
};
use super::{gpu_unreachable_from_a_helper_process_error, left_by_a_propagating_exception};

/// What one recorded pass is: a draw of a graphics kernel, counted against
/// the most one list draws a kernel; a dispatch of a compute kernel, which
/// must still be held when the list runs; or a copy or a mip-chain fill.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    expect(dead_code, reason = "only the Linux and macOS builds record passes")
)]
pub(super) enum RecordedPassKind {
    Draw(Py<PythonGraphicsKernel>),
    Dispatch(Py<PythonComputeKernel>),
    CopyOrMipChainFill,
}

/// One recorded pass: the wire entry to send, what it runs, and what it holds
/// until the list runs.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    expect(dead_code, reason = "only the Linux and macOS builds record passes")
)]
pub(super) struct RecordedPass {
    pub(super) kind: RecordedPassKind,
    pub(super) wire_entry: Py<PyDict>,
    /// Ordered when the list runs, not when it records: torch can write
    /// between the two.
    pub(super) bound_surface_handles: Vec<Py<PythonGpuSurfaceHandle>>,
    /// The targets, geometry buffers and copy sides the entry names by id,
    /// held until the list runs or is discarded: a buffer whose last
    /// reference went would otherwise be released in the parent before the
    /// list names it.
    #[expect(dead_code, reason = "held for its references, never read")]
    held_until_the_list_runs: Vec<Py<PyAny>>,
}

/// How long a pass list the parent ran took, as its reply says, and its round
/// trip as this helper timed it, in milliseconds: the parent's decode,
/// resolution and CPU time up to the submission, its wait on the GPU, and its
/// whole handling, with when this helper sent it; the list's number, and the
/// GPU times of the helper's earlier lists found complete since its last
/// reply. A time the reply leaves out is `None`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PassListTimesTheParentReplied {
    pub(crate) batch_number: Option<u64>,
    pub(crate) gpu_times_of_completed_batches: Vec<PythonPassListGpuTimes>,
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

/// When a list's request left for the parent and its reply came back, in
/// nanoseconds on the engine's monotonic clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExchangedNs {
    pub(crate) sent: u64,
    pub(crate) returned: u64,
}

impl PassListTimesTheParentReplied {
    /// The times of a list with nothing to run, which never reaches the
    /// parent.
    fn of_an_empty_list() -> Self {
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

/// What a list has recorded, and where its scope stands.
#[derive(Default)]
pub(super) struct PassListRecording {
    /// One entry per pass, in the order they will run.
    passes: Vec<RecordedPass>,
    /// Set on leaving the scope, however it was left. A list is not reusable.
    closed: bool,
    /// When `__enter__` opened the scope, for how long the list took to build;
    /// a list nobody entered would collect passes no `__exit__` ever sends.
    entered_at: Option<std::time::Instant>,
    /// How long the list took to build, from `__enter__` to its request
    /// leaving for the parent, set once the scope is left.
    building_ms: Option<f64>,
    /// How long the list took, set once it has run.
    times: PassListTimesTheParentReplied,
    /// The textures the engine holds for the list, in the order declared.
    held_by_the_engine: Vec<TextureTheEngineHoldsForAList>,
    /// The frame the list published for each node output pool it exported
    /// through, by the pool's key, once it has run.
    exported_frames: Vec<(String, Py<PythonGpuSurfaceHandle>)>,
}

/// A frame's GPU work recorded as one list: draws, dispatches, copies and
/// mip-chain fills in the order they are added, declared to the engine as a
/// one-shot frame program, which it runs once and keeps nothing of: one
/// request and one submission. A later pass reads what an earlier one wrote.
///
/// Leaving the scope normally runs the list; leaving it by a raise runs
/// nothing, because half a frame is not what the author wrote.
///
/// A list holding a draw returns once the engine's queue has it, not once the
/// GPU has run it: every reader of what it writes, a later list, a readback,
/// another process, is ordered after its writes complete. Any other list
/// returns once its work is done, so a dispatch's or a copy's writes are
/// visible when the scope is left. A list's GPU times arrive, pass by pass and
/// by name, with a later list's reply, in `gpu_times_of_completed_batches`,
/// named by this list's `batch_number`. A frame past the project's budget of
/// frames in flight raises `FrameDroppedAtTheFramesInFlightBudget` here.
#[pyclass(name = "PassList", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonPassList {
    /// `None` means this helper was started without its GPU channels.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    pub(super) recording: Mutex<PassListRecording>,
    /// What tells the textures this list declares from another list's.
    identity: PassListIdentity,
}

impl PythonPassList {
    /// A list of no passes, sent through `helper_process_exchange_client`.
    pub(super) fn new(
        helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> Self {
        Self {
            helper_process_exchange_client,
            recording: Mutex::default(),
            identity: PassListIdentity::of_a_new_list(),
        }
    }
}

/// Why a pass added to a list that has already run is refused.
const THIS_LIST_HAS_ALREADY_RUN: &str =
    "this pass list has already run; open a new `pass_list()` scope for the next frame";

/// Why a pass added to a list nobody entered is refused.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const THIS_LIST_WAS_NEVER_ENTERED: &str = "this pass list was never entered, so nothing would \
     ever run it; use it as `with ctx.gpu_limited_access.pass_list() as frame:`";

impl PassListRecording {
    /// Refuse adding to a list that has run, or that nobody entered.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn refuse_unless_open(&self) -> PyResult<()> {
        if self.closed {
            return Err(PyRuntimeError::new_err(THIS_LIST_HAS_ALREADY_RUN));
        }
        if self.entered_at.is_none() {
            return Err(PyRuntimeError::new_err(THIS_LIST_WAS_NEVER_ENTERED));
        }
        Ok(())
    }
}

#[pymethods]
impl PythonPassList {
    fn __enter__(python_self: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        {
            let mut recording = python_self.recording.lock();
            if recording.closed {
                return Err(PyRuntimeError::new_err(THIS_LIST_HAS_ALREADY_RUN));
            }
            if recording.entered_at.is_some() {
                // An inner scope's exit would run the outer scope's passes,
                // which the outer scope could then no longer discard.
                return Err(PyRuntimeError::new_err(
                    "this pass list is already entered; a list is one `with` scope, so open a \
                     new `pass_list()` for a second",
                ));
            }
            recording.entered_at = Some(std::time::Instant::now());
        }
        Ok(python_self)
    }

    /// Run everything recorded, unless the block was left by a raise.
    ///
    /// Returns `False` always: discarding the list never suppresses the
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
        let recorded = {
            let mut recording = self.recording.lock();
            recording.closed = true;
            std::mem::take(&mut recording.passes)
        };
        if left_by_a_raise {
            return Ok(false);
        }
        let times = if recorded.is_empty() {
            PassListTimesTheParentReplied::of_an_empty_list()
        } else {
            self.run(python, recorded)?
        };
        let mut recording = self.recording.lock();
        let built_at = times.sent_at.unwrap_or_else(std::time::Instant::now);
        recording.building_ms = recording
            .entered_at
            .map(|entered_at| milliseconds_between(entered_at, built_at));
        recording.times = times;
        Ok(false)
    }

    /// The number this list is counted under among the lists this helper
    /// sent, which the GPU times of a later list name it by. `None` until the
    /// list has run, for a list with nothing to run, or after a raise
    /// discarded it.
    #[getter]
    fn batch_number(&self) -> Option<u64> {
        self.recording.lock().times.batch_number
    }

    /// The GPU times of this helper's earlier lists found complete since the
    /// last list's reply, each named by its `batch_number`; a list's own
    /// arrive with a later list's reply. Empty until the list has run, or
    /// after a raise discarded it.
    #[getter]
    fn gpu_times_of_completed_batches(&self) -> Vec<PythonPassListGpuTimes> {
        self.recording
            .lock()
            .times
            .gpu_times_of_completed_batches
            .clone()
    }

    /// How long the engine's CPU spent on this list until it handed the
    /// recording to the queue, recording included, in milliseconds. `None`
    /// until the list has run, or after a raise discarded it.
    #[getter]
    fn cpu_ms_through_the_submit(&self) -> Option<f64> {
        self.recording.lock().times.cpu_ms_through_the_submit
    }

    /// How long the engine's reply waited on the GPU after handing this list
    /// to the queue, in milliseconds: next to nothing for a list answered at
    /// its submit, and the GPU's own execution and whatever its queue held
    /// ahead of the list for one answered once its work is done. `None` until
    /// the list has run, or after a raise discarded it.
    #[getter]
    fn gpu_wait_ms(&self) -> Option<f64> {
        self.recording.lock().times.gpu_wait_ms
    }

    /// How long this list took to build, from entering the scope to its
    /// request leaving for the engine, in milliseconds. `None` until the list
    /// has run, or after a raise discarded it.
    #[getter]
    fn building_ms(&self) -> Option<f64> {
        self.recording.lock().building_ms
    }

    /// How long the engine took to decode this list's parsed request into its
    /// typed op, in milliseconds; parsing the bytes is on the wire. `None`
    /// until the list has run, or after a raise discarded it.
    #[getter]
    fn parent_decode_ms(&self) -> Option<f64> {
        self.recording.lock().times.parent_decode_ms
    }

    /// How long the engine took to resolve this list's kernels, bindings,
    /// geometry, targets and copies before recording it, in milliseconds.
    /// `None` until the list has run, or after a raise discarded it.
    #[getter]
    fn binding_resolution_ms(&self) -> Option<f64> {
        self.recording.lock().times.binding_resolution_ms
    }

    /// How long this list spent on the wire and in hand-offs, in
    /// milliseconds: its round trip less the engine's handling of it. `None`
    /// until the list has run, or after a raise discarded it.
    #[getter]
    fn wire_ms(&self) -> Option<f64> {
        self.recording.lock().times.wire_ms()
    }

    /// When this list's request left for the engine, in nanoseconds on the
    /// engine's monotonic clock, as `monotonic_now_ns()` reads it. `None` until
    /// the list has run, for a list with nothing to run, or after a raise
    /// discarded it.
    #[getter]
    fn sent_ns(&self) -> Option<u64> {
        Some(self.recording.lock().times.exchanged_ns?.sent)
    }

    /// When this list's reply came back from the engine, on the clock
    /// `sent_ns` reads. `None` as `sent_ns` is.
    #[getter]
    fn returned_ns(&self) -> Option<u64> {
        Some(self.recording.lock().times.exchanged_ns?.returned)
    }

    /// How long the engine spent on this list outside its decode, resolution,
    /// recording and wait on the GPU, in milliseconds. `None` until the list
    /// has run, or after a raise discarded it.
    #[getter]
    fn parent_other_ms(&self) -> Option<f64> {
        self.recording.lock().times.parent_other_ms()
    }

    /// The texture this list exports through `ring`, a node's output ring,
    /// of `width` by `height` in the ring's format and usage: passed to the
    /// list's draws, dispatches and copies as a surface handle is. The engine
    /// picks the ring's slot as it runs the list, as the ring's
    /// `next_texture_for_this_frame` would, and `exported(ring)` answers the
    /// frame it published once the scope is left. A list whose ring finds
    /// every slot held by a consumer is dropped, as a frame past the
    /// project's budget is.
    fn export(
        &self,
        python: Python<'_>,
        ring: &Bound<'_, PyAny>,
        width: u32,
        height: u32,
    ) -> PyResult<PythonPassListTexture> {
        let exported_through = ExportedThroughAPool {
            output_pool_key: ring.getattr("output_pool_key")?.extract()?,
            rotation_depth: ring.getattr("depth")?.extract()?,
        };
        let declared = DeclaredTextureOfAList {
            width,
            height,
            format: ring.getattr("texture_format")?.extract()?,
            usage: ring.getattr("texture_usage")?.extract()?,
        };
        self.hold(TextureTheEngineHoldsForAList::exported(
            python,
            self.identity,
            exported_through,
            declared,
        )?)
    }

    /// A texture the engine holds for this node's lists under `name`, of
    /// `width` by `height` in `format` and `usage`, which a pass of a list
    /// writes and a later pass of it reads: allocated the first frame that
    /// names it, kept while its shape holds, and allocated again when it
    /// changes. Two names are two textures.
    #[pyo3(signature = (name, width, height, format, usage))]
    fn transient(
        &self,
        python: Python<'_>,
        name: &str,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<PythonPassListTexture> {
        self.hold(TextureTheEngineHoldsForAList::held_under_a_name(
            python,
            self.identity,
            name,
            None,
            DeclaredTextureOfAList {
                width,
                height,
                format: format.to_owned(),
                usage,
            },
        )?)
    }

    /// The two textures of the temporal history the engine holds for this
    /// node's lists under `name`, of `width` by `height` in `format` and
    /// `usage`, as `(previous, current)`: this frame writes `current` and
    /// reads `previous`, which the frame before wrote and the first frame
    /// finds holding nothing. The two flip once a list naming them is
    /// submitted.
    #[pyo3(signature = (name, width, height, format, usage))]
    fn temporal_history(
        &self,
        python: Python<'_>,
        name: &str,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<(PythonPassListTexture, PythonPassListTexture)> {
        let declared = DeclaredTextureOfAList {
            width,
            height,
            format: format.to_owned(),
            usage,
        };
        let hold_the_view = |view| {
            self.hold(TextureTheEngineHoldsForAList::held_under_a_name(
                python,
                self.identity,
                name,
                Some(view),
                declared.clone(),
            )?)
        };
        Ok((
            hold_the_view(TemporalHistoryView::Previous)?,
            hold_the_view(TemporalHistoryView::Current)?,
        ))
    }

    /// The frame this list published for the texture it exported through
    /// `ring`, to write to an output pin; raises before the list has run,
    /// and for a ring the list exported nothing through.
    fn exported(
        &self,
        python: Python<'_>,
        ring: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PythonGpuSurfaceHandle>> {
        let output_pool_key: String = ring.getattr("output_pool_key")?.extract()?;
        let recording = self.recording.lock();
        if !recording.closed {
            return Err(PyRuntimeError::new_err(
                "this pass list has not run yet; the frame it exports is published once its \
                 `with` scope is left",
            ));
        }
        recording
            .exported_frames
            .iter()
            .find(|(exported_through, _)| *exported_through == output_pool_key)
            .map(|(_, frame)| frame.clone_ref(python))
            .ok_or_else(|| {
                PyRuntimeError::new_err(format!(
                    "this pass list exported nothing through the ring of pool \
                     {output_pool_key:?}; a list exports through a ring it passed to \
                     `export()` and drew, dispatched or copied into"
                ))
            })
    }

    /// Add a copy of `source`'s pixels into `destination` to this list, run
    /// after every pass added before it and before every pass added after: a
    /// copy of one format and extent, converting and scaling nothing, whose
    /// source may be a surface an earlier pass of the list writes. Each takes
    /// a surface handle or its id. `name` is what the copy reports its GPU
    /// time under.
    #[pyo3(signature = (source, destination, name = None))]
    fn copy(
        &self,
        python: Python<'_>,
        source: &Bound<'_, PyAny>,
        destination: &Bound<'_, PyAny>,
        name: Option<&str>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let source_surface_id = bound_surface_id("the copy's source", source)?;
            let destination_surface_id = bound_surface_id("the copy's destination", destination)?;
            let wire_entry =
                copy_pass_wire_entry(python, &source_surface_id, &destination_surface_id, name)?;
            self.record(RecordedPass {
                kind: RecordedPassKind::CopyOrMipChainFill,
                wire_entry: wire_entry.unbind(),
                bound_surface_handles: Vec::new(),
                held_until_the_list_runs: vec![
                    source.clone().unbind(),
                    destination.clone().unbind(),
                ],
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, source, destination, name);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }

    /// Add the fill of `texture`'s mip chain to this list: every level below
    /// level 0 filled from level 0, after every pass added before it, so a
    /// draw into level 0 earlier in the list is what the chain is filled from.
    /// `name` is what the fill reports its GPU time under.
    #[pyo3(signature = (texture, name = None))]
    fn fill_mip_chain(
        &self,
        python: Python<'_>,
        texture: &Bound<'_, PythonGpuSurfaceHandle>,
        name: Option<&str>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let surface_id = texture.get().surface_id()?;
            let wire_entry = mip_chain_fill_pass_wire_entry(python, &surface_id, name)?;
            self.record(RecordedPass {
                kind: RecordedPassKind::CopyOrMipChainFill,
                wire_entry: wire_entry.unbind(),
                bound_surface_handles: Vec::new(),
                held_until_the_list_runs: vec![texture.clone().into_any().unbind()],
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, texture, name);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }

    /// Add a dispatch of `kernel` to this list; it takes what
    /// `kernel.dispatch()` takes, and is checked here, so a binding the
    /// shader does not declare or a wrong push-constant size refuses at this
    /// line rather than when the scope closes. `name` is what the dispatch
    /// reports its GPU time under.
    #[pyo3(signature = (kernel, bindings, group_count, push_constants = None, name = None))]
    fn dispatch(
        &self,
        python: Python<'_>,
        kernel: &Bound<'_, PythonComputeKernel>,
        bindings: &Bound<'_, PyDict>,
        group_count: (u32, u32, u32),
        push_constants: Option<&[u8]>,
        name: Option<&str>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            // Scope state first, and the lock dropped before validation, which
            // calls back into the interpreter over caller-supplied objects.
            self.recording.lock().refuse_unless_open()?;
            kernel.get().refuse_if_released()?;
            let (wire_bindings, push_constants_hex) =
                kernel
                    .get()
                    .validated_wire_dispatch(python, bindings, push_constants)?;
            let wire_entry = dispatch_pass_wire_entry(
                python,
                &kernel.get().kernel_id,
                wire_bindings.as_any(),
                &push_constants_hex,
                group_count,
                name,
            )?;
            self.record(RecordedPass {
                kind: RecordedPassKind::Dispatch(kernel.clone().unbind()),
                wire_entry: wire_entry.unbind(),
                bound_surface_handles: bound_surface_handles(bindings),
                held_until_the_list_runs: Vec::new(),
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, kernel, bindings, group_count, push_constants, name);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }

    /// Add a draw of `kernel` to this list; it takes what `kernel.draw()`
    /// takes, and is checked here, so a mistake refuses at this line rather
    /// than when the scope closes. `name` is what the draw reports its GPU
    /// time under.
    ///
    /// One kernel may be drawn up to eight times in one list, each draw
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
        name = None,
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
        name: Option<&str>,
    ) -> PyResult<()> {
        // Taken into a list once, so the targets validated are the targets
        // held, even when the caller passed an iterator.
        let color_targets = PyList::new(
            python,
            color_targets.try_iter()?.collect::<PyResult<Vec<_>>>()?,
        )?;
        let held_until_the_list_runs: Vec<Py<PyAny>> = color_targets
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
            if let Some(name) = name {
                wire_entry.set_item("name", name)?;
            }
            let draws_of_this_kernel = self
                .recording
                .lock()
                .passes
                .iter()
                .filter(|already| {
                    matches!(
                        &already.kind,
                        RecordedPassKind::Draw(drawn)
                            if drawn.get().kernel_id == kernel.get().kernel_id
                    )
                })
                .count();
            if draws_of_this_kernel >= DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH as usize {
                return Err(PyValueError::new_err(format!(
                    "this kernel is already drawn {draws_of_this_kernel} times in this pass \
                     list, the most one list draws a kernel. Draw it again in a second list"
                )));
            }
            self.record(RecordedPass {
                kind: RecordedPassKind::Draw(kernel.clone().unbind()),
                wire_entry: wire_entry.unbind(),
                bound_surface_handles: bound_surface_handles(bindings),
                held_until_the_list_runs,
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, kernel, call, name, held_until_the_list_runs);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

/// What a frame program's declaration recorded through a list: each pass,
/// in order, and the textures the engine holds for it.
pub(super) struct RecordedForAFrameProgram {
    pub(super) passes: Vec<RecordedPass>,
    pub(super) held_by_the_engine: Vec<TextureTheEngineHoldsForAList>,
}

impl PythonPassList {
    /// A list a frame program's declaration records its passes through, open
    /// as an entered scope is, sent through `helper_process_exchange_client`.
    pub(super) fn recording_a_frame_program_declaration(
        helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> Self {
        let list = Self::new(helper_process_exchange_client);
        list.recording.lock().entered_at = Some(std::time::Instant::now());
        list
    }

    /// How many passes the list has recorded.
    pub(super) fn passes_recorded(&self) -> usize {
        self.recording.lock().passes.len()
    }

    /// The wire entry of the pass recorded last; `None` before any.
    pub(super) fn wire_entry_of_the_last_pass<'py>(
        &self,
        python: Python<'py>,
    ) -> Option<Bound<'py, PyDict>> {
        self.recording
            .lock()
            .passes
            .last()
            .map(|pass| pass.wire_entry.bind(python).clone())
    }

    /// Drop the pass recorded last, which a frame program's declaration
    /// refused once the list had recorded it.
    pub(super) fn forget_the_last_pass(&self) {
        let forgotten = self.recording.lock().passes.pop();
        drop(forgotten);
    }

    /// The wire resource of the texture the engine holds for the list that
    /// its passes name by `stand_in`; `None` for one the list does not hold.
    pub(super) fn resource_held_as<'py>(
        &self,
        python: Python<'py>,
        stand_in: &str,
    ) -> Option<Bound<'py, PyDict>> {
        self.recording
            .lock()
            .held_by_the_engine
            .iter()
            .find(|held| held.stand_in == stand_in)
            .map(|held| held.resource.bind(python).clone())
    }

    /// What the list names the imported slot `name` of a frame program by: a
    /// frame a tick names, of `kind`, `format`, `usage` and `shape`.
    pub(super) fn hold_an_imported_slot(
        &self,
        python: Python<'_>,
        name: &str,
        kind: &str,
        format: &str,
        usage: Vec<String>,
        shape: Vec<u64>,
    ) -> PyResult<PythonPassListTexture> {
        self.hold(TextureTheEngineHoldsForAList::imported_slot(
            python,
            self.identity,
            name,
            kind,
            format,
            usage,
            shape,
        )?)
    }

    /// Close the list and take everything it recorded, for a frame program's
    /// declaration.
    pub(super) fn take_for_a_frame_program(&self) -> RecordedForAFrameProgram {
        let mut recording = self.recording.lock();
        recording.closed = true;
        let passes = std::mem::take(&mut recording.passes);
        let held_by_the_engine = std::mem::take(&mut recording.held_by_the_engine);
        drop(recording);
        RecordedForAFrameProgram {
            passes,
            held_by_the_engine,
        }
    }

    /// Hold `texture` for the list, answering what its passes name it by; one
    /// declared again of the same shape is the one already held, and one of
    /// another shape is refused.
    fn hold(&self, texture: TextureTheEngineHoldsForAList) -> PyResult<PythonPassListTexture> {
        let mut recording = self.recording.lock();
        if recording.closed {
            return Err(PyRuntimeError::new_err(THIS_LIST_HAS_ALREADY_RUN));
        }
        if let Some(held) = recording
            .held_by_the_engine
            .iter()
            .find(|held| held.stand_in == texture.stand_in)
        {
            if !held.is_declared_as(&texture) {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "{} is already named in this list with another extent, format, usage, kind \
                     or shape{}; a list names each texture of one shape",
                    texture.stand_in,
                    held.both_shapes_where_they_differ(&texture)
                )));
            }
            return Ok(held.as_named_in_the_list());
        }
        let named = texture.as_named_in_the_list();
        recording.held_by_the_engine.push(texture);
        Ok(named)
    }

    /// Add `pass`, refused when the list has run or was never entered:
    /// checked again here, since validating it ran user code, and another
    /// thread may have left the scope meanwhile.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn record(&self, pass: RecordedPass) -> PyResult<()> {
        let mut recording = self.recording.lock();
        recording.refuse_unless_open()?;
        recording.passes.push(pass);
        Ok(())
    }

    /// Send everything recorded as one op, handing back what its reply says.
    fn run(
        &self,
        python: Python<'_>,
        recorded: Vec<RecordedPass>,
    ) -> PyResult<PassListTimesTheParentReplied> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            refuse_any_released_kernel(&recorded)?;
            order_every_tensor_write_ahead_of_the_passes(python, &recorded)?;
            let passes = wire_entries_of(python, &recorded);
            let held_by_the_engine = std::mem::take(&mut self.recording.lock().held_by_the_engine);
            let named_by_the_engine = named_by_the_engine(python, &held_by_the_engine);
            let (mut replied, exported) =
                exchange_client.declare_frame_program(python, &passes, &named_by_the_engine)?;
            let mut exported_frames = Vec::with_capacity(exported.len());
            for frame in exported {
                let Some((held, exported_through)) = held_by_the_engine
                    .iter()
                    .find(|held| held.stand_in == frame.stand_in)
                    .and_then(|held| {
                        held.exported_through
                            .as_ref()
                            .map(|exported_through| (held, exported_through))
                    })
                else {
                    return Err(PyRuntimeError::new_err(format!(
                        "the parent's reply names an exported frame for {}, which this list \
                         exported nothing through",
                        frame.stand_in
                    )));
                };
                let handle = super::gpu_context::handle_of_a_frame_a_list_exported(
                    exchange_client,
                    python,
                    &held.declared,
                    exported_through,
                    &frame.reply,
                )?;
                exported_frames.push((
                    exported_through.output_pool_key.clone(),
                    Py::new(python, handle)?,
                ));
            }
            self.recording.lock().exported_frames = exported_frames;
            replied.gpu_times_of_completed_batches =
                exchange_client.gpu_times_kept_then(replied.gpu_times_of_completed_batches);
            return Ok(replied);
        }
        let _ = (python, recorded);
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// Refuse `passes` where a dispatch among them names a kernel released
/// since it was recorded.
pub(super) fn refuse_any_released_kernel(passes: &[RecordedPass]) -> PyResult<()> {
    for pass in passes {
        if let RecordedPassKind::Dispatch(kernel) = &pass.kind {
            kernel.get().refuse_if_released()?;
        }
    }
    Ok(())
}

/// Order every write a tensor library made to a surface `passes` bind ahead
/// of the passes reading it, as each run of them does: a library can write
/// between the recording and every run.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn order_every_tensor_write_ahead_of_the_passes(
    python: Python<'_>,
    passes: &[RecordedPass],
) -> PyResult<()> {
    for pass in passes {
        order_tensor_device_writes_ahead_of_the_kernel(python, &pass.bound_surface_handles)?;
    }
    Ok(())
}

/// The wire entry of each of `passes`, in order.
pub(super) fn wire_entries_of<'py>(
    python: Python<'py>,
    passes: &[RecordedPass],
) -> Vec<Bound<'py, PyDict>> {
    passes
        .iter()
        .map(|pass| pass.wire_entry.bind(python).clone())
        .collect()
}

/// Each texture of `held_by_the_engine` by the stand-in its passes name it
/// by, with the resource the wire names it as.
pub(super) fn named_by_the_engine<'py>(
    python: Python<'py>,
    held_by_the_engine: &[TextureTheEngineHoldsForAList],
) -> Vec<(String, Bound<'py, PyDict>)> {
    held_by_the_engine
        .iter()
        .map(|held| (held.stand_in.clone(), held.resource.bind(python).clone()))
        .collect()
}

/// The milliseconds from `earlier` to `later`.
fn milliseconds_between(earlier: std::time::Instant, later: std::time::Instant) -> f64 {
    later.saturating_duration_since(earlier).as_secs_f64() * 1000.0
}
