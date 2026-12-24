// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

mod background_work_reports;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod computed_kernel_tests;
mod format_vocabulary;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program;
mod geometry_buffer;
mod gpu_context;
mod gpu_surface_check_out_lease;
mod gpu_surface_device_tensor_scope;
mod gpu_surface_handle;
mod graphics_draws;
mod graphics_kernel_request;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod graphics_kernel_request_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod kernel_wire_encoding;
mod kernels;
mod link_data_access;
mod pass_list;
mod pass_list_gpu_times;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod pass_list_tests;
mod pass_list_textures;
#[cfg(test)]
mod pass_list_textures_tests;
mod runtime_context;
mod store_scoped_to_this_node;
mod submission_split;

pub(crate) use format_vocabulary::parse_pixel_format_name;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use frame_program::{
    PythonFrameProgram, PythonFrameProgramDeclaration, PythonFrameProgramExtentRule,
    PythonFrameProgramFrame, PythonFrameProgramGpuTimes, PythonFrameProgramPatchedBytes,
    PythonFrameProgramSelector, PythonFrameProgramValue,
};
pub(crate) use geometry_buffer::{
    PythonGeometryBuffer, create_geometry_buffer_through_the_helper_process_exchange,
};
pub(crate) use gpu_context::{
    CREATE_GRAPHICS_KERNEL, PooledGpuFrameClaimHeldByARead, PythonGpuContextFullAccess,
    PythonGpuContextLimitedAccess, gpu_operation_error,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use gpu_surface_check_out_lease::ExportedVkImageCreationRecipe;
#[cfg(target_os = "linux")]
pub(crate) use gpu_surface_check_out_lease::OpaqueFdExportContract;
pub(crate) use gpu_surface_check_out_lease::{
    PythonGpuSurfaceCheckOutLease, PythonIOSurfaceMachPortExport, PythonOpaqueFdAllocationExport,
};
pub(crate) use gpu_surface_device_tensor_scope::PythonGpuSurfaceDeviceTensorScope;
pub(crate) use gpu_surface_handle::PythonGpuSurfaceHandle;
pub(crate) use graphics_kernel_request::{
    GraphicsKernelNotReady, GraphicsKernelRefused, PythonGraphicsKernelRequest,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use kernels::ReflectedKernelBinding;
pub(crate) use kernels::{
    ComputeKernelReleased, PythonAccelerationStructureHandle, PythonComputeKernel,
    PythonGraphicsKernel, PythonRayTracingKernel,
};
pub(crate) use link_data_access::{
    PythonLinkInputDataReader, PythonLinkOutputDataWriter, read_the_bundle_frame_at_an_input_port,
    write_the_bundle_frame_on_an_output_port,
};
pub(crate) use pass_list::{PassListTimesTheParentReplied, PythonPassList};
pub(crate) use pass_list_gpu_times::{
    FrameDroppedAtTheFramesInFlightBudget, PythonPassListGpuTimes,
    gpu_times_of_completed_batches_in, raised_for_a_dropped_batch,
};
pub(crate) use pass_list_textures::{
    PythonPassListTexture, fixed_extent_rule_wire_entry, is_the_stand_in_of_a_pass_list_texture,
};
pub(crate) use runtime_context::{
    PythonRuntimeContextFullAccess, PythonRuntimeContextLimitedAccess,
    contents_editor_on_runtime_context, contents_report_on_runtime_context,
    limited_access_view_of_runtime_context_for_helper_process, not_ready_report_on_runtime_context,
    note_execution_mode_from_parent_on_runtime_context,
    note_stop_request_from_parent_on_runtime_context,
    open_runtime_context_full_access_for_helper_process,
};
pub(crate) use store_scoped_to_this_node::PythonStoreScopedToThisNode;
pub(crate) use submission_split::{Exchanged, SubmissionSplit};

/// The refusal `escalate` gives on either capability.
///
/// `sibling_capability_attribute_name` is the other capability on the same
/// context, so the message points at the whole surface the callback's
/// operations moved to rather than half of it.
fn escalate_scope_cannot_cross_the_process_boundary_error(
    sibling_capability_attribute_name: &str,
) -> PyErr {
    PyRuntimeError::new_err(format!(
        "escalate() gives its callback one atomic privileged scope, which cannot span a process \
         boundary. The operations it wrapped are methods on this capability and on \
         `{sibling_capability_attribute_name}` — call them directly; each is privileged on its own"
    ))
}

/// Whether a context manager's `__exit__` was reached by a propagating
/// exception. pyo3 maps Python's `None` to the `None` variant for an
/// `Option` parameter, so `is_some()` is the whole test — spelled once,
/// because a reader should not have to learn pyo3's argument mapping at
/// three call sites.
fn left_by_a_propagating_exception(exception_type: Option<&Bound<'_, PyAny>>) -> bool {
    exception_type.is_some()
}

/// The refusal an fd-shaped raw-handle method gives on a platform whose
/// surfaces are IOSurfaces, not file descriptors.
#[cfg(not(target_os = "linux"))]
fn fd_shaped_raw_handle_is_linux_only_error(method_name: &str) -> PyErr {
    PyRuntimeError::new_err(format!(
        "{method_name} is Linux-only: DMA-BUF and OPAQUE_FD are Linux file-descriptor handles, \
         and a surface on this platform is an IOSurface: its raw handle is `export_iosurface`"
    ))
}

#[pyfunction]
pub(crate) fn engine_build_id_compiled_into_this_extension() -> &'static str {
    streamlib::sdk::helper_process_transport::ENGINE_BUILD_ID
}

/// The refusal `export_iosurface` gives on a platform whose surfaces are
/// file-descriptor allocations, not IOSurfaces.
#[cfg(not(target_os = "macos"))]
fn iosurface_raw_handle_is_macos_only_error() -> PyErr {
    PyRuntimeError::new_err(
        "export_iosurface is macOS-only: an IOSurface Mach port is a macOS handle, and a \
         surface on this platform is a file-descriptor allocation: its raw handle is \
         `export_dma_buf` for the DMA-BUF flavor or `export_opaque_fd` for OPAQUE_FD",
    )
}

/// The refusal a GPU call gets when this process has neither an engine view
/// nor a channel to a parent that has one.
///
/// In a helper process the pixel exchange normally crosses to the parent;
/// reaching this refusal means the helper was started without its
/// surface-share channel — a platform without one, or a parent too old to
/// pass it.
fn gpu_unreachable_from_a_helper_process_error() -> PyErr {
    PyRuntimeError::new_err(
        "the GPU is not reachable from this Python node: its helper process was started \
         without a surface-share channel to the engine. Frames still flow through its \
         pins, but acquiring or mapping a surface cannot.",
    )
}
