// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The CPU door over a tensor storage buffer a helper checked out: a
//! read-only lock, then a host DLPack request, reads the numbers the engine
//! copied into the tensor's readback staging, laid out as the tensor.

use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::net::UnixStream;

use pyo3::types::{PyDict, PyModule};
use streamlib::sdk::engine::host_rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTimelineSemaphore,
};
use streamlib_adapter_cuda::dlpack::{DataTypeCode, DeviceType, ManagedTensorVersioned};

use super::*;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

const TENSOR_ROWS: usize = 6;
const TENSOR_COLUMNS: usize = 3;
const TENSOR_BYTE_SIZE: u64 = (TENSOR_ROWS * TENSOR_COLUMNS * 4) as u64;

/// Stands in for the parent's escalate channel: answers each op from a table
/// and records which ops were asked.
const RECORDING_PARENT_SOURCE: &std::ffi::CStr = c"
class RecordingParent:
    def __init__(self, answers):
        self.answers = answers
        self.ops_asked = []

    def __call__(self, op):
        self.ops_asked.append(op['op'])
        if op['op'] not in self.answers:
            raise RuntimeError('this fake parent has no answer for ' + op['op'])
        return self.answers[op['op']]
";

fn the_numbers_the_engine_copied() -> Vec<f32> {
    (0..TENSOR_ROWS * TENSOR_COLUMNS)
        .map(|index| index as f32 * 0.5 - 1.0)
        .collect()
}

/// Registers `request` with `fds` and keeps the connection that holds it.
fn register(
    share: &SurfaceShareUnderTest,
    request: serde_json::Value,
    fds: &[OwnedFd],
) -> UnixStream {
    let publisher = streamlib_surface_client::connect_to_surface_share_socket(&share.socket_path)
        .expect("a publisher connection");
    let raw_fds: Vec<i32> = fds.iter().map(|fd| fd.as_raw_fd()).collect();
    let (response, _no_reply_fds) =
        streamlib_surface_client::send_request_with_fds(&publisher, &request, &raw_fds, 0)
            .expect("the registration is answered");
    assert!(
        response.get("error").is_none(),
        "the service refused it: {response}"
    );
    publisher
}

fn exported_memory_fd(buffer: &HostVulkanBuffer) -> OwnedFd {
    // SAFETY: each export mints a fresh fd this test owns.
    unsafe {
        OwnedFd::from_raw_fd(
            buffer
                .export_opaque_fd_memory()
                .expect("the memory exports"),
        )
    }
}

/// The device-local tensor the producer writes, as the engine registers it.
pub(super) fn register_the_tensor(
    share: &SurfaceShareUnderTest,
    host_device: &std::sync::Arc<HostVulkanDevice>,
    tensor_surface_id: &str,
) -> (HostVulkanBuffer, UnixStream) {
    register_the_tensor_with_its_completion_timeline(share, host_device, tensor_surface_id, None)
}

/// As [`register_the_tensor`], with `produce_done`, the completion timeline
/// every batch of the engine binding the tensor signals, crossing beside it
/// where given.
pub(super) fn register_the_tensor_with_its_completion_timeline(
    share: &SurfaceShareUnderTest,
    host_device: &std::sync::Arc<HostVulkanDevice>,
    tensor_surface_id: &str,
    produce_done: Option<&HostVulkanTimelineSemaphore>,
) -> (HostVulkanBuffer, UnixStream) {
    let tensor_memory = HostVulkanBuffer::new_opaque_fd_export(host_device, TENSOR_BYTE_SIZE)
        .expect("an OPAQUE_FD tensor allocation");
    let mut fds = vec![exported_memory_fd(&tensor_memory)];
    fds.extend(produce_done.map(|produce_done| {
        // SAFETY: each export mints a fresh fd this test owns.
        unsafe {
            OwnedFd::from_raw_fd(
                produce_done
                    .export_opaque_fd()
                    .expect("the produce_done timeline exports"),
            )
        }
    }));
    let held = register(
        share,
        serde_json::json!({
            "op": "register",
            "surface_id": tensor_surface_id,
            "runtime_id": "engine:tensor-cpu-door-under-test",
            "resource_type": "storage_buffer",
            "handle_type": "opaque_fd",
            "plane_sizes": [TENSOR_BYTE_SIZE],
            "plane_offsets": [0],
            "plane_strides": [0],
            "vk_memory_type_index": tensor_memory
                .vma_allocation_memory_type_index()
                .expect("a VMA allocation states its memory type"),
            "exporting_device_uuid": streamlib_consumer_rhi::lowercase_hex_of_vulkan_device_uuid(
                host_device.physical_device_uuid(),
            ),
            "shape": [TENSOR_ROWS, TENSOR_COLUMNS],
            "dtype": "float32",
            "has_produce_done_fd": produce_done.is_some(),
            "has_consume_done_fd": false,
        }),
        &fds,
    );
    (tensor_memory, held)
}

