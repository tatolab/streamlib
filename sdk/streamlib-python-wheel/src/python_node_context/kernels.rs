// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use pyo3::create_exception;
use pyo3::exceptions::PyRuntimeError;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::types::PyList;

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGraphicsDraw, HelperProcessGraphicsDrawIndices,
};

use super::geometry_buffer::PythonGeometryBuffer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::kernel_wire_encoding::{
    encode_lowercase_hex, index_type_to_wire, require_declared_push_constant_size,
    supplied_kernel_bindings_to_wire,
};
use super::{gpu_unreachable_from_a_helper_process_error, left_by_a_propagating_exception};

/// One binding of a registered kernel as reflection found it: the shaders'
/// name and the wire spelling of its kind.
///
/// One type for all three pipeline kinds, because a register response carries
/// the same two fields whichever op asked for it.
pub(crate) struct ReflectedKernelBinding {
    pub(crate) name: String,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(crate) kind: String,
}

/// The shaders' own names for a kernel's bindings, in slot order.
pub(super) fn reflected_binding_names(reflected: &[ReflectedKernelBinding]) -> Vec<String> {
    reflected
        .iter()
        .map(|binding| binding.name.clone())
        .collect()
}

create_exception!(
    tatolab.runtime._engine,
    ComputeKernelReleased,
    PyRuntimeError,
    "The compute kernel was released: its `close()` ran, so it dispatches nothing."
);

/// A compute kernel the engine built and holds, dispatched by name.
///
/// Built in a node's body or in a computed value's build, dispatched per
/// frame. No kernel handle string, fence, timeline or slot number reaches
/// Python — the object is the handle. `close()` releases the engine's kernel,
/// and dropping the object releases it if nothing closed it first.
///
/// Defined on every platform so the stub's surface is honest everywhere;
/// off Linux it is unconstructible, because `create_compute_kernel` refuses
/// before reaching it.
#[pyclass(name = "ComputeKernel", module = "tatolab.stream", frozen)]
pub(crate) struct PythonComputeKernel {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) kernel_id: String,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) push_constant_size: u32,
    /// The caller supplies surfaces by name; which kind each name is, is the
    /// shader's to say, so it is carried rather than guessed per dispatch.
    pub(super) reflected_binding_kinds: Vec<ReflectedKernelBinding>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
    /// Whether this kernel's registration was handed back, by `close()` or by
    /// the drop; set once, so the engine is released at most once.
    released: AtomicBool,
}

impl PythonComputeKernel {
    /// The kernel the engine registered under `kernel_id`, held until it is
    /// closed or dropped.
    pub(super) fn registered(
        kernel_id: String,
        push_constant_size: u32,
        reflected_binding_kinds: Vec<ReflectedKernelBinding>,
        helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
    ) -> Self {
        Self {
            kernel_id,
            push_constant_size,
            reflected_binding_kinds,
            helper_process_exchange_client,
            released: AtomicBool::new(false),
        }
    }

    /// Hand the kernel's registration back to the engine, unless it already
    /// was.
    fn release_once(&self, python: Python<'_>) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.helper_process_exchange_client
            .release_compute_kernel(python, &self.kernel_id);
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = python;
    }

    /// Refuse a kernel whose registration was handed back.
    fn refuse_if_released(&self) -> PyResult<()> {
        if self.released.load(Ordering::Acquire) {
            return Err(ComputeKernelReleased::new_err(
                "this compute kernel was closed, so the engine no longer holds it; dispatch the \
                 kernel that replaced it, or create a new one",
            ));
        }
        Ok(())
    }
}

impl Drop for PythonComputeKernel {
    /// A kernel nothing closed is released when the last reference to it goes.
    fn drop(&mut self) {
        if self.released.load(Ordering::Acquire) {
            return;
        }
        Python::attach(|python| self.release_once(python));
    }
}

#[pymethods]
impl PythonComputeKernel {
    /// The shader's own names for this kernel's bindings, in slot order.
    #[getter]
    fn binding_names(&self) -> Vec<String> {
        reflected_binding_names(&self.reflected_binding_kinds)
    }

