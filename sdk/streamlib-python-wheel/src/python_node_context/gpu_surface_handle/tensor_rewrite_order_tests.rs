// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A writable tensor capsule orders its rewrite with the engine: handing one
//! out over a tensor this helper acquired asks the parent to begin the
//! rewrite before it returns, and closing the handle orders the capsule's
//! writes on the device, then asks the parent to end it. Dropping the handle
//! unclosed asks the parent nothing: every share that may leave writes behind
//! orders them as it goes, detached from the interpreter, the last one before
//! the tensor's release, and a share found alone orders them once. A tensor no
//! writable capsule went out over has none to order, and a read-only capsule,
//! over a tensor this helper resolved, asks nothing.

use std::os::unix::net::UnixStream;

use pyo3::types::PyModule;
use streamlib::sdk::engine::host_rhi::{HostVulkanBuffer, HostVulkanDevice};

use super::tensor_cpu_door_tests::register_the_tensor;
use super::*;
use crate::python_helper_process_pixel_exchange::tensor_steps_taken::{
    THE_RELEASE_HANDED_TO_THE_PARENT, THE_REWRITES_END_ORDERED, THE_TENSORS_WRITES_ORDERED,
    steps_taken_attached_to_the_interpreter_over, steps_taken_over,
};
use crate::python_helper_process_pixel_exchange::{
    HelperCheckedOutSurface, HelperSurfaceReleaseDebt,
};
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

/// Stands in for the parent's escalate channel and its release worker:
/// records each rewrite order as `(rewrite, surface_id)` and answers it, and
/// records each release handed to it.
const RECORDING_PARENT_SOURCE: &std::ffi::CStr = c"
class RecordingParent:
    def __init__(self):
        self.rewrites_ordered = []
        self.released = []

    def __call__(self, op, timeout_seconds=None):
        if op['op'] == 'release_handle':
            self.released.append(op['handle_id'])
            return None
        if op['op'] != 'order_a_storage_buffer_rewrite':
            raise RuntimeError('this fake parent answers no ' + op['op'])
        self.rewrites_ordered.append((op['rewrite'], op['surface_id']))
        return {'handle_id': op['surface_id']}
";

