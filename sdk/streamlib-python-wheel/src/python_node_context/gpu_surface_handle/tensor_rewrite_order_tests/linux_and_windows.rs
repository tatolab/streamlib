// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tensor's OPAQUE_FD memory, written through CUDA: every share that may
//! leave writes behind orders them as it goes, detached from the interpreter,
//! the last one before the tensor's release, and a share found alone orders
//! them once.

use streamlib::sdk::engine::host_rhi::{HostVulkanBuffer, HostVulkanDevice};

use super::super::tensor_cpu_door_tests::register_the_tensor;
use super::*;
use crate::python_helper_process_pixel_exchange::tensor_steps_taken::steps_taken_attached_to_the_interpreter_over;

/// A capsule that outlives the close can take more writes, so the tensor's
/// last share orders them again before its release.
pub(super) const STEPS_AS_A_CAPSULE_THAT_OUTLIVED_THE_CLOSE_GOES: &[&str] =
    &[THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT];

/// A tensor as the engine registers it, and the device that exported it.
pub(super) struct TensorTheEngineRegistered {
    host_device: std::sync::Arc<HostVulkanDevice>,
    _registered: (
        HostVulkanBuffer,
        streamlib_surface_client::SurfaceShareConnection,
    ),
}

impl TensorTheEngineRegistered {
    pub(super) fn registered_with(share: &SurfaceShareUnderTest, surface_id: &str) -> Self {
        let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
        let registered = register_the_tensor(share, &host_device, surface_id);
        Self {
            host_device,
            _registered: registered,
        }
    }

    pub(super) fn device_uuid_the_runtime_names(&self) -> streamlib_consumer_rhi::Result<[u8; 16]> {
        Ok(self.host_device.physical_device_uuid())
    }

    /// Whether the device imports a tensor into CUDA; a software one refuses
    /// the capsule by name.
    pub(super) fn device_hands_out_capsules(&self) -> bool {
        !self.host_device.device_is_software()
    }
}

impl ATensorUnderTest {
    /// What the tensor's last share does as it goes: a software device
    /// imports no tensor into CUDA, so it has no writes to order.
    fn steps_of_the_last_share(&self) -> &'static [&'static str] {
        if self.device_hands_out_capsules() {
            &[THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT]
        } else {
            &[THE_RELEASE_HANDED_TO_THE_PARENT]
        }
    }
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
