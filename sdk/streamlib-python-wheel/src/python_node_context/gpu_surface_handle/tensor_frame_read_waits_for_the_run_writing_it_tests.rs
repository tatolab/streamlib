// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame of a pooled tensor carries the value a run of its writer signals
//! on the tensor's completion timeline: the writer's reply names it, the
//! descriptor of the frame the writer publishes carries it, and a read of the
//! frame through its pool claim table waits for it on the imported
//! `produce_done` timeline, refused by name once the wait runs out. A
//! read-only capsule over a frame this helper read waits, the same way, for
//! a run of its own that writes the frame after the read, as one over a
//! tensor of no node output pool does.

use std::time::Duration;

use pyo3::types::{PyDict, PyModule};
use streamlib::sdk::context::{
    GpuPoolClaimTableRowLease, GpuPoolClaimTablesOfOnePool, GpuPoolSlotFrameDescriptorBody,
};
use streamlib::sdk::engine::host_rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

use super::tensor_cpu_door_tests::register_the_tensor_with_its_completion_timeline;
use super::*;
use crate::python_helper_process_pixel_exchange::{
    HelperCheckedOutSurface, HelperProcessGpuExchangeClient, copy_pass_wire_entry,
};
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

/// The value the scripted run names on the tensor's timeline.
const THE_VALUE_THE_RUN_SIGNALS: u64 = 1;
/// The bound on a read's wait while the run's write is undone, so the read is
/// seen refused before the test does the write.
const A_READ_WAITS_AT_MOST_WHILE_UNDONE: Duration = Duration::from_millis(200);

/// Stands in for the parent's escalate channel: answers a list with a reply
/// naming `timeline_value` on the completion timeline of the tensor
/// `surface_id` names, as a run binding it does.
const SCRIPTED_PARENT_SOURCE: &std::ffi::CStr = c"
class ScriptedParent:
    def __init__(self, surface_id, timeline_value):
        self.surface_id = surface_id
        self.timeline_value = timeline_value

    def __call__(self, op, timeout_seconds=None):
        if op['op'] == 'declare_frame_program':
            return {
                'batch_number': 1,
                'gpu_times_of_completed_batches': [],
                'tensor_completions_after_the_run': [
                    {'surface_id': self.surface_id, 'timeline_value': self.timeline_value},
                ],
            }
        if op['op'] == 'release_handle':
            return None
        raise RuntimeError('the scripted parent was asked ' + op['op'])
";

/// A tensor pool slot registered with its `produce_done` timeline, its frame
/// of generation 1 published in the pool's claim table.
struct ATensorFrameUnderTest {
    host_device: std::sync::Arc<HostVulkanDevice>,
    produce_done: HostVulkanTimelineSemaphore,
    share: SurfaceShareUnderTest,
    frame_id: String,
    frame: GpuPoolSlotFrameDescriptorBody,
    _row_lease: GpuPoolClaimTableRowLease,
    _claim_tables_of_the_pool: GpuPoolClaimTablesOfOnePool,
    _registered: (
        streamlib::sdk::engine::host_rhi::HostVulkanBuffer,
        streamlib_surface_client::SurfaceShareConnection,
    ),
}

impl ATensorFrameUnderTest {
    /// `None`, having printed the skip line, where the device exports no
    /// timeline semaphore.
    fn published(label: &str) -> Option<Self> {
        let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
        if !host_device.supports_semaphore_export() {
            println!(
                "hardware test skipped, needing timeline semaphore export: {} exports none",
                host_device.name()
            );
            return None;
        }
        let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
            .expect("an exportable produce_done timeline");
        let share = SurfaceShareUnderTest::start(label);
        let pool_slot_key = format!("{label}-slot");
        let registered = register_the_tensor_with_its_completion_timeline(
            &share,
            &host_device,
            &pool_slot_key,
            Some(&produce_done),
        );
        let mut claim_tables_of_the_pool = GpuPoolClaimTablesOfOnePool::named(label);
        let row_lease = claim_tables_of_the_pool
            .lease_a_row_for_a_slot(
                share.check_out_leases().gpu_pool_claim_tables(),
                &pool_slot_key,
            )
            .expect("the pool leases its slot a row");
        row_lease.row().publish_generation(1);
        share.publish_frame_generation_over_a_registered_pool_slot(&pool_slot_key, 1);
        let frame = GpuPoolSlotFrameDescriptorBody {
            pool: row_lease.table().pool_uuid(),
            slot: row_lease.row_index(),
            generation: 1,
            timeline_value: 0,
            image_layout: 0,
        };
        Some(Self {
            host_device,
            produce_done,
            share,
            frame_id: format!("{pool_slot_key}#1"),
            frame,
            _row_lease: row_lease,
            _claim_tables_of_the_pool: claim_tables_of_the_pool,
            _registered: registered,
        })
    }