/// The tensor's host-visible readback staging after the engine's copy, as
/// the engine registers it: its bytes, and no pixel shape.
fn register_the_copied_staging(
    share: &SurfaceShareUnderTest,
    host_device: &std::sync::Arc<HostVulkanDevice>,
    staging_share_id: &str,
) -> (HostVulkanBuffer, UnixStream) {
    let staging = HostVulkanBuffer::new_opaque_fd_export_host_cached(host_device, TENSOR_BYTE_SIZE)
        .expect("a host-visible OPAQUE_FD staging");
    let numbers = the_numbers_the_engine_copied();
    // SAFETY: the staging is a live mapping of TENSOR_BYTE_SIZE bytes, which
    // is exactly the numbers' size.
    unsafe {
        std::ptr::copy_nonoverlapping(
            numbers.as_ptr().cast::<u8>(),
            staging.mapped_ptr(),
            TENSOR_BYTE_SIZE as usize,
        )
    };
    let held = register(
        share,
        serde_json::json!({
            "op": "register",
            "surface_id": staging_share_id,
            "runtime_id": "engine:tensor-cpu-door-under-test",
            "width": 0,
            "height": 0,
            "format": null,
            "resource_type": "pixel_buffer",
            "handle_type": "opaque_fd",
            "plane_sizes": [TENSOR_BYTE_SIZE],
            "plane_offsets": [0],
            "has_produce_done_fd": false,
            "has_consume_done_fd": false,
            "vk_memory_type_index": staging
                .vma_allocation_memory_type_index()
                .expect("a VMA allocation states its memory type"),
        }),
        &[exported_memory_fd(&staging)],
    );
    (staging, held)
}

/// What the parent answers for a tensor's readback staging: its byte size,
/// and no width, height, format or row pitch.
fn readback_answers<'py>(
    python: Python<'py>,
    staging_share_id: &str,
    host_device: &HostVulkanDevice,
) -> Bound<'py, PyDict> {
    let opened = PyDict::new(python);
    opened.set_item("handle_id", staging_share_id).unwrap();
    opened.set_item("format", python.None()).unwrap();
    opened
        .set_item("staging_byte_size", TENSOR_BYTE_SIZE.to_string())
        .unwrap();
    opened.set_item("writable", false).unwrap();
    opened
        .set_item(
            "exporting_device_uuid",
            streamlib_consumer_rhi::lowercase_hex_of_vulkan_device_uuid(
                host_device.physical_device_uuid(),
            ),
        )
        .unwrap();
    let copied = PyDict::new(python);
    copied.set_item("handle_id", staging_share_id).unwrap();
    let answers = PyDict::new(python);
    answers
        .set_item("open_cpu_readback_staging", opened)
        .unwrap();
    answers.set_item("run_cpu_readback_copy", copied).unwrap();
    answers
}

