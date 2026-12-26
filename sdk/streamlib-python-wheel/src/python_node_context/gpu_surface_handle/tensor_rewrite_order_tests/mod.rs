// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A writable tensor capsule orders its rewrite with the engine: handing one
//! out over a tensor this helper acquired asks the parent to begin the
//! rewrite before it returns, and closing the handle orders the capsule's
//! writes on the device, then asks the parent to end it. Dropping the handle
//! unclosed asks the parent nothing and orders the writes taken so far. A
//! tensor no writable capsule went out over has none to order, and a read-only
//! capsule, over a tensor this helper resolved, asks nothing.

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod linux_and_windows;
#[cfg(target_os = "macos")]
mod macos;

use pyo3::types::PyModule;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use linux_and_windows::{
    STEPS_AS_A_CAPSULE_THAT_OUTLIVED_THE_CLOSE_GOES, TensorTheEngineRegistered,
};
#[cfg(target_os = "macos")]
use macos::{STEPS_AS_A_CAPSULE_THAT_OUTLIVED_THE_CLOSE_GOES, TensorTheEngineRegistered};

use super::*;
use crate::python_helper_process_pixel_exchange::tensor_steps_taken::{
    THE_RELEASE_HANDED_TO_THE_PARENT, THE_REWRITES_END_ORDERED, THE_TENSORS_WRITES_ORDERED,
    steps_taken_over,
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
        self.closed_as_a_rewrite_begins = None

    def __call__(self, op, timeout_seconds=None):
        if op['op'] == 'release_handle':
            self.released.append(op['handle_id'])
            return None
        if op['op'] != 'order_a_storage_buffer_rewrite':
            raise RuntimeError('this fake parent answers no ' + op['op'])
        self.rewrites_ordered.append((op['rewrite'], op['surface_id']))
        if op['rewrite'] == 'begins' and self.closed_as_a_rewrite_begins is not None:
            self.closed_as_a_rewrite_begins.close()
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
    registered: TensorTheEngineRegistered,
    share: SurfaceShareUnderTest,
    surface_id: String,
    parent: Py<PyAny>,
}

impl ATensorUnderTest {
    fn registered_as(label: &str) -> Self {
        let share = SurfaceShareUnderTest::start(label);
        let surface_id = format!("{label}-tensor");
        let registered = TensorTheEngineRegistered::registered_with(&share, &surface_id);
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
            registered,
            share,
            surface_id,
            parent,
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
            self.registered.device_uuid_the_runtime_names(),
            self.parent.clone_ref(python),
        );
        let surface_id = self.surface_id.as_str();
        let checked_out = python
            .detach(|| exchange_client.check_out_and_import(surface_id))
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

    fn device_hands_out_capsules(&self) -> bool {
        self.registered.device_hands_out_capsules()
    }

    fn rewrite(&self, rewrite: &str) -> (String, String) {
        (rewrite.to_string(), self.surface_id.clone())
    }

    /// Require what a tensor's DLPack door `handed_out`, a capsule or the
    /// device it names, where the device can import the tensor: a software
    /// device refuses it by name instead.
    fn require_a_capsule_from_a_hardware_device(&self, handed_out: PyResult<Bound<'_, PyAny>>) {
        if self.device_hands_out_capsules() {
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

/// A handle closed while its export waits for the rewrite to begin hands out
/// no capsule: the export raises, and the rewrite it began is ended.
///
/// Fail-without-fix: note the capsule out without looking at the handle again,
/// and the rewrite is left under way.
#[test]
fn a_handle_closed_as_its_capsules_rewrite_begins_hands_out_none_and_ends_the_rewrite() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-closed");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle(python);
        tensor
            .parent
            .bind(python)
            .setattr("closed_as_a_rewrite_begins", &handle)
            .expect("the fake parent closes the handle");

        let handed_out = handle.call_method0("__dlpack__");

        let refusal = handed_out.expect_err("a capsule went out over a closed handle");
        assert!(
            refusal.to_string().contains("this surface is closed"),
            "the capsule was refused for another reason: {refusal}"
        );
        assert_eq!(
            tensor.rewrites_ordered(python),
            [tensor.rewrite("begins"), tensor.rewrite("ends")],
            "the rewrite the capsule began was not ended"
        );
    });
}

/// Closing a handle that handed out a writable capsule orders the capsule's
/// writes on the device before it asks the parent to end the rewrite, so the
/// engine never answers a batch at its submit while a write may still land. The
/// release waits for a capsule that outlives the close.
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
                steps_as_the_capsule_goes, STEPS_AS_A_CAPSULE_THAT_OUTLIVED_THE_CLOSE_GOES,
                "the tensor's last share did not go as this platform lets it go"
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

/// A tensor whose device was asked for, over which no writable capsule went
/// out, waits on no device as it goes: its pool slot's import is shared with
/// every other frame of the slot, and says nothing of a write to this one.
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
