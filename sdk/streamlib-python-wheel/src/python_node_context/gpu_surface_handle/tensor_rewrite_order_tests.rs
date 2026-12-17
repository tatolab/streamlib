// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A writable tensor capsule orders its rewrite with the engine: handing one
//! out over a tensor this helper acquired asks the parent to begin the
//! rewrite before it returns, and closing the handle orders the capsule's
//! writes on the device, then asks the parent to end it. Dropping the handle
//! unclosed orders the writes and asks the parent nothing. A read-only
//! capsule, over a tensor this helper resolved, asks nothing.

use std::os::unix::net::UnixStream;

use pyo3::types::PyModule;
use streamlib::sdk::engine::host_rhi::{HostVulkanBuffer, HostVulkanDevice};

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

/// A tensor registered with a surface-share service, and a fake parent the
/// handles over it ask.
struct ATensorUnderTest {
    host_device: std::sync::Arc<HostVulkanDevice>,
    share: SurfaceShareUnderTest,
    surface_id: String,
    parent: Py<PyAny>,
    _registered: (HostVulkanBuffer, UnixStream),
}

impl ATensorUnderTest {
    fn registered_as(label: &str) -> Self {
        let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
        let share = SurfaceShareUnderTest::start(label);
        let surface_id = format!("{label}-tensor");
        let registered = register_the_tensor(&share, &host_device, &surface_id);
        Python::initialize();
        let parent = Python::attach(|python| {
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
        });
        Self {
            host_device,
            share,
            surface_id,
            parent,
            _registered: registered,
        }
    }

    /// A handle over the tensor as this helper's own acquisition holds it,
    /// which it may write.
    fn a_writable_handle<'py>(&self, python: Python<'py>) -> Bound<'py, PythonGpuSurfaceHandle> {
        self.a_handle(python, true)
    }

    /// A handle over the tensor as a helper that resolved it holds it, which
    /// it may only read.
    fn a_read_only_handle<'py>(&self, python: Python<'py>) -> Bound<'py, PythonGpuSurfaceHandle> {
        self.a_handle(python, false)
    }

    fn a_handle<'py>(
        &self,
        python: Python<'py>,
        writable: bool,
    ) -> Bound<'py, PythonGpuSurfaceHandle> {
        let exchange_client = self.share.exchange_client_labeled_importing_on_answered_by(
            "tensor-rewrite-order",
            Ok(self.host_device.physical_device_uuid()),
            self.parent.clone_ref(python),
        );
        let checked_out = python
            .detach(|| exchange_client.check_out_and_import(&self.surface_id))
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

    /// Each rewrite the parent was asked to order, as `(rewrite, surface_id)`.
    fn rewrites_ordered(&self, python: Python<'_>) -> Vec<(String, String)> {
        self.parent
            .bind(python)
            .getattr("rewrites_ordered")
            .expect("the fake parent records its rewrites")
            .extract()
            .expect("each record is a rewrite and a surface id")
    }

    fn rewrite(&self, rewrite: &str) -> (String, String) {
        (rewrite.to_string(), self.surface_id.clone())
    }

    /// Require a capsule `handed_out` where the device can hand one out: a
    /// software device refuses one by name instead.
    fn require_a_capsule_from_a_hardware_device(&self, handed_out: PyResult<Bound<'_, PyAny>>) {
        if !self.host_device.device_is_software() {
            handed_out.expect("a hardware device hands out the capsule");
        }
    }
}

/// A writable capsule asks the parent to begin the tensor's rewrite before
/// it returns, whether the device hands one out or, a software device,
/// refuses it by name; closing the handle asks the parent to end it.
#[test]
fn a_writable_tensor_capsule_begins_its_rewrite_and_the_close_ends_it() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-writable");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle(python);

        let handed_out = handle.call_method0("__dlpack__");
        let ordered_by_the_capsule = tensor.rewrites_ordered(python);
        handle.call_method0("close").expect("the handle closes");
        let ordered_by_the_close = tensor.rewrites_ordered(python);

        tensor.require_a_capsule_from_a_hardware_device(handed_out);
        assert_eq!(
            ordered_by_the_capsule,
            [tensor.rewrite("begins")],
            "the writable capsule did not begin the tensor's rewrite before it returned"
        );
        assert_eq!(
            ordered_by_the_close,
            [tensor.rewrite("begins"), tensor.rewrite("ends")],
            "the close did not end the tensor's rewrite"
        );
    });
}

/// Closing a handle that handed out a writable capsule orders the capsule's
/// writes on the device before it asks the parent to end the rewrite, so the
/// engine never answers a batch at its submit while a write may still land.
#[test]
fn a_writable_tensor_capsules_writes_are_ordered_before_its_rewrite_ends() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-writes-first");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle(python);
        let handed_out = handle.call_method0("__dlpack__");

        handle.call_method0("close").expect("the handle closes");
        let steps_taken = handle.borrow().steps_taken();

        tensor.require_a_capsule_from_a_hardware_device(handed_out);
        let the_end = steps_taken
            .iter()
            .position(|step| *step == THE_REWRITES_END_ORDERED)
            .unwrap_or_else(|| panic!("the close ended no rewrite: {steps_taken:?}"));
        assert!(
            steps_taken[..the_end].contains(&THE_TENSORS_WRITES_ORDERED),
            "the rewrite's end was ordered before the tensor's writes were: {steps_taken:?}"
        );
    });
}

/// Dropping a handle that handed out a writable capsule, unclosed, asks the
/// parent nothing: a drop can be a garbage collector's finalizer on the
/// bridge's reader, where a round trip would stall every escalate. The engine
/// ends the rewrite once the tensor is let go.
#[test]
fn dropping_an_unclosed_writable_tensor_handle_makes_no_round_trip() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-dropped");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle(python);
        let handed_out = handle.call_method0("__dlpack__");
        tensor.require_a_capsule_from_a_hardware_device(handed_out);

        drop(handle);

        assert_eq!(
            tensor.rewrites_ordered(python),
            [tensor.rewrite("begins")],
            "dropping the handle asked the parent something"
        );
    });
}

/// A capsule over a tensor this helper resolved, which it may not write, is
/// read-only and asks the parent nothing, nor does its close.
#[test]
fn a_read_only_tensor_capsule_orders_no_rewrite() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-read-only");
    Python::attach(|python| {
        let handle = tensor.a_read_only_handle(python);

        let handed_out = handle.call_method0("__dlpack__");
        handle.call_method0("close").expect("the handle closes");

        tensor.require_a_capsule_from_a_hardware_device(handed_out);
        assert!(
            tensor.rewrites_ordered(python).is_empty(),
            "a read-only tensor capsule ordered a rewrite"
        );
    });
}