#[test]
fn a_read_only_lock_reads_a_tensors_numbers_through_its_readback_staging() {
    let host_device = match HostVulkanDevice::new() {
        Ok(host_device) => host_device,
        Err(unavailable) => {
            tracing::warn!("skipping: no host Vulkan device ({unavailable})");
            return;
        }
    };
    let share = SurfaceShareUnderTest::start("tensor-cpu-door");
    let tensor_surface_id = "tensor-cpu-door-under-test";
    let staging_share_id = "tensor-cpu-door-under-test-hostvisible";
    let (_tensor_memory, _held_tensor) =
        register_the_tensor(&share, &host_device, tensor_surface_id);
    let (_staging, _held_staging) =
        register_the_copied_staging(&share, &host_device, staging_share_id);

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
        .call1((readback_answers(python, staging_share_id, &host_device),))
        .expect("the fake parent constructs")
        .unbind()
    });
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "tensor-cpu-door",
        Ok(host_device.physical_device_uuid()),
        Python::attach(|python| parent.clone_ref(python)),
    );
    let checked_out = exchange_client
        .check_out_and_import(tensor_surface_id)
        .expect("a tensor storage buffer checks out");

    Python::attach(|python| {
        let handle = Bound::new(
            python,
            PythonGpuSurfaceHandle::from_helper_checked_out_surface(checked_out),
        )
        .expect("the handle binds");

        let write_lock = PyDict::new(python);
        write_lock.set_item("read_only", false).unwrap();
        let refused = handle
            .call_method("lock", (), Some(&write_lock))
            .expect_err("a tensor's CPU door takes no write");
        assert!(
            refused.to_string().contains("read-only"),
            "the refusal says the door is read-only: {refused}"
        );

        let read_lock = PyDict::new(python);
        read_lock.set_item("read_only", true).unwrap();
        handle
            .call_method("lock", (), Some(&read_lock))
            .expect("a tensor takes a read-only lock");
        let host_request = PyDict::new(python);
        host_request
            .set_item("dl_device", (DeviceType::Cpu as i32, 0))
            .unwrap();
        // The versioned exchange numpy's `from_dlpack(device="cpu")` asks for.
        host_request.set_item("max_version", (1, 0)).unwrap();
        let capsule = handle
            .call_method("__dlpack__", (), Some(&host_request))
            .expect("a locked tensor answers a host request");

        // SAFETY: a versioned DLPack capsule holds a ManagedTensorVersioned that
        // lives until the capsule is collected, after these reads.
        let read = unsafe {
            let managed =
                pyo3::ffi::PyCapsule_GetPointer(capsule.as_ptr(), c"dltensor_versioned".as_ptr())
                    as *const ManagedTensorVersioned;
            assert!(!managed.is_null(), "the capsule holds a DLPack tensor");
            let tensor = &(*managed).dl_tensor;
            assert_eq!(tensor.device.device_type, DeviceType::Cpu);
            assert_eq!(tensor.dtype.code, DataTypeCode::Float);
            assert_eq!(tensor.dtype.bits, 32);
            let shape = std::slice::from_raw_parts(tensor.shape, tensor.ndim as usize);
            assert_eq!(shape, [TENSOR_ROWS as i64, TENSOR_COLUMNS as i64]);
            std::slice::from_raw_parts(
                tensor
                    .data
                    .cast::<u8>()
                    .add(tensor.byte_offset as usize)
                    .cast::<f32>(),
                TENSOR_ROWS * TENSOR_COLUMNS,
            )
            .to_vec()
        };
        assert_eq!(
            read,
            the_numbers_the_engine_copied(),
            "the numbers, in order"
        );
        drop(capsule);
        handle.call_method0("unlock").expect("the lock closes");

        let ops_asked: Vec<String> = parent
            .bind(python)
            .getattr("ops_asked")
            .and_then(|ops| ops.extract())
            .expect("op names are strings");
        assert_eq!(
            ops_asked,
            ["open_cpu_readback_staging", "run_cpu_readback_copy"]
        );
    });
}
