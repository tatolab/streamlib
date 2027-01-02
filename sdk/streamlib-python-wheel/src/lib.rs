// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;

#[cfg(target_os = "macos")]
mod darwin_close_on_exec_kqueue;
mod device_refusal_reasons;
mod helper_process_frame_program_channel;
mod helper_process_native_escalate_channel;
mod python_attached_from_any_thread;
mod python_bag_conversion;
#[cfg(test)]
mod python_class_from_source_for_tests;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod python_cuda_driver_library;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod python_cuda_pixel_exchange;
mod python_function_node_island;
mod python_gpu_surface_pixel_exchange;
#[cfg(target_os = "macos")]
mod python_helper_process_parent_death_watch;
mod python_helper_process_pixel_exchange;
#[cfg(windows)]
mod python_helper_process_windows_channel;
mod python_helper_project_clock;
mod python_helper_scheduling_loop;
mod python_input_port_pin_values;
mod python_logging;
mod python_message_kind_read_types;
#[cfg(target_os = "macos")]
mod python_metal_framework_queue_synchronization;
mod python_module_host_table;
mod python_monotonic_timer;
mod python_node_context;
mod python_node_declaration;
mod python_node_link_data_access;
mod python_node_scope;
mod python_port_payload;
#[cfg(test)]
mod python_surface_share_service_for_tests;

