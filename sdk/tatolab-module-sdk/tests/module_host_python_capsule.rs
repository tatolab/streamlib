// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Reading the table out of a capsule, as a module's Python binding does.

#![cfg(feature = "pyo3")]

use std::ffi::c_void;
use std::ptr::NonNull;

use pyo3::prelude::*;
use pyo3::types::PyCapsule;
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_ABI_MINOR, MODULE_HOST_TABLE_STATUS_REFUSED,
    ModuleHostTableAudioBlockRequestedByDeviceCallback, ModuleHostTableAudioCaptureStreamRequest,
    ModuleHostTableAudioPlaybackStreamRequest, ModuleHostTableAudioStreamFormat,
    ModuleHostTableAudioStreamHandle, ModuleHostTableBytes,
    ModuleHostTableCapturedAudioBlockCallback, ModuleHostTableComputedValueEndHandle,
    ModuleHostTableD3D11TextureImport, ModuleHostTableDeviceFrameWrite,
    ModuleHostTableErrorMessage, ModuleHostTableIOSurfaceImport,
    ModuleHostTableOpaqueWin32HandleImport, ModuleHostTableOpenedAudioPlaybackStream,
    ModuleHostTablePayloadDescriptor, ModuleHostTablePortHandle, ModuleHostTableReadMessage,
    ModuleHostTableStatus, ModuleHostTableSurfaceHandle, ModuleHostTableTimedBlockHandle,
    ModuleHostTableUtf8, ModuleHostTableVirtualCameraStreamHandle,
};
use tatolab_module_sdk::{
    DEVICE_REFUSED_PYTHON_MODULE, MODULE_HOST_TABLE_PYTHON_CAPSULE_NAME, ModuleHost,
    ModuleHostError, ModuleHostTable, ModuleHostWhyTheDeviceRefused, the_device_refusal_raised,
};