/// How the helper under test holds a tensor.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TensorHeldAs {
    /// A tensor it acquired, which it may write.
    ItsOwn,
    /// As [`Self::ItsOwn`], owing the release to the parent once the tensor's
    /// last share goes, as a one-off it acquired.
    ItsOwnOwingItsRelease,
    /// A tensor it resolved, which it may only read.
    Resolved,
}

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
        self.a_handle(python, TensorHeldAs::ItsOwn)
    }

    /// As [`Self::a_writable_handle`], owing the tensor's release to the
    /// parent once its last share goes, as a one-off this helper acquired.
    fn a_writable_handle_owing_its_release<'py>(
        &self,
        python: Python<'py>,
    ) -> Bound<'py, PythonGpuSurfaceHandle> {
        self.a_handle(python, TensorHeldAs::ItsOwnOwingItsRelease)
    }

    /// A handle over the tensor as a helper that resolved it holds it, which
    /// it may only read.
    fn a_read_only_handle<'py>(&self, python: Python<'py>) -> Bound<'py, PythonGpuSurfaceHandle> {
        self.a_handle(python, TensorHeldAs::Resolved)
    }

    fn a_handle<'py>(
        &self,
        python: Python<'py>,
        held_as: TensorHeldAs,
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
        storage_buffer.writable = held_as != TensorHeldAs::Resolved;
        if held_as == TensorHeldAs::ItsOwnOwingItsRelease {
            storage_buffer.release_to_parent = Some(HelperSurfaceReleaseDebt::owed_through(
                self.parent.clone_ref(python),
                &self.surface_id,
            ));
        }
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

    /// Each release handed to the parent, by surface id.
    fn released(&self, python: Python<'_>) -> Vec<String> {
        self.parent
            .bind(python)
            .getattr("released")
            .expect("the fake parent records its releases")
            .extract()
            .expect("each release names a surface id")
    }

    fn steps_taken(&self) -> Vec<&'static str> {
        steps_taken_over(&self.surface_id)
    }

    /// What the tensor's last share does as it goes: a software device
    /// imports no tensor into CUDA, so it has no writes to order.
    fn steps_of_the_last_share(&self) -> &'static [&'static str] {
        if self.device_hands_out_capsules() {
            &[THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT]
        } else {
            &[THE_RELEASE_HANDED_TO_THE_PARENT]
        }
    }

    fn device_hands_out_capsules(&self) -> bool {
        !self.host_device.device_is_software()
    }

    fn rewrite(&self, rewrite: &str) -> (String, String) {
        (rewrite.to_string(), self.surface_id.clone())
    }

    /// Require what a tensor's DLPack door `handed_out`, a capsule or the
    /// device it names, where the device can import the tensor: a software
    /// device refuses it by name instead.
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
/// engine never answers a batch at its submit while a write may still land. A
/// capsule that outlives the close can take more, so the tensor's last share
/// orders them again before its release.
#[test]
fn a_writable_tensor_capsules_writes_are_ordered_before_its_rewrite_ends() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-writes-first");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let handed_out = handle.call_method0("__dlpack__");

        handle.call_method0("close").expect("the handle closes");
        let steps_of_the_close = tensor.steps_taken();
        tensor.require_a_capsule_from_a_hardware_device(handed_out);
        let steps_as_the_capsule_goes = tensor.steps_taken()[steps_of_the_close.len()..].to_vec();

        if tensor.device_hands_out_capsules() {
            assert_eq!(
                steps_of_the_close,
                [THE_TENSORS_WRITES_ORDERED, THE_REWRITES_END_ORDERED],
                "the close did not order the tensor's writes and then end its rewrite"
            );
            assert_eq!(
                steps_as_the_capsule_goes,
                [THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT],
                "the writes of a capsule that outlived the close were not ordered before the \
                 release"
            );
        } else {
            assert_eq!(
                steps_of_the_close,
                [THE_REWRITES_END_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT],
                "a software device hands out no capsule, so the close is the last share"
            );
        }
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

/// Dropping an unclosed handle that is the last share of a tensor written
/// through its capsule orders the writes on the device once, then hands the
/// release to the parent, and asks it nothing: a drop can be a garbage
/// collector's finalizer on the bridge's reader, where a round trip would
/// stall every escalate. The wait is detached from the interpreter the drop
/// runs attached to: it would otherwise stop every Python thread, and never
/// end where a host callback on the device's streams needs the interpreter.
#[test]
fn dropping_a_handle_that_is_the_last_share_orders_its_writes_once_before_the_release() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-handle-last");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let handed_out = handle.call_method0("__dlpack__");
        tensor.require_a_capsule_from_a_hardware_device(handed_out);
        assert!(
            tensor.steps_taken().is_empty(),
            "the capsule went while its handle lives, so nothing is let go of yet"
        );

        drop(handle);

        assert_eq!(
            tensor.steps_taken(),
            tensor.steps_of_the_last_share(),
            "the last share did not order the tensor's writes once and then hand over its release"
        );
        assert_eq!(
            steps_taken_attached_to_the_interpreter_over(&tensor.surface_id),
            [THE_RELEASE_HANDED_TO_THE_PARENT],
            "the last share held the interpreter while it waited on the device"
        );
        assert_eq!(
            tensor.rewrites_ordered(python),
            [tensor.rewrite("begins")],
            "dropping the handle asked the parent something"
        );
    });
}