    /// Release the engine's kernel; its pipeline goes once no other kernel
    /// built from the same shader holds it. A node's scope closes a kernel a
    /// build replaced. A dispatch after this raises `ComputeKernelReleased`;
    /// closing again does nothing.
    fn close(&self, python: Python<'_>) {
        self.release_once(python);
    }

    /// Dispatch this kernel, binding each of the shader's declared resources
    /// by name.
    ///
    /// Bindings never persist on the kernel, so every dispatch supplies all of
    /// them: there is no implicit default and no value carried over from the
    /// previous frame. Returns when the GPU work has retired and the writes
    /// are visible.
    #[pyo3(signature = (bindings, group_count, push_constants = None))]
    fn dispatch(
        &self,
        python: Python<'_>,
        bindings: &Bound<'_, PyDict>,
        group_count: (u32, u32, u32),
        push_constants: Option<&[u8]>,
    ) -> PyResult<()> {
        self.refuse_if_released()?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let (wire_bindings, push_constants_hex) =
                self.validated_wire_dispatch(python, bindings, push_constants)?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            order_tensor_device_writes_ahead_of_the_kernel(
                python,
                &bound_surface_handles(bindings),
            )?;
            self.helper_process_exchange_client.run_compute_kernel(
                python,
                &self.kernel_id,
                wire_bindings.as_any(),
                &push_constants_hex,
                group_count,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, bindings, group_count, push_constants);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

impl PythonComputeKernel {
    /// This dispatch's bindings as the wire carries them, plus its
    /// hex-encoded push constants.
    ///
    /// Shared by the two entry points a dispatch has — on its own, and inside
    /// a batch — so a mistake is refused identically either way, in the
    /// caller's own stack rather than a round trip later.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn validated_wire_dispatch<'py>(
        &self,
        python: Python<'py>,
        bindings: &Bound<'py, PyDict>,
        push_constants: Option<&[u8]>,
    ) -> PyResult<(Bound<'py, PyList>, String)> {
        let push_constants = push_constants.unwrap_or_default();
        require_declared_push_constant_size(self.push_constant_size, push_constants)?;
        let wire_bindings = supplied_kernel_bindings_to_wire(
            python,
            &self.reflected_binding_kinds,
            bindings,
            "target_id",
        )?;
        Ok((wire_bindings, encode_lowercase_hex(push_constants)))
    }
}

/// One recorded dispatch: the wire entry to send, and the kernel it names.
struct RecordedKernelDispatch {
    /// Kept beside the entry rather than read back out of it, so refusing a
    /// repeated kernel cannot drift from the entry it refuses against; held
    /// so the kernel cannot be released by its last reference going before
    /// the batch runs, and checked again when it runs.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    kernel: Py<PythonComputeKernel>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    wire_entry: Py<PyDict>,
    /// Ordered when the batch runs, not when it records: torch can write
    /// between the two.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    bound_surface_handles: Vec<Py<PythonGpuSurfaceHandle>>,
}

/// What a batch has accumulated, and where its scope stands.
#[derive(Default)]
pub(super) struct KernelDispatchBatchRecording {
    /// One entry per `dispatch()`, in the order they will run.
    dispatches: Vec<RecordedKernelDispatch>,
    /// Set by `__enter__`. Dispatching into a batch that was never entered
    /// would accumulate work no `__exit__` will ever send — the silently
    /// discarded GPU work the ADR rejected an explicit `publish()` over.
    entered: bool,
    /// Set on leaving the scope, however it was left. A batch is not
    /// reusable: the dispatches it holds have already run.
    closed: bool,
}

/// Several dispatches recorded as one: one submission, one stall.
///
/// A two-pass filter dispatching on its own pays the round trip, the
/// submission and the fence wait twice; inside this scope it pays each once.
/// Leaving the scope normally runs the batch — leaving it by a raise runs
/// nothing, because half of a multi-pass filter is not what the author wrote,
/// and publishing a half-processed frame surfaces as corrupt pixels somewhere
/// downstream rather than at the `raise`.
///
/// Nothing about the synchronous contract changes: the scope returns when the
/// GPU work has retired and the writes are visible, and no fence or timeline
/// value reaches Python.
#[pyclass(name = "KernelDispatchBatch", module = "tatolab.stream", frozen)]
pub(crate) struct PythonKernelDispatchBatch {
    /// `None` means this helper was started without its GPU channels.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    pub(super) recording: Mutex<KernelDispatchBatchRecording>,
}

#[pymethods]
impl PythonKernelDispatchBatch {
    fn __enter__(python_self: PyRef<'_, Self>) -> PyRef<'_, Self> {
        python_self.recording.lock().entered = true;
        python_self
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
        let recorded = {
            let mut recording = self.recording.lock();
            recording.closed = true;
            std::mem::take(&mut recording.dispatches)
        };
        if left_by_a_raise || recorded.is_empty() {
            return Ok(false);
        }
        self.run(python, recorded)?;
        Ok(false)
    }

    /// Add a dispatch to this batch.
    ///
    /// The receiver is explicit because a batch dispatches several kernels;
    /// `kernel.dispatch(...)` names its own. Bindings are checked here, so a
    /// name the shader does not declare or a wrong push-constant size refuses
    /// at this line rather than when the scope closes.
    ///
    /// One kernel may appear only once per batch: a recording binds a kernel
    /// through one descriptor set, so binding it again would hand its earlier
    /// dispatch these bindings.
    #[pyo3(signature = (kernel, bindings, group_count, push_constants = None))]
    fn dispatch(
        &self,
        python: Python<'_>,
        kernel: &Bound<'_, PythonComputeKernel>,
        bindings: &Bound<'_, PyDict>,
        group_count: (u32, u32, u32),
        push_constants: Option<&[u8]>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let recorded_kernel = kernel;
            let kernel = recorded_kernel.get();
            // Scope state first, and the lock dropped before validation: a
            // batch nobody entered or already ran collects nothing, so a
            // binding mistake must not mask either — and validation calls back
            // into the interpreter over caller-supplied objects, which is not
            // something to do holding a non-reentrant lock.
            {
                let recording = self.recording.lock();
                if recording.closed {
                    return Err(PyRuntimeError::new_err(
                        "this batch has already run; open a new `kernel_dispatch_batch()` \
                         scope for the next one",
                    ));
                }
                if !recording.entered {
                    return Err(PyRuntimeError::new_err(
                        "this batch was never entered, so nothing would ever run it; use it \
                         as `with ctx.gpu_full_access.kernel_dispatch_batch() as batch:`",
                    ));
                }
            }

            kernel.refuse_if_released()?;
            let (wire_bindings, push_constants_hex) =
                kernel.validated_wire_dispatch(python, bindings, push_constants)?;

            let mut recording = self.recording.lock();
            // Re-checked, not assumed from the first look: validating the
            // bindings ran user code, and CPython can switch threads inside
            // it, so another thread may have left the scope and taken the
            // recorded dispatches meanwhile. Pushing onto a spent batch would
            // return Ok for work that never reaches the GPU.
            if recording.closed {
                return Err(PyRuntimeError::new_err(
                    "this batch has already run; open a new `kernel_dispatch_batch()` scope \
                     for the next one",
                ));
            }
            if let Some(earlier) = recording
                .dispatches
                .iter()
                .position(|already| already.kernel.get().kernel_id == kernel.kernel_id)
            {
                return Err(PyValueError::new_err(format!(
                    "this kernel is already dispatch {earlier} of this batch; a recording \
                     binds a kernel through one descriptor set, so dispatching it again here \
                     would give dispatch {earlier} these bindings. Build a second kernel, or use a second batch"
                )));
            }

            let wire_entry =
                crate::python_helper_process_pixel_exchange::compute_dispatch_wire_entry(
                    python,
                    &kernel.kernel_id,
                    wire_bindings.as_any(),
                    &push_constants_hex,
                    group_count,
                )?;
            recording.dispatches.push(RecordedKernelDispatch {
                kernel: recorded_kernel.clone().unbind(),
                wire_entry: wire_entry.unbind(),
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                bound_surface_handles: bound_surface_handles(bindings),
            });
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, kernel, bindings, group_count, push_constants);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

impl PythonKernelDispatchBatch {
    /// Send everything recorded as one op.
    fn run(&self, python: Python<'_>, recorded: Vec<RecordedKernelDispatch>) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            for entry in &recorded {
                entry.kernel.get().refuse_if_released()?;
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            for entry in &recorded {
                order_tensor_device_writes_ahead_of_the_kernel(
                    python,
                    &entry.bound_surface_handles,
                )?;
            }
            let dispatches = PyList::new(
                python,
                recorded.iter().map(|entry| entry.wire_entry.bind(python)),
            )?;
            return exchange_client.run_compute_kernel_batch(python, dispatches.as_any());
        }
        let _ = (python, recorded);
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// A graphics kernel the engine built and holds, drawn by name.
///
/// Constructed in `setup()` where the capability is Full; drawn per frame in
/// `process()`. No kernel handle string, fence, timeline or descriptor slot
/// number reaches Python — the object is the handle.
///
/// Defined on every platform so the stub's surface is honest everywhere; off
/// Linux it is unconstructible, because `create_graphics_kernel` refuses before
/// reaching it.
#[pyclass(name = "GraphicsKernel", module = "tatolab.stream", frozen)]
pub(crate) struct PythonGraphicsKernel {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) kernel_id: String,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) push_constant_size: u32,
    /// The caller supplies surfaces by name; which kind each name is, is the
    /// shaders' to say, so it is carried rather than guessed per draw.
    pub(super) reflected_binding_kinds: Vec<ReflectedKernelBinding>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

#[pymethods]
impl PythonGraphicsKernel {
    /// The shaders' own names for this kernel's bindings, in slot order.
    #[getter]
    fn binding_names(&self) -> Vec<String> {
        reflected_binding_names(&self.reflected_binding_kinds)
    }

    /// Render one offscreen pass into `color_targets`, binding each of the
    /// shaders' declared resources by name.
    ///
    /// Bindings never persist on the kernel, so every draw supplies all of
    /// them. The pass discards each colour target's previous contents and
    /// starts from transparent black. Returns when the GPU work has retired and
    /// the pixels are visible.
    ///
    /// `vertex_buffers` fills the kernel's vertex input, one geometry buffer
    /// per binding in order. With an `index_buffer` the draw is indexed: it
    /// reads `index_count` indices of `index_type` from `first_index` — all of
    /// them by default — each offset by `vertex_offset`. Without one it reads
    /// `vertex_count` vertices from `first_vertex`.
    ///
    /// A kernel created with a `depth_test` draws against `depth_target`,
    /// which the pass clears first to the far end of the test's range: 1.0,
    /// or 0.0 for `greater` and `greater_or_equal`. With an ordering test
    /// (`less`, `less_or_equal`, `greater`, `greater_or_equal`),
    /// `depth_write` on, opaque colour and shapes at distinct depths, the
    /// shape the test keeps at each pixel wins whatever order the shapes are
    /// drawn in. A kernel created without one takes no `depth_target`.
    #[pyo3(signature = (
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
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the draw the wire carries; a bundle would hide them"
    )]
    fn draw(
        &self,
        python: Python<'_>,
        bindings: &Bound<'_, PyDict>,
        color_targets: &Bound<'_, PyAny>,
        extent: (u32, u32),
        vertex_count: Option<u32>,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
        push_constants: Option<&[u8]>,
        vertex_buffers: Vec<PyRef<'_, PythonGeometryBuffer>>,
        index_buffer: Option<PyRef<'_, PythonGeometryBuffer>>,
        index_type: &str,
        index_count: Option<u32>,
        first_index: u32,
        vertex_offset: i32,
        depth_target: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let vertex_buffer_surface_ids: Vec<String> = vertex_buffers
                .iter()
                .map(|vertex_buffer| vertex_buffer.surface_id.clone())
                .collect();
            let (vertex_count, indices) = match &index_buffer {
                Some(index_buffer) => {
                    if vertex_count.is_some() || first_vertex != 0 {
                        return Err(PyValueError::new_err(
                            "an indexed draw reads `index_count` indices from `first_index`, each \
                             offset by `vertex_offset`; `vertex_count` and `first_vertex` are for a \
                             draw with no index_buffer",
                        ));
                    }
                    let (index_type, index_size) = index_type_to_wire(index_type)?;
                    let index_count = match index_count {
                        Some(index_count) => index_count,
                        None => indices_held_past(
                            index_buffer.byte_size / index_size,
                            first_index,
                            index_type,
                        )?,
                    };
                    (
                        0,
                        Some(HelperProcessGraphicsDrawIndices {
                            index_buffer_surface_id: &index_buffer.surface_id,
                            index_type,
                            index_count,
                            first_index,
                            vertex_offset,
                        }),
                    )
                }
                None => {
                    if index_count.is_some()
                        || first_index != 0
                        || vertex_offset != 0
                        || index_type != DEFAULT_INDEX_TYPE
                    {
                        return Err(PyValueError::new_err(
                            "index_type, index_count, first_index and vertex_offset describe the \
                             indices of an indexed draw, and this draw names no index_buffer",
                        ));
                    }
                    let vertex_count = vertex_count.ok_or_else(|| {
                        PyValueError::new_err(
                            "a draw with no index_buffer reads `vertex_count` vertices; pass it",
                        )
                    })?;
                    (vertex_count, None)
                }
            };
            let push_constants = push_constants.unwrap_or_default();
            require_declared_push_constant_size(self.push_constant_size, push_constants)?;
            let target_surface_ids = PyList::empty(python);
            for (index, target) in color_targets.try_iter()?.enumerate() {
                target_surface_ids.append(bound_surface_id(
                    &format!("colour target {index}"),
                    &target?,
                )?)?;
            }
            let depth_target_surface_id = depth_target
                .map(|target| bound_surface_id("depth target", target))
                .transpose()?;
            if target_surface_ids.len() != 1 {
                return Err(PyValueError::new_err(format!(
                    "this draw names {} colour targets; the pipeline is built for exactly one \
                     colour attachment",
                    target_surface_ids.len()
                )));
            }
            let wire_bindings = supplied_kernel_bindings_to_wire(
                python,
                &self.reflected_binding_kinds,
                bindings,
                "surface_uuid",
            )?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            order_tensor_device_writes_ahead_of_the_kernel(
                python,
                &bound_surface_handles(bindings),
            )?;
            self.helper_process_exchange_client.run_graphics_draw(
                python,
                &HelperProcessGraphicsDraw {
                    kernel_id: &self.kernel_id,
                    bindings: &wire_bindings,
                    color_target_surface_ids: &target_surface_ids,
                    depth_target_surface_id: depth_target_surface_id.as_deref(),
                    push_constants_hex: &encode_lowercase_hex(push_constants),
                    vertex_count,
                    instance_count,
                    first_vertex,
                    first_instance,
                    extent_width: extent.0,
                    extent_height: extent.1,
                    vertex_buffer_surface_ids: &vertex_buffer_surface_ids,
                    indices,
                },
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (
                python,
                bindings,
                color_targets,
                extent,
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
                push_constants,
                vertex_buffers,
                index_buffer,
                index_type,
                index_count,
                first_index,
                vertex_offset,
                depth_target,
            );
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

/// A ray-tracing kernel the engine built and holds, traced by name.
///
/// Constructed in `setup()` where the capability is Full; traced per frame in
/// `process()`. Like the other two kernel objects, nothing about the engine's
/// handle for it reaches Python.
///
/// Defined on every platform so the stub's surface is honest everywhere; off
/// Linux it is unconstructible, because `create_ray_tracing_kernel` refuses
/// before reaching it.
#[pyclass(name = "RayTracingKernel", module = "tatolab.stream", frozen)]
pub(crate) struct PythonRayTracingKernel {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) kernel_id: String,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) push_constant_size: u32,
    /// The caller supplies targets by name; which kind each name is, is the
    /// shaders' to say, and it is also what decides whether a name takes a
    /// surface or an acceleration structure.
    pub(super) reflected_binding_kinds: Vec<ReflectedKernelBinding>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

#[pymethods]
impl PythonRayTracingKernel {
    /// The shaders' own names for this kernel's bindings, in slot order.
    #[getter]
    fn binding_names(&self) -> Vec<String> {
        reflected_binding_names(&self.reflected_binding_kinds)
    }

    /// Trace a `(width, height, depth)` grid of rays, binding each of the
    /// shaders' declared resources by name.
    ///
    /// An `acceleration_structure` binding takes the handle `build_tlas`
    /// returned; every other kind takes a surface. Bindings never persist on
    /// the kernel, so every trace supplies all of them. Returns when the GPU
    /// work has retired and the writes are visible.
    #[pyo3(signature = (bindings, grid, push_constants = None))]
    fn trace(
        &self,
        python: Python<'_>,
        bindings: &Bound<'_, PyDict>,
        grid: (u32, u32, u32),
        push_constants: Option<&[u8]>,
    ) -> PyResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let push_constants = push_constants.unwrap_or_default();
            require_declared_push_constant_size(self.push_constant_size, push_constants)?;
            let wire_bindings = supplied_kernel_bindings_to_wire(
                python,
                &self.reflected_binding_kinds,
                bindings,
                "target_id",
            )?;
            self.helper_process_exchange_client.run_ray_tracing_kernel(
                python,
                &self.kernel_id,
                &wire_bindings,
                &encode_lowercase_hex(push_constants),
                grid,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, bindings, grid, push_constants);
            Err(gpu_unreachable_from_a_helper_process_error())
        }
    }
}

#[pyclass(
    name = "AccelerationStructureHandle",
    module = "tatolab.stream",
    frozen
)]
pub(crate) struct PythonAccelerationStructureHandle {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) acceleration_structure_id: String,
    /// Which of the two builders minted this, so binding a bottom-level
    /// structure at a trace — or instancing a top-level one — refuses in the
    /// caller's own stack.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(super) is_top_level: bool,
    pub(super) structure_label: String,
    /// The release this handle owes the engine, paid on drop. `None` only in
    /// tests, which mint a handle without a parent to hand anything back to.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for PythonAccelerationStructureHandle {
    /// The engine holds a structure's device memory for as long as the handle
    /// naming it lives, which is the lifetime a Rust caller's
    /// `VulkanAccelerationStructure` has. A scene keeps every bottom-level
    /// structure it instances alive, so letting go of a BLAS a live TLAS uses
    /// frees nothing until the TLAS goes too.
    fn drop(&mut self) {
        let Some(exchange_client) = self.helper_process_exchange_client.take() else {
            return;
        };
        Python::attach(|python| {
            exchange_client.release_acceleration_structure(python, &self.acceleration_structure_id);
        });
    }
}