unsafe extern "C" fn do_nothing(_node_host: *mut c_void) {}
unsafe extern "C" fn refuse_open(
    _: *mut c_void,
    _: ModuleHostTableUtf8,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTablePortHandle,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn refuse_write(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTablePortHandle,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableBytes,
    _: i64,
    _: u32,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn refuse_stream_facts(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTablePortHandle,
    _: ModuleHostTableUtf8,
    _: ModuleHostTableUtf8,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn refuse_read(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTablePortHandle,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableReadMessage,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn release_nothing(
    _: *mut c_void,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableReadMessage,
) {
}
unsafe extern "C" fn time_out(
    _: *mut c_void,
    _: u64,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    2
}
unsafe extern "C" fn never_stop(_: *mut c_void) -> u32 {
    0
}
unsafe extern "C" fn zero_clock(_: *mut c_void) -> i64 {
    0
}

unsafe extern "C" fn zero_project_time(_: *mut c_void, _: i64) -> i64 {
    0
}
unsafe extern "C" fn drop_log(
    _: *mut c_void,
    _: u32,
    _: ModuleHostTableUtf8,
    _: ModuleHostTableUtf8,
) {
}
unsafe extern "C" fn no_capabilities(_: *mut c_void) -> ModuleHostTableUtf8 {
    ModuleHostTableUtf8::of("{}")
}
unsafe extern "C" fn refuse_import(
    _: *mut c_void,
    _: *const tatolab_module_sdk::module_host_table_abi::ModuleHostTableDmaBufImport,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn refuse_iosurface_import(
    _: *mut c_void,
    _: *const ModuleHostTableIOSurfaceImport,
    _: *mut ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_opaque_win32_handle_import(
    _: *mut c_void,
    _: *const ModuleHostTableOpaqueWin32HandleImport,
    _: *mut ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_d3d11_texture_import(
    _: *mut c_void,
    _: *const ModuleHostTableD3D11TextureImport,
    _: *mut ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn begin_no_block(
    _: *mut c_void,
    _: ModuleHostTableUtf8,
) -> ModuleHostTableTimedBlockHandle {
    ModuleHostTableTimedBlockHandle { value: 0 }
}
unsafe extern "C" fn end_no_block(_: *mut c_void, _: ModuleHostTableTimedBlockHandle, _: u32) {}
unsafe extern "C" fn report_no_value(_: *mut c_void, _: ModuleHostTableUtf8, _: f64) {}
unsafe extern "C" fn refuse_lend_by_surface_id(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableUtf8,
    _: *mut ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_lease(
    _: *mut c_void,
    _: ModuleHostTableUtf8,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableSharedNativeServiceLease,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_lease_state(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSharedNativeServiceLeaseHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn release_no_lease(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSharedNativeServiceLeaseHandle,
) {
}
unsafe extern "C" fn refuse_node_failure(
    _: *mut c_void,
    _: ModuleHostTableUtf8,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_acquire(
    _: *mut c_void,
    _: *const tatolab_module_sdk::module_host_table_abi::ModuleHostTableNodeOutputTextureRequest,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn refuse_convert(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: *const tatolab_module_sdk::module_host_table_abi::ModuleHostTableColorInfo,
    _: *mut tatolab_module_sdk::module_host_table_abi::ModuleHostTableErrorMessage,
) -> i32 {
    -1
}
unsafe extern "C" fn no_surface_id(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
) -> ModuleHostTableUtf8 {
    ModuleHostTableUtf8::of("")
}
unsafe extern "C" fn release_no_surface(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
) {
}

unsafe extern "C" fn refuse_host_memory_write(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: *const tatolab_module_sdk::module_host_table_abi::ModuleHostTableHostMemoryPixels,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_host_memory_read(
    _: *mut c_void,
    _: tatolab_module_sdk::module_host_table_abi::ModuleHostTableSurfaceHandle,
    _: *const tatolab_module_sdk::module_host_table_abi::ModuleHostTableHostMemoryPixelsToFill,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_audio_capture_open(
    _: *mut c_void,
    _: *const ModuleHostTableAudioCaptureStreamRequest,
    _: *mut ModuleHostTableAudioStreamHandle,
    _: *mut ModuleHostTableAudioStreamFormat,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_audio_capture_start(
    _: *mut c_void,
    _: ModuleHostTableAudioStreamHandle,
    _: ModuleHostTableCapturedAudioBlockCallback,
    _: *mut c_void,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_audio_capture_verb(
    _: *mut c_void,
    _: ModuleHostTableAudioStreamHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn close_nothing(_: *mut c_void, _: ModuleHostTableAudioStreamHandle) {}
unsafe extern "C" fn refuse_audio_playback_open(
    _: *mut c_void,
    _: *const ModuleHostTableAudioPlaybackStreamRequest,
    _: *mut ModuleHostTableAudioStreamHandle,
    _: *mut ModuleHostTableOpenedAudioPlaybackStream,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_audio_playback_start(
    _: *mut c_void,
    _: ModuleHostTableAudioStreamHandle,
    _: ModuleHostTableAudioBlockRequestedByDeviceCallback,
    _: *mut c_void,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_virtual_camera_open(
    _: *mut c_void,
    _: ModuleHostTableUtf8,
    _: *mut ModuleHostTableVirtualCameraStreamHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_virtual_camera_offer_extent(
    _: *mut c_void,
    _: ModuleHostTableVirtualCameraStreamHandle,
    _: u32,
    _: u32,
    _: u32,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_virtual_camera_write(
    _: *mut c_void,
    _: ModuleHostTableVirtualCameraStreamHandle,
    _: ModuleHostTableBytes,
    _: u32,
    _: i64,
    _: *mut u32,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_virtual_camera_liveness(
    _: *mut c_void,
    _: ModuleHostTableVirtualCameraStreamHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn close_no_virtual_camera(
    _: *mut c_void,
    _: ModuleHostTableVirtualCameraStreamHandle,
) {
}

unsafe extern "C" fn refuse_payload_descriptor(
    _: *mut c_void,
    _: *const ModuleHostTableReadMessage,
    _: *mut ModuleHostTablePayloadDescriptor,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_lend_pooled_gpu_frame(
    _: *mut c_void,
    _: *const ModuleHostTableReadMessage,
    _: *mut ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_described_write(
    _: *mut c_void,
    _: ModuleHostTablePortHandle,
    _: ModuleHostTableBytes,
    _: i64,
    _: u32,
    _: *const ModuleHostTablePayloadDescriptor,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}
unsafe extern "C" fn refuse_gpu_pool_slot_frame(
    _: *mut c_void,
    _: ModuleHostTableSurfaceHandle,
    _: *mut ModuleHostTablePayloadDescriptor,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_a_call_in_a_frame(
    _: *mut c_void,
    _: u32,
    _: ModuleHostTableUtf8,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_given_up_groups_declaration(
    _: *mut c_void,
    _: ModuleHostTablePortHandle,
    _: u64,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_a_computed_value_end(
    _: *mut c_void,
    _: *mut ModuleHostTableComputedValueEndHandle,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn refuse_to_end_a_computed_value(
    _: *mut c_void,
    _: ModuleHostTableComputedValueEndHandle,
    _: ModuleHostTableStatus,
    _: ModuleHostTableUtf8,
    _: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    MODULE_HOST_TABLE_STATUS_REFUSED
}

unsafe extern "C" fn release_no_computed_value_end(
    _: *mut c_void,
    _: ModuleHostTableComputedValueEndHandle,
) {
}

unsafe extern "C" fn write_a_device_frame_off_the_beat(
    _: *mut c_void,
    _: u64,
    _: i64,
    write: ModuleHostTableDeviceFrameWrite,
    write_context: *mut c_void,
) -> ModuleHostTableStatus {
    unsafe { write(write_context) }
}

fn leaked_table_of_minor(abi_minor: u32) -> NonNull<c_void> {
    let table = Box::leak(Box::new(ModuleHostTable {
        abi_major: 1,
        abi_minor,
        table_size_bytes: std::mem::size_of::<ModuleHostTable>() as u64,
        node_host: std::ptr::null_mut(),
        node_host_retain: do_nothing,
        node_host_release: do_nothing,
        output_port_open: refuse_open,
        output_port_write: refuse_write,
        output_port_set_stream_facts: refuse_stream_facts,
        input_port_open: refuse_open,
        input_port_read: refuse_read,
        input_message_release: release_nothing,
        input_wait_for_any_port: time_out,
        stop_requested: never_stop,
        monotonic_now_ns: zero_clock,
        log: drop_log,
        host_capabilities_json: no_capabilities,
        audio_capture_stream_open: refuse_audio_capture_open,
        audio_capture_stream_start: refuse_audio_capture_start,
        audio_capture_stream_stop: refuse_audio_capture_verb,
        audio_capture_stream_liveness: refuse_audio_capture_verb,
        audio_capture_stream_close: close_nothing,
        surface_import_dma_buf: refuse_import,
        output_texture_acquire_from_node_output_pool: refuse_acquire,
        surface_convert_into: refuse_convert,
        surface_id: no_surface_id,
        surface_release: release_no_surface,
        audio_playback_stream_open: refuse_audio_playback_open,
        audio_playback_stream_start: refuse_audio_playback_start,
        audio_playback_stream_stop: refuse_audio_capture_verb,
        audio_playback_stream_liveness: refuse_audio_capture_verb,
        audio_playback_stream_close: close_nothing,
        surface_import_iosurface: refuse_iosurface_import,
        surface_write_from_host_memory: refuse_host_memory_write,
        surface_lend_by_surface_id: refuse_lend_by_surface_id,
        shared_native_service_lease_acquire: refuse_lease,
        shared_native_service_lease_state: refuse_lease_state,
        shared_native_service_lease_release: release_no_lease,
        node_fail_unrecoverably: refuse_node_failure,
        virtual_camera_stream_open: refuse_virtual_camera_open,
        virtual_camera_stream_offer_extent: refuse_virtual_camera_offer_extent,
        virtual_camera_stream_write_yuyv_frame: refuse_virtual_camera_write,
        virtual_camera_stream_liveness: refuse_virtual_camera_liveness,
        virtual_camera_stream_close: close_no_virtual_camera,
        surface_read_into_host_memory: refuse_host_memory_read,
        project_time_ns_of_a_machine_instant: zero_project_time,
        input_message_payload_descriptor: refuse_payload_descriptor,
        input_message_lend_pooled_gpu_frame: refuse_lend_pooled_gpu_frame,
        output_port_write_described: refuse_described_write,
        surface_gpu_pool_slot_frame: refuse_gpu_pool_slot_frame,
        output_port_declare_groups_given_up_before_the_next_write:
            refuse_given_up_groups_declaration,
        call_refused_while_a_frame_runs: refuse_a_call_in_a_frame,
        computed_value_end_of_the_value_being_built: refuse_a_computed_value_end,
        computed_value_end_by_its_device: refuse_to_end_a_computed_value,
        computed_value_end_release: release_no_computed_value_end,
        device_frame_write_on_the_projects_beat: write_a_device_frame_off_the_beat,
        surface_import_opaque_win32_handle: refuse_opaque_win32_handle_import,
        surface_import_d3d11_texture: refuse_d3d11_texture_import,
        block_begin: begin_no_block,
        block_end: end_no_block,
        report_value: report_no_value,
    }));
    NonNull::from(table).cast()
}

#[test]
fn the_capsule_a_context_hands_over_reads_as_its_table() {
    Python::attach(|python| {
        let capsule = unsafe {
            PyCapsule::new_with_pointer(
                python,
                leaked_table_of_minor(MODULE_HOST_TABLE_ABI_MINOR),
                MODULE_HOST_TABLE_PYTHON_CAPSULE_NAME,
            )
        }
        .unwrap();
        let module_host =
            ModuleHost::from_python_module_host_table_capsule(capsule.as_any()).unwrap();
        assert_eq!(
            module_host.module_host_table_version(),
            (1, MODULE_HOST_TABLE_ABI_MINOR)
        );
    });
}

#[test]
fn a_capsule_of_another_name_is_refused_naming_the_capsule_it_wanted() {
    Python::attach(|python| {
        let capsule = unsafe {
            PyCapsule::new_with_pointer(
                python,
                leaked_table_of_minor(MODULE_HOST_TABLE_ABI_MINOR),
                c"numpy.core._ARRAY_API",
            )
        }
        .unwrap();
        let refusal =
            ModuleHost::from_python_module_host_table_capsule(capsule.as_any()).unwrap_err();
        assert!(
            refusal
                .to_string()
                .contains("tatolab.runtime.module_host_table"),
            "{refusal}"
        );
    });
}

#[test]
fn an_object_that_is_not_a_capsule_is_refused_naming_its_type() {
    Python::attach(|python| {
        let not_a_capsule = 3_i64.into_pyobject(python).unwrap();
        let refusal =
            ModuleHost::from_python_module_host_table_capsule(not_a_capsule.as_any()).unwrap_err();
        assert!(refusal.to_string().contains("got a int"), "{refusal}");
    });
}

/// Mental-revert: a device's refusal raised as a plain error, or read back as any exception,
/// would show the node's generic build failure in place of its device's own kind.
#[test]
fn a_device_refusal_raises_as_device_refused_and_reads_back_as_itself_for_each_reason() {
    Python::attach(|python| {
        let modules = python.import("sys").unwrap().getattr("modules").unwrap();
        let raised_while_absent: PyErr = ModuleHostError::DeviceRefused {
            verb: "audio_capture_stream_open",
            why: ModuleHostWhyTheDeviceRefused::Busy,
            refusal: "the microphone is in use".to_owned(),
        }
        .into();
        assert!(raised_while_absent.is_instance_of::<pyo3::exceptions::PyOSError>(python));
        assert_eq!(
            the_device_refusal_raised(python, &raised_while_absent),
            None
        );

        let device_refused_module = PyModule::from_code(
            python,
            &std::ffi::CString::new(include_str!(
                "../../tatolab-sdk/tatolab/sdk/_device_refused.py"
            ))
            .unwrap(),
            c"_device_refused.py",
            &std::ffi::CString::new(DEVICE_REFUSED_PYTHON_MODULE).unwrap(),
        )
        .unwrap();
        modules
            .set_item(DEVICE_REFUSED_PYTHON_MODULE, &device_refused_module)
            .unwrap();
        let device_refused = device_refused_module.getattr("DeviceRefused").unwrap();

        for why in ModuleHostWhyTheDeviceRefused::EVERY {
            let raised: PyErr = ModuleHostError::DeviceRefused {
                verb: "audio_capture_stream_open",
                why,
                refusal: format!("the microphone refused: {why:?}"),
            }
            .into();
            assert!(raised.value(python).is_instance(&device_refused).unwrap());
            assert_eq!(
                the_device_refusal_raised(python, &raised),
                Some((why, format!("the microphone refused: {why:?}")))
            );
        }
        modules.del_item(DEVICE_REFUSED_PYTHON_MODULE).unwrap();
    });
}
