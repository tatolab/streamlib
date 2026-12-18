// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pyo3::create_exception;
use pyo3::exceptions::PyRuntimeError;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::types::PyList;

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

use super::geometry_buffer::PythonGeometryBuffer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::gpu_surface_handle::PythonGpuSurfaceHandle;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use super::gpu_unreachable_from_a_helper_process_error;
use super::graphics_draws::GraphicsDrawCall;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::kernel_wire_encoding::{
    WireBindingsOf, encode_lowercase_hex, require_declared_push_constant_size,
    supplied_kernel_bindings_to_wire,
};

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
#[pyclass(name = "ComputeKernel", module = "tatolab.sdk", frozen)]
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
    pub(super) fn refuse_if_released(&self) -> PyResult<()> {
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
    /// previous frame. Returns once the engine's queue has it, every reader
    /// of a texture it writes ordered after the write; one writing a storage
    /// buffer returns once its work is done, so a tensor it wrote is whole.
    ///
    /// A dispatch is a pass list of one: called inside the node's per-frame
    /// function it belongs to that call's frame, so a frame past the project's
    /// budget of frames on the GPU raises
    /// `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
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
            let dispatch = crate::python_helper_process_pixel_exchange::dispatch_pass_wire_entry(
                python,
                &self.kernel_id,
                wire_bindings.as_any(),
                &push_constants_hex,
                group_count,
                None,
            )?;
            self.helper_process_exchange_client
                .run_one_pass(python, &dispatch)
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
    pub(super) fn validated_wire_dispatch<'py>(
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
            WireBindingsOf::Dispatch,
        )?;
        Ok((wire_bindings, encode_lowercase_hex(push_constants)))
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
#[pyclass(name = "GraphicsKernel", module = "tatolab.sdk", frozen)]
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
    /// them. One color target per color attachment format the kernel was
    /// created with, in that order: the fragment output at location N lands in
    /// target N. Each target listed in `keep` is drawn over, keeping what an
    /// earlier draw left in it; every other target starts from transparent
    /// black. Returns once the engine's GPU queue has the draw: every reader of
    /// a target is ordered after its writes complete, and a frame past the
    /// project's budget of frames on the GPU raises
    /// `FrameDroppedAtTheFramesInFlightBudget`.
    ///
    /// `vertex_buffers` fills the kernel's vertex input, one geometry buffer
    /// per binding in order. With an `index_buffer` the draw is indexed: it
    /// reads `index_count` indices of `index_type` from `first_index` — all of
    /// them by default — each offset by `vertex_offset`. Without one it reads
    /// `vertex_count` vertices from `first_vertex`.
    ///
    /// A kernel created with a `depth_test` draws against `depth_target`,
    /// which the pass clears first to the far end of the test's range: 1.0,
    /// or 0.0 for `greater` and `greater_or_equal`. Listed in `keep`, it is
    /// not cleared, so the draw is tested against an earlier draw's depth.
    /// With an ordering test (`less`, `less_or_equal`, `greater`,
    /// `greater_or_equal`), `depth_write` on, opaque color and shapes at
    /// distinct depths, the shape the test keeps at each pixel wins whatever
    /// order the shapes are drawn in. A kernel created without one takes no
    /// `depth_target`.
    ///
    /// `color_target_mip_levels` names, one per color target, the mip level
    /// of a chained target the draw renders into, with `extent` that level's
    /// size; without it every target is drawn at level 0. The draw leaves the
    /// chain's other levels as they were.
    ///
    /// `color_target_array_layers` names, one per color target, the face of
    /// a cube target the draw renders into, 0 to 5 in the order +X, -X, +Y,
    /// -Y, +Z, -Z; without it every target is drawn at layer 0. A target
    /// not in `keep` has only that face cleared, and the draw leaves the
    /// cube's other faces as they were.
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
        keep: Option<&Bound<'_, PyAny>>,
        color_target_mip_levels: Option<Vec<u32>>,
        color_target_array_layers: Option<Vec<u32>>,
    ) -> PyResult<()> {
        let call = GraphicsDrawCall {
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
            keep,
            color_target_mip_levels,
            color_target_array_layers,
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let wire_entry = self.validated_wire_draw(python, &call)?;
            order_tensor_device_writes_ahead_of_the_kernel(
                python,
                &bound_surface_handles(bindings),
            )?;
            // A lone draw hands no times on; the next list hands on these.
            self.helper_process_exchange_client
                .run_one_pass(python, &wire_entry)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (python, call);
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
#[pyclass(name = "RayTracingKernel", module = "tatolab.sdk", frozen)]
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
                WireBindingsOf::Trace,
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

#[pyclass(name = "AccelerationStructureHandle", module = "tatolab.sdk", frozen)]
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
pub(super) fn bound_surface_handles(
    bindings: &Bound<'_, PyDict>,
) -> Vec<Py<PythonGpuSurfaceHandle>> {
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
pub(super) fn order_tensor_device_writes_ahead_of_the_kernel(
    python: Python<'_>,
    bound_surface_handles: &[Py<PythonGpuSurfaceHandle>],
) -> PyResult<()> {
    for bound_surface_handle in bound_surface_handles {
        bound_surface_handle
            .get()
            .order_tensor_device_writes_ahead_of_a_read(python)?;
    }
    Ok(())
}

/// The surface id a value bound at `name` names.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn bound_surface_id(name: &str, bound_to: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(handle) = bound_to.extract::<PyRef<'_, PythonGpuSurfaceHandle>>() {
        return handle.surface_id();
    }
    if let Ok(held) = bound_to.cast::<super::pass_list_textures::PythonPassListTexture>() {
        return Ok(held.get().stand_in.clone());
    }
    bound_to.extract::<String>().map_err(|_| {
        PyTypeError::new_err(format!(
            "binding {name:?} must be a GpuSurfaceHandle, a PassListTexture or a surface id \
             string"
        ))
    })
}
