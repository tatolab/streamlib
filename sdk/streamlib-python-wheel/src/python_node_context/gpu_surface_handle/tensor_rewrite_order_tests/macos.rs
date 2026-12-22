// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tensor's IOSurface, written through torch-MPS: the handle orders the
//! queue's writes as it goes, attached to the interpreter torch is reached
//! through.

use super::*;

/// The close ordered every write in contract, so the tensor's last share only
/// hands over the release.
pub(super) const STEPS_AS_A_CAPSULE_THAT_OUTLIVED_THE_CLOSE_GOES: &[&str] =
    &[THE_RELEASE_HANDED_TO_THE_PARENT];

/// A tensor as the engine registers it, held by the service.
pub(super) struct TensorTheEngineRegistered;

impl TensorTheEngineRegistered {
    pub(super) fn registered_with(share: &SurfaceShareUnderTest, surface_id: &str) -> Self {
        share.register_an_iosurface_tensor_as(surface_id);
        Self
    }

    pub(super) fn device_uuid_the_runtime_names(&self) -> streamlib_consumer_rhi::Result<[u8; 16]> {
        streamlib_consumer_rhi::vulkan_device_uuid_of_the_first_device_the_loader_enumerates()
    }

    pub(super) fn device_hands_out_capsules(&self) -> bool {
        true
    }
}

/// Dropping an unclosed handle orders the writes its capsule took before the
/// release is handed over, and asks the parent nothing: a drop can be a
/// garbage collector's finalizer on the bridge's reader, where a round trip
/// would stall every escalate. The engine ends the rewrite as the tensor is
/// let go of.
#[test]
fn dropping_an_unclosed_handle_orders_its_writes_and_asks_the_parent_nothing() {
    let tensor = ATensorUnderTest::registered_as("tensor-rewrite-order-dropped");
    Python::attach(|python| {
        let handle = tensor.a_writable_handle_owing_its_release(python);
        let capsule = handle
            .call_method0("__dlpack__")
            .expect("a writable capsule over the tensor");

        drop(handle);
        let steps_of_the_drop = tensor.steps_taken();
        drop(capsule);

        assert_eq!(steps_of_the_drop, [THE_TENSORS_WRITES_ORDERED]);
        assert_eq!(
            tensor.steps_taken(),
            [THE_TENSORS_WRITES_ORDERED, THE_RELEASE_HANDED_TO_THE_PARENT],
            "the release did not follow the tensor's writes once the capsule went"
        );
        assert_eq!(
            tensor.rewrites_ordered(python),
            [tensor.rewrite("begins")],
            "dropping the handle asked the parent something"
        );
        assert_eq!(
            tensor.released(python),
            std::slice::from_ref(&tensor.surface_id)
        );
    });
}