#[pymodule]
fn _engine(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add(
        "MODULE_HOST_TABLE_ABI_MAJOR",
        tatolab_module_sdk::MODULE_HOST_TABLE_ABI_MAJOR,
    )?;
    module.add(
        "MODULE_HOST_TABLE_ABI_MINOR",
        tatolab_module_sdk::MODULE_HOST_TABLE_ABI_MINOR,
    )?;
    module.add_class::<python_node_link_data_access::PythonNodeLinkDataAccess>()?;
    module.add_class::<python_node_link_data_access::PythonGarbageCollectionUnderWay>()?;
    module.add_class::<python_node_link_data_access::PythonWaitForTheEngine>()?;
    module.add_function(wrap_pyfunction!(
        python_node_link_data_access::begin_to_wait_for_the_engine,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_link_data_access::finish_waiting_for_the_engine,
        module
    )?)?;
    module.add_class::<python_node_link_data_access::PythonTimedBlock>()?;
    module.add_class::<python_node_link_data_access::PythonBlocksAndValuesOfThisHelpersNode>()?;
    python_node_scope::add_the_node_scope_to(module)?;
    module.add_class::<python_port_payload::PythonPortPayloadBorrow>()?;
    module.add_class::<python_port_payload::PythonPortPayloadLoan>()?;
    module.add_class::<python_message_kind_read_types::PythonAudio>()?;
    module.add_class::<python_message_kind_read_types::PythonEncodedMedia>()?;
    module.add_class::<python_message_kind_read_types::PythonTensorCpuAttribute>()?;
    module.add_function(wrap_pyfunction!(
        python_node_link_data_access::open_node_link_data_access_for_helper_process,
        module
    )?)?;
    module.add_class::<python_node_context::PythonRuntimeContextFullAccess>()?;
    module.add_function(wrap_pyfunction!(
        python_node_context::open_runtime_context_full_access_for_helper_process,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::limited_access_view_of_runtime_context_for_helper_process,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::note_stop_request_from_parent_on_runtime_context,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::note_execution_mode_from_parent_on_runtime_context,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::not_ready_report_on_runtime_context,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::contents_report_on_runtime_context,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::contents_editor_on_runtime_context,
        module
    )?)?;
    module.add_class::<python_node_context::PythonRuntimeContextLimitedAccess>()?;
    module.add_class::<python_node_context::PythonGpuContextFullAccess>()?;
    module.add_class::<python_node_context::PythonGpuContextLimitedAccess>()?;
    module.add_class::<python_node_context::PythonGpuSurfaceHandle>()?;
    module.add_class::<python_node_context::PythonGpuSurfaceDeviceTensorScope>()?;
    module.add_class::<python_node_context::PythonGpuSurfaceCheckOutLease>()?;
    module.add_class::<python_node_context::PythonOpaqueFdAllocationExport>()?;
    module.add_class::<python_node_context::PythonIOSurfaceMachPortExport>()?;
    module.add_class::<python_node_context::PythonComputeKernel>()?;
    module.add(
        "ComputeKernelReleased",
        module
            .py()
            .get_type::<python_node_context::ComputeKernelReleased>(),
    )?;
    module.add_class::<python_node_context::PythonGraphicsKernel>()?;
    module.add_class::<python_node_context::PythonPassListGpuTimes>()?;
    module.add(
        "FrameDroppedAtTheFramesInFlightBudget",
        module
            .py()
            .get_type::<python_node_context::FrameDroppedAtTheFramesInFlightBudget>(),
    )?;
    module.add_class::<python_node_context::PythonGraphicsKernelRequest>()?;
    module.add(
        "GraphicsKernelNotReady",
        module
            .py()
            .get_type::<python_node_context::GraphicsKernelNotReady>(),
    )?;
    module.add(
        "GraphicsKernelRefused",
        module
            .py()
            .get_type::<python_node_context::GraphicsKernelRefused>(),
    )?;
    module.add_class::<python_node_context::PythonRayTracingKernel>()?;
    module.add_class::<python_node_context::PythonAccelerationStructureHandle>()?;
    module.add_class::<python_node_context::PythonGeometryBuffer>()?;
    module.add_class::<python_node_context::PythonPassList>()?;
    module.add_class::<python_node_context::PythonPassListTexture>()?;
    add_the_frame_program_classes(module)?;
    module.add_class::<python_node_context::PythonLinkInputDataReader>()?;
    module.add_class::<python_node_context::PythonLinkOutputDataWriter>()?;
    module.add_class::<python_node_context::PythonStoreScopedToThisNode>()?;
    module.add_class::<python_monotonic_timer::PythonMonotonicTimer>()?;
    module.add_class::<python_helper_project_clock::PythonProjectClockReading>()?;
    module.add_class::<python_helper_project_clock::PythonTickOfARun>()?;
    module.add_class::<python_helper_project_clock::PythonRenderSubmissionsReading>()?;
    module.add_function(wrap_pyfunction!(
        python_helper_project_clock::set_the_depth_of_this_helpers_node_in_each_step,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_helper_project_clock::set_the_beat_inbound_links_of_this_helpers_node,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_helper_scheduling_loop::run_the_scheduling_loop_of_this_helper,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_helper_scheduling_loop::wait_until_readable,
        module
    )?)?;
    #[cfg(windows)]
    {
        module.add_class::<python_helper_process_windows_channel::PythonParentProcessPipe>()?;
        module.add_class::<python_helper_process_windows_channel::PythonArrivalEvent>()?;
    }
    module.add_function(wrap_pyfunction!(
        python_function_node_island::feed_an_input_port_from_a_function_node_island,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::stop_feeding_an_input_port_from_a_function_node_island,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::why_each_function_node_its_islands_call_is_raising,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::take_each_function_node_raise_newly_noted,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_message_at_an_input_port_unread,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_control_value_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_parts_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_stored_value_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_message_of_a_stored_value_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::write_the_stored_value_on_an_output_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::read_the_bundle_frame_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::write_the_bundle_frame_on_an_output_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_named_value_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::read_the_message_of_a_named_value_at_an_input_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::write_the_named_value_on_an_output_port,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::hand_an_unread_message_on,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_function_node_island::an_unread_message_carries_what_another_does,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_input_port_pin_values::read_each_unlinked_input_port_as_its_pin_value,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_input_port_pin_values::queue_a_fire_of_each_trigger_input,
        module
    )?)?;
    module.add_class::<python_function_node_island::FunctionNodeEvaluatedAsAStandaloneNode>()?;
    module.add_class::<python_function_node_island::UnreadMessageAFunctionNodeHandsOn>()?;
    module.add_function(wrap_pyfunction!(
        python_bag_conversion::gpu_limited_access_of_the_typed_read_in_progress,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_node_context::engine_build_id_compiled_into_this_extension,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_helper_scheduling_loop::keep_this_helper_process_at_its_full_rate,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(python_logging::monotonic_now_ns, module)?)?;
    module.add_function(wrap_pyfunction!(
        python_logging::capture_this_helper_processes_engine_log_records,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(
        python_logging::drain_the_engine_log_records_this_helper_captured,
        module
    )?)?;
    #[cfg(target_os = "macos")]
    {
        module.add_function(wrap_pyfunction!(
            python_helper_process_parent_death_watch::watch_for_this_helper_processes_parent_going_away,
            module
        )?)?;
        module.add_function(wrap_pyfunction!(
            python_helper_process_parent_death_watch::note_this_helper_processes_callbacks_returned_after_its_parent_went_away,
            module
        )?)?;
    }
    Ok(())
}

/// The classes and the refusal a frame program surfaces to Python, on the
/// platforms that run one.
fn add_the_frame_program_classes(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<python_node_context::PythonFrameProgram>()?;
    module.add_class::<python_node_context::PythonFrameProgramDeclaration>()?;
    module.add_class::<python_node_context::PythonFrameProgramFrame>()?;
    module.add_class::<python_node_context::PythonFrameProgramValue>()?;
    module.add_class::<python_node_context::PythonFrameProgramPatchedBytes>()?;
    module.add_class::<python_node_context::PythonFrameProgramSelector>()?;
    module.add_class::<python_node_context::PythonFrameProgramExtentRule>()?;
    module.add_class::<python_node_context::PythonFrameProgramGpuTimes>()?;
    Ok(())
}