/// Closing a handle no capsule outlives orders the writes on the device once:
/// before the rewrite's end, and not again as the tensor's last share goes.
#[test]
fn closing_a_handle_that_is_the_last_share_orders_its_writes_once() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-closed-last");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let handed_out = handle.call_method0("__dlpack__");
        tensor.require_a_capsule_from_a_hardware_device(handed_out);

        handle.call_method0("close").expect("the handle closes");

        let steps_taken = tensor.steps_taken();
        if tensor.device_hands_out_capsules() {
            assert_eq!(
                steps_taken,
                [
                    THE_TENSORS_WRITES_ORDERED,
                    THE_REWRITES_END_ORDERED,
                    THE_RELEASE_HANDED_TO_THE_PARENT
                ]
            );
        } else {
            assert_eq!(
                steps_taken,
                [THE_REWRITES_END_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT]
            );
        }
    });
}

/// A tensor CUDA imported, over which no writable capsule went out, waits on
/// no device as it goes: its pool slot's import is shared with every other
/// frame of the slot, and says nothing of a write to this one.
#[test]
fn a_tensor_no_writable_capsule_went_out_over_waits_on_no_device() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-no-capsule");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let dlpack_device = handle.call_method0("__dlpack_device__");
        tensor.require_a_capsule_from_a_hardware_device(dlpack_device);

        drop(handle);

        assert_eq!(
            tensor.steps_taken(),
            [THE_RELEASE_HANDED_TO_THE_PARENT],
            "a tensor nothing wrote waited on the device"
        );
    });
}

/// Dropping an unclosed handle while a writable capsule still lives, as
/// `del handle` beside a tensor library's tensor does, orders the writes
/// taken so far on the device at once, detached from the interpreter: a
/// reader naming the tensor by its surface id may be next.
#[test]
fn dropping_an_unclosed_handle_a_capsule_outlives_orders_its_writes_on_the_device() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-dropped-orders");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle(python);
        let handed_out = handle.call_method0("__dlpack__");
        let steps_before_the_drop = tensor.steps_taken().len();

        drop(handle);
        let steps_of_the_drop = tensor.steps_taken()[steps_before_the_drop..].to_vec();
        let steps_attached = steps_taken_attached_to_the_interpreter_over(&tensor.surface_id);
        drop(handed_out);

        assert_eq!(
            tensor.rewrites_ordered(python),
            [tensor.rewrite("begins")],
            "dropping the handle asked the parent something"
        );
        if tensor.device_hands_out_capsules() {
            assert_eq!(
                steps_of_the_drop,
                [THE_TENSORS_WRITES_ORDERED],
                "dropping the handle did not order the capsule's writes on the device"
            );
            assert!(
                steps_attached.is_empty(),
                "the drop held the interpreter while it waited on the device"
            );
        } else {
            assert!(
                steps_of_the_drop.is_empty(),
                "a software device imports no tensor into CUDA, so it has no writes to order: \
                 {steps_of_the_drop:?}"
            );
        }
    });
}

/// A capsule that outlives its handle, as a tensor library's tensor over it
/// does, keeps the tensor alive; when it goes, the tensor's last share orders
/// the writes taken through it on the device before the release is handed to
/// the parent.
#[test]
fn a_writable_capsule_outliving_its_handle_orders_its_writes_before_the_release() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-capsule-outlives");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let handed_out = handle.call_method0("__dlpack__");
        drop(handle);
        let released_while_the_capsule_lives = tensor.released(python);
        let steps_before_the_capsule_goes = tensor.steps_taken().len();

        drop(handed_out);
        let steps_as_the_capsule_goes =
            tensor.steps_taken()[steps_before_the_capsule_goes..].to_vec();

        if tensor.device_hands_out_capsules() {
            assert!(
                released_while_the_capsule_lives.is_empty(),
                "the tensor was released while a capsule over it lived"
            );
            assert_eq!(
                steps_as_the_capsule_goes,
                [THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT],
                "the tensor's last share did not order its writes before its release"
            );
        } else {
            assert_eq!(
                tensor.steps_taken(),
                [THE_RELEASE_HANDED_TO_THE_PARENT],
                "a software device hands out no capsule, so the handle's drop is the last share"
            );
        }
        assert_eq!(
            tensor.released(python),
            std::slice::from_ref(&tensor.surface_id)
        );
    });
}