    /// A helper whose scripted parent names the run's value on the tensor.
    fn a_helper(
        &self,
        python: Python<'_>,
        label: &str,
    ) -> std::sync::Arc<HelperProcessGpuExchangeClient> {
        let parent = PyModule::from_code(
            python,
            SCRIPTED_PARENT_SOURCE,
            c"scripted_parent.py",
            c"scripted_parent",
        )
        .expect("the fake parent's source compiles")
        .getattr("ScriptedParent")
        .expect("the module defines it")
        .call1((
            self.frame_id.as_str(),
            THE_VALUE_THE_RUN_SIGNALS.to_string(),
        ))
        .expect("the fake parent constructs")
        .unbind();
        self.share.exchange_client_labeled_importing_on_answered_by(
            label,
            Ok(self.host_device.physical_device_uuid()),
            parent,
        )
    }

    /// `helper`'s run of a list binding the frame, which its scripted parent
    /// answers naming the run's value on the tensor.
    fn run_a_list_binding_it(&self, python: Python<'_>, helper: &HelperProcessGpuExchangeClient) {
        let pass = copy_pass_wire_entry(python, &self.frame_id, "texture-copied-into", None)
            .expect("a pass's wire entry");
        helper
            .run_one_pass(python, &pass)
            .expect("the parent answers the list");
    }
}

/// A writer acquires a frame of a pooled tensor and runs a list whose reply
/// names the value it signals on the tensor; the descriptor of the frame it
/// publishes carries that value. A reader of that frame through the pool's
/// claim table is refused, naming the value, while the timeline stands short
/// of it, and reads the frame once the timeline reaches it.
///
/// Fail-without-fix: record no tensor completion off a run's reply, and the
/// descriptor names 0; read a frame its descriptor names as one whose write
/// is done, and the read while the write is undone returns.
#[test]
fn a_tensor_frame_read_through_its_claim_table_waits_for_the_run_writing_it() {
    let Some(tensor) = ATensorFrameUnderTest::published("tensor-frame-read-waits") else {
        return;
    };
    Python::initialize();
    let published_descriptor = Python::attach(|python| {
        let writer = tensor.a_helper(python, "tensor-frame-writer");
        let pooled_frame = PyDict::new(python);
        pooled_frame
            .set_item(
                "pool",
                streamlib_surface_client::gpu_pool_uuid_wire_name(&tensor.frame.pool),
            )
            .expect("a dict item");
        pooled_frame
            .set_item("slot", tensor.frame.slot)
            .expect("a dict item");
        pooled_frame
            .set_item("generation", "1")
            .expect("a dict item");
        writer
            .note_the_pooled_frame_an_acquire_answered(
                &tensor.frame_id,
                Some(pooled_frame.as_any()),
            )
            .expect("the acquire's frame is noted");
        tensor.run_a_list_binding_it(python, &writer);
        writer
            .descriptor_of_the_pooled_gpu_frame_named(&tensor.frame_id)
            .expect("the writer knows the frame it acquired")
    });
    let reader = tensor.share.exchange_client_labeled_importing_on(
        "tensor-frame-reader",
        Ok(tensor.host_device.physical_device_uuid()),
    );
    reader
        .note_and_claim_the_pooled_gpu_frame_a_read_carries(published_descriptor)
        .expect("the frame fetches the pool's claim table")
        .expect("the read claims its frame");

    reader.read_waits_for_its_producers_write_at_most(Some(A_READ_WAITS_AT_MOST_WHILE_UNDONE));
    let read_while_undone = std::sync::Arc::clone(&reader).check_out_and_import(&tensor.frame_id);
    reader.read_waits_for_its_producers_write_at_most(None);
    tensor
        .produce_done
        .signal_host(THE_VALUE_THE_RUN_SIGNALS)
        .expect("the run's write is done");
    let read = std::sync::Arc::clone(&reader).check_out_and_import(&tensor.frame_id);

    assert_eq!(
        published_descriptor.timeline_value, THE_VALUE_THE_RUN_SIGNALS,
        "the descriptor of the frame the writer publishes does not carry the value its run \
         signals"
    );
    let refusal = match read_while_undone {
        Ok(_) => panic!("the reader read the tensor frame before the run writing it was done"),
        Err(refusal) => refusal.to_string(),
    };
    assert!(
        refusal.contains("did not reach 1"),
        "the read while the write is undone was refused for another reason: {refusal}"
    );
    assert!(
        matches!(
            read.expect("the read returns once the write is done"),
            HelperCheckedOutSurface::StorageBuffer(_)
        ),
        "a storage_buffer registration reads as a tensor"
    );
}

