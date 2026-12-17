// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A writable tensor capsule orders its rewrite with the engine: handing one
//! out over a tensor this helper acquired asks the parent to begin the
//! rewrite before it returns, and closing the handle asks it to end it. A
//! read-only capsule, over a tensor this helper resolved, asks nothing.

use pyo3::types::PyModule;
use streamlib::sdk::engine::host_rhi::HostVulkanDevice;

use super::tensor_cpu_door_tests::register_the_tensor;
use super::*;
use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

/// Stands in for the parent's escalate channel: records each rewrite order
/// as `(rewrite, surface_id)` and answers it.
const RECORDING_PARENT_SOURCE: &std::ffi::CStr = c"
class RecordingParent:
    def __init__(self):
        self.rewrites_ordered = []

    def __call__(self, op, timeout_seconds=None):
        if op['op'] != 'order_a_storage_buffer_rewrite':
            raise RuntimeError('this fake parent answers no ' + op['op'])
        self.rewrites_ordered.append((op['rewrite'], op['surface_id']))
        return {'handle_id': op['surface_id']}
";

fn rewrites_ordered(python: Python<'_>, parent: &Py<PyAny>) -> Vec<(String, String)> {
    parent
        .bind(python)
        .getattr("rewrites_ordered")
        .expect("the fake parent records its rewrites")
        .extract()
        .expect("each record is a rewrite and a surface id")
}

/// A handle over the tensor `tensor_surface_id`, checked out through a client
/// asking `parent`, writable as this helper's own acquisition is where
/// `writable`.
fn a_tensor_handle<'py>(
    python: Python<'py>,
    share: &SurfaceShareUnderTest,
    host_device: &HostVulkanDevice,
    parent: &Py<PyAny>,
    tensor_surface_id: &str,
    writable: bool,
) -> Bound<'py, PythonGpuSurfaceHandle> {
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "tensor-rewrite-order",
        Ok(host_device.physical_device_uuid()),
        parent.clone_ref(python),
    );
    let checked_out = python
        .detach(|| exchange_client.check_out_and_import(tensor_surface_id))
        .expect("a tensor storage buffer checks out");
    let HelperCheckedOutSurface::StorageBuffer(mut storage_buffer) = checked_out else {
        panic!("a storage_buffer registration must check out as a storage buffer");
    };
    storage_buffer.writable = writable;
    Bound::new(
        python,
        PythonGpuSurfaceHandle::from_helper_checked_out_surface(
            HelperCheckedOutSurface::StorageBuffer(storage_buffer),
        ),
    )
    .expect("the handle binds")
}

fn a_recording_parent(python: Python<'_>) -> Py<PyAny> {
    PyModule::from_code(
        python,
        RECORDING_PARENT_SOURCE,
        c"recording_parent.py",
        c"recording_parent",
    )
    .expect("the fake parent's source compiles")
    .getattr("RecordingParent")
    .expect("the module defines it")
    .call0()
    .expect("the fake parent constructs")
    .unbind()
}

/// A writable capsule asks the parent to begin the tensor's rewrite before
/// it returns, whether the device hands one out or, a software device,
/// refuses it by name; closing the handle asks the parent to end it.
#[test]
fn a_writable_tensor_capsule_begins_its_rewrite_and_the_close_ends_it() {
    let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
    let share = SurfaceShareUnderTest::start("tensor-rewrite-order-writable");
    let tensor_surface_id = "tensor-rewritten-under-test";
    let (_tensor_memory, _held_tensor) =
        register_the_tensor(&share, &host_device, tensor_surface_id);

    Python::initialize();
    Python::attach(|python| {
        let parent = a_recording_parent(python);
        let handle = a_tensor_handle(
            python,
            &share,
            &host_device,
            &parent,
            tensor_surface_id,
            true,
        );

        let handed_out = handle.call_method0("__dlpack__");
        let ordered_by_the_capsule = rewrites_ordered(python, &parent);
        handle.call_method0("close").expect("the handle closes");
        let ordered_by_the_close = rewrites_ordered(python, &parent);

        if !host_device.device_is_software() {
            handed_out.expect("a hardware device hands out the writable capsule");
        }
        let begins = ("begins".to_string(), tensor_surface_id.to_string());
        let ends = ("ends".to_string(), tensor_surface_id.to_string());
        assert_eq!(
            ordered_by_the_capsule,
            std::slice::from_ref(&begins),
            "the writable capsule did not begin the tensor's rewrite before it returned"
        );
        assert_eq!(
            ordered_by_the_close,
            [begins, ends],
            "the close did not end the tensor's rewrite"
        );
    });
}

/// A capsule over a tensor this helper resolved, which it may not write, is
/// read-only and asks the parent nothing, nor does its close.
#[test]
fn a_read_only_tensor_capsule_orders_no_rewrite() {
    let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
    let share = SurfaceShareUnderTest::start("tensor-rewrite-order-read-only");
    let tensor_surface_id = "tensor-read-under-test";
    let (_tensor_memory, _held_tensor) =
        register_the_tensor(&share, &host_device, tensor_surface_id);

    Python::initialize();
    Python::attach(|python| {
        let parent = a_recording_parent(python);
        let handle = a_tensor_handle(
            python,
            &share,
            &host_device,
            &parent,
            tensor_surface_id,
            false,
        );

        let handed_out = handle.call_method0("__dlpack__");
        handle.call_method0("close").expect("the handle closes");

        if !host_device.device_is_software() {
            handed_out.expect("a hardware device hands out the read-only capsule");
        }
        assert!(
            rewrites_ordered(python, &parent).is_empty(),
            "a read-only tensor capsule ordered a rewrite"
        );
    });
}