#[pymethods]
impl PythonAccelerationStructureHandle {
    /// The name this structure was built under, as it appears in engine logs.
    #[getter]
    fn label(&self) -> String {
        self.structure_label.clone()
    }
}

/// The surface handles a binding dict binds; an id string or an acceleration
/// structure is not one.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn bound_surface_handles(bindings: &Bound<'_, PyDict>) -> Vec<Py<PythonGpuSurfaceHandle>> {
    bindings
        .values()
        .iter()
        .filter_map(|bound_to| bound_to.extract::<Py<PythonGpuSurfaceHandle>>().ok())
        .collect()
}

/// Order every CUDA or torch-MPS write taken through these handles' tensors
/// ahead of the kernel's Vulkan read — no fence connects torch's queue to the
/// engine.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn order_tensor_device_writes_ahead_of_the_kernel(
    python: Python<'_>,
    bound_surface_handles: &[Py<PythonGpuSurfaceHandle>],
) -> PyResult<()> {
    for bound_surface_handle in bound_surface_handles {
        bound_surface_handle
            .get()
            .order_tensor_device_writes_ahead_of_a_kernel_read(python)?;
    }
    Ok(())
}

/// The surface id a value bound at `name` names.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn bound_surface_id(name: &str, bound_to: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(handle) = bound_to.extract::<PyRef<'_, PythonGpuSurfaceHandle>>() {
        return handle.surface_id();
    }
    bound_to.extract::<String>().map_err(|_| {
        PyTypeError::new_err(format!(
            "binding {name:?} must be a GpuSurfaceHandle or a surface id string"
        ))
    })
}

/// The index type a draw's signature defaults to; a draw with no index buffer
/// refuses any other, since it would name indices it never reads.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const DEFAULT_INDEX_TYPE: &str = "uint32";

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