/// A helper reads a frame of a pooled tensor through its claim table, then
/// runs a list whose reply names a value on the tensor, as a list writing it
/// does. A read-only capsule over the frame is refused, naming the value,
/// while the timeline stands short of it, and is handed out once it reaches
/// it.
///
/// Fail-without-fix: hand a read-only capsule out without the wait, and the
/// first capsule is handed out while the run may still write the tensor.
#[test]
fn a_read_only_tensor_capsule_waits_for_this_helpers_run_writing_it() {
    let Some(tensor) = ATensorFrameUnderTest::published("tensor-read-only-capsule-waits") else {
        return;
    };
    Python::initialize();
    Python::attach(|python| {
        let helper = tensor.a_helper(python, "tensor-read-only-capsule-reader");
        helper
            .note_and_claim_the_pooled_gpu_frame_a_read_carries(tensor.frame)
            .expect("the frame fetches the pool's claim table")
            .expect("the read claims its frame");
        let checked_out = python
            .detach(|| std::sync::Arc::clone(&helper).check_out_and_import(&tensor.frame_id))
            .expect("the frame, its write done, is read");
        tensor.run_a_list_binding_it(python, &helper);
        helper.read_waits_for_its_producers_write_at_most(Some(A_READ_WAITS_AT_MOST_WHILE_UNDONE));
        let handle = Bound::new(
            python,
            PythonGpuSurfaceHandle::from_helper_checked_out_surface(checked_out),
        )
        .expect("the handle binds");

        let while_undone = handle.call_method0("__dlpack__");
        tensor
            .produce_done
            .signal_host(THE_VALUE_THE_RUN_SIGNALS)
            .expect("the run's write is done");
        let once_done = handle.call_method0("__dlpack__");
        handle.call_method0("close").expect("the handle closes");

        let refusal = while_undone
            .expect_err("the read-only capsule was handed out before the run writing it was done");
        assert!(
            refusal.to_string().contains("did not reach 1"),
            "the capsule was refused for another reason: {refusal}"
        );
        once_done.expect("the capsule is handed out once the run's write is done");
    });
}

/// A helper checks out a tensor of no node output pool, then runs a list whose
/// reply names a value on the tensor, as a list writing it does. A read-only
/// capsule over the tensor is refused, naming the value, while the timeline
/// stands short of it, and is handed out once it reaches it.
///
/// Fail-without-fix: keep a run's value only on the descriptors of pooled
/// frames, and the capsule over a tensor of no pool waits for nothing, handed
/// out while the run may still write the tensor.
#[test]
fn a_read_only_capsule_over_a_tensor_of_no_pool_waits_for_this_helpers_run_writing_it() {
    let host_device = HostVulkanDevice::new().expect("the rig must have a Vulkan device");
    if !host_device.supports_semaphore_export() {
        println!(
            "hardware test skipped, needing timeline semaphore export: {} exports none",
            host_device.name()
        );
        return;
    }
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    let share = SurfaceShareUnderTest::start("tensor-of-no-pool-capsule-waits");
    let tensor_surface_id = "a-tensor-of-no-pool";
    let _registered = register_the_tensor_with_its_completion_timeline(
        &share,
        &host_device,
        tensor_surface_id,
        Some(&produce_done),
    );
    Python::initialize();
    Python::attach(|python| {
        let parent = PyModule::from_code(
            python,
            SCRIPTED_PARENT_SOURCE,
            c"scripted_parent.py",
            c"scripted_parent",
        )
        .expect("the fake parent's source compiles")
        .getattr("ScriptedParent")
        .expect("the module defines it")
        .call1((tensor_surface_id, THE_VALUE_THE_RUN_SIGNALS.to_string()))
        .expect("the fake parent constructs")
        .unbind();
        let helper = share.exchange_client_labeled_importing_on_answered_by(
            "tensor-of-no-pool-capsule-reader",
            Ok(host_device.physical_device_uuid()),
            parent,
        );
        let checked_out = python
            .detach(|| std::sync::Arc::clone(&helper).check_out_and_import(tensor_surface_id))
            .expect("the tensor, no run of this helper binding it yet, is read");
        let pass = copy_pass_wire_entry(python, tensor_surface_id, "texture-copied-into", None)
            .expect("a pass's wire entry");
        helper
            .run_one_pass(python, &pass)
            .expect("the parent answers the list");
        helper.read_waits_for_its_producers_write_at_most(Some(A_READ_WAITS_AT_MOST_WHILE_UNDONE));
        let handle = Bound::new(
            python,
            PythonGpuSurfaceHandle::from_helper_checked_out_surface(checked_out),
        )
        .expect("the handle binds");

        let while_undone = handle.call_method0("__dlpack__");
        produce_done
            .signal_host(THE_VALUE_THE_RUN_SIGNALS)
            .expect("the run's write is done");
        let once_done = handle.call_method0("__dlpack__");
        handle.call_method0("close").expect("the handle closes");

        let refusal = while_undone.expect_err(
            "the read-only capsule over a tensor of no pool was handed out before the run \
             writing it was done",
        );
        assert!(
            refusal.to_string().contains("did not reach 1"),
            "the capsule was refused for another reason: {refusal}"
        );
        once_done.expect("the capsule is handed out once the run's write is done");
    });
}
