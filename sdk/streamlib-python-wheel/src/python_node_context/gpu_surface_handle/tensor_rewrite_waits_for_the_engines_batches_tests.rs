// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A writable capsule over a tensor carrying a completion timeline waits, as
//! its rewrite begins, for the value the parent names on that timeline: the
//! engine answers the order at once with the value its batches binding the
//! tensor signal, and the helper's writes must land after them. A wait that
//! runs out raises and ends the rewrite again.

use std::time::Duration;

use pyo3::types::PyModule;
use streamlib::sdk::engine::host_rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

use super::tensor_cpu_door_tests::register_the_tensor_with_its_completion_timeline;
use super::*;
use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

/// The value the fake parent names on the tensor's timeline as a rewrite
/// begins.
const THE_VALUE_THE_ENGINES_BATCHES_SIGNAL: u64 = 1;

/// Stands in for the parent's escalate channel: records each rewrite order as
/// `(rewrite, surface_id)` and answers one that begins with the value its
/// batches binding the tensor signal.
const RECORDING_PARENT_SOURCE: &std::ffi::CStr = c"
class RecordingParent:
    def __init__(self, timeline_value):
        self.timeline_value = timeline_value
        self.rewrites_ordered = []

    def __call__(self, op, timeout_seconds=None):
        if op['op'] == 'release_handle':
            return None
        if op['op'] != 'order_a_storage_buffer_rewrite':
            raise RuntimeError('this fake parent answers no ' + op['op'])
        self.rewrites_ordered.append(op['rewrite'])
        if op['rewrite'] == 'begins':
            return {'handle_id': op['surface_id'], 'timeline_value': self.timeline_value}
        return {'handle_id': op['surface_id']}
";

/// A writable capsule over a tensor whose completion timeline stands short of
/// the value the parent names raises once the helper's wait for it runs out,
/// having ended the rewrite it began; once the timeline reaches the value, the
/// capsule is handed out. A second capsule refused while the first is out ends
/// nothing.
///
/// Mental-revert: mint the capsule as the order is answered, without waiting
/// for the value it names, and the first capsule is handed out while the
/// engine's batches binding the tensor may still run.
#[test]
fn a_writable_capsule_waits_for_the_engines_batches_binding_the_tensor() {
    let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
    if !host_device.supports_semaphore_export() {
        println!(
            "hardware test skipped, needing timeline semaphore export: {} exports none",
            host_device.name()
        );
        return;
    }
    let share = SurfaceShareUnderTest::start("tensor-rewrite-waits");
    let surface_id = "tensor-rewrite-waits-tensor";
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    let _registered = register_the_tensor_with_its_completion_timeline(
        &share,
        &host_device,
        surface_id,
        Some(&produce_done),
    );
    Python::initialize();
    Python::attach(|python| {
        let parent = PyModule::from_code(
            python,
            RECORDING_PARENT_SOURCE,
            c"recording_parent.py",
            c"recording_parent",
        )
        .expect("the fake parent's source compiles")
        .getattr("RecordingParent")
        .expect("the module defines it")
        .call1((THE_VALUE_THE_ENGINES_BATCHES_SIGNAL.to_string(),))
        .expect("the fake parent constructs")
        .unbind();
        let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
            "tensor-rewrite-waits",
            Ok(host_device.physical_device_uuid()),
            parent.clone_ref(python),
        );
        exchange_client
            .read_waits_for_its_producers_write_at_most(Some(Duration::from_millis(200)));
        let checked_out = python
            .detach(|| exchange_client.check_out_and_import(surface_id))
            .expect("a tensor storage buffer checks out");
        let HelperCheckedOutSurface::StorageBuffer(mut storage_buffer) = checked_out else {
            panic!("a storage_buffer registration must check out as a storage buffer");
        };
        storage_buffer.writable = true;
        let handle = Bound::new(
            python,
            PythonGpuSurfaceHandle::from_helper_checked_out_surface(
                HelperCheckedOutSurface::StorageBuffer(storage_buffer),
            ),
        )
        .expect("the handle binds");
        let rewrites_ordered = || -> Vec<String> {
            parent
                .bind(python)
                .getattr("rewrites_ordered")
                .expect("the fake parent records its rewrites")
                .extract()
                .expect("each record is a rewrite")
        };

        let before_the_engines_batches = handle.call_method0("__dlpack__");
        let ordered_before = rewrites_ordered();
        produce_done
            .signal_host(THE_VALUE_THE_ENGINES_BATCHES_SIGNAL)
            .expect("the timeline signals");
        let once_they_completed = handle.call_method0("__dlpack__");
        parent
            .bind(python)
            .setattr(
                "timeline_value",
                (THE_VALUE_THE_ENGINES_BATCHES_SIGNAL + 1).to_string(),
            )
            .expect("the fake parent names a later value");
        let another_before_later_batches = handle.call_method0("__dlpack__");
        let ordered_with_the_first_still_out = rewrites_ordered();
        handle.call_method0("close").expect("the handle closes");

        let refusal = before_the_engines_batches
            .expect_err("the capsule was handed out before the engine's batches completed");
        assert!(
            refusal
                .to_string()
                .contains("produce_done timeline did not reach"),
            "the capsule was refused for another reason: {refusal}"
        );
        assert_eq!(
            ordered_before,
            ["begins", "ends"],
            "the rewrite whose wait ran out was not ended"
        );
        once_they_completed.expect("the capsule is handed out once the engine's batches completed");
        another_before_later_batches
            .expect_err("a second capsule was handed out before later batches completed");
        assert_eq!(
            ordered_with_the_first_still_out,
            ["begins", "ends", "begins", "begins"],
            "a second capsule's refusal ended the rewrite of the first, still out"
        );
    });
}
