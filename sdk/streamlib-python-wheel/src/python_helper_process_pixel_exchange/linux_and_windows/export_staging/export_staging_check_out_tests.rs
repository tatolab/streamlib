// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::types::PyModule;
use streamlib::sdk::engine::host_rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::rhi::TextureFormat;

use super::*;
use crate::python_gpu_surface_pixel_exchange::{
    GpuSurfaceOwnedMemory, read_the_frame_into_its_cpu_staging,
};
use crate::python_helper_process_pixel_exchange::{
    HelperAcquiredTexture, HelperCheckedOutSurface, HelperSurfaceReleaseDebt,
};
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

const STAGING_WIDTH: u32 = 64;
const STAGING_HEIGHT: u32 = 16;
const STAGING_BYTE_SIZE: u64 = 64 * 4 * 16;
const ENGINE_COPIED_STAMP: u8 = 0x5D;

/// Stands in for the parent's escalate channel: answers each op from a table
/// and records which ops were asked, so a test can prove nothing escalated.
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

fn recording_parent_answering(python: Python<'_>, answers: &Bound<'_, PyDict>) -> Py<PyAny> {
    PyModule::from_code(
        python,
        RECORDING_PARENT_SOURCE,
        c"recording_parent.py",
        c"recording_parent",
    )
    .expect("the fake parent's source compiles")
    .getattr("RecordingParent")
    .expect("the module defines it")
    .call1((answers,))
    .expect("the fake parent constructs")
    .unbind()
}

fn ops_the_parent_was_asked(python: Python<'_>, parent: &Py<PyAny>) -> Vec<String> {
    parent
        .bind(python)
        .getattr("ops_asked")
        .expect("the fake parent records its ops")
        .extract()
        .expect("op names are strings")
}

/// A host-visible OPAQUE_FD staging the engine has copied a frame into,
/// registered with the service the way the engine's surface store
/// registers one — the staging fd, then the copy timeline's when one
/// crosses. The returned connection holds the registration alive.
fn register_a_copied_staging(
    share: &SurfaceShareUnderTest,
    host_device: &std::sync::Arc<HostVulkanDevice>,
    staging_share_id: &str,
    copy_done: Option<&HostVulkanTimelineSemaphore>,
) -> (
    HostVulkanBuffer,
    streamlib_surface_client::SurfaceShareConnection,
) {
    let staging = HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached(
        host_device,
        STAGING_BYTE_SIZE,
    )
    .expect("a host-visible OPAQUE_FD staging");
    // SAFETY: the staging is a live mapping of STAGING_BYTE_SIZE bytes.
    unsafe {
        std::ptr::write_bytes(
            staging.mapped_ptr(),
            ENGINE_COPIED_STAMP,
            STAGING_BYTE_SIZE as usize,
        )
    };
    let memory_type_index = staging
        .vma_allocation_memory_type_index()
        .expect("a VMA allocation states its memory type");
    let mut registered_fds = vec![
        staging
            .export_opaque_handle_to_memory()
            .expect("the staging exports"),
    ];
    if let Some(copy_done) = copy_done {
        registered_fds.push(
            copy_done
                .export_opaque_handle()
                .expect("the timeline exports"),
        );
    }

    let (_response, publisher) = share.ask_over_a_connection_of_its_own(
        &serde_json::json!({
            "op": "register",
            "surface_id": staging_share_id,
            "runtime_id": "engine:export-staging-check-out-under-test",
            "width": STAGING_WIDTH,
            "height": STAGING_HEIGHT,
            "format": PixelFormat::Rgba32.wire_name(),
            "resource_type": "pixel_buffer",
            "handle_type": "opaque_fd",
            "plane_sizes": [STAGING_BYTE_SIZE],
            "plane_offsets": [0],
            "has_produce_done_fd": copy_done.is_some(),
            "has_consume_done_fd": false,
            "vk_memory_type_index": memory_type_index,
        }),
        &registered_fds,
    );
    (staging, publisher)
}

/// The parent's answers for a CPU-readback staging opened and copied once,
/// the copy answering `answered_timeline_value`.
fn readback_answers<'py>(
    python: Python<'py>,
    staging_share_id: &str,
    host_device: &HostVulkanDevice,
    answered_timeline_value: Option<&str>,
) -> Bound<'py, PyDict> {
    let opened = PyDict::new(python);
    opened.set_item("handle_id", staging_share_id).unwrap();
    opened.set_item("width", STAGING_WIDTH).unwrap();
    opened.set_item("height", STAGING_HEIGHT).unwrap();
    opened
        .set_item("format", PixelFormat::Rgba32.wire_name())
        .unwrap();
    opened
        .set_item("staging_byte_size", STAGING_BYTE_SIZE.to_string())
        .unwrap();
    opened
        .set_item(
            "bytes_per_row",
            (STAGING_BYTE_SIZE / u64::from(STAGING_HEIGHT)).to_string(),
        )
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
    if let Some(answered_timeline_value) = answered_timeline_value {
        copied
            .set_item("timeline_value", answered_timeline_value)
            .unwrap();
    }
    let answers = PyDict::new(python);
    answers
        .set_item("open_cpu_readback_staging", opened)
        .unwrap();
    answers.set_item("run_cpu_readback_copy", copied).unwrap();
    answers
}

fn host_device_or_skip() -> Option<std::sync::Arc<HostVulkanDevice>> {
    match HostVulkanDevice::new() {
        Ok(host_device) => Some(host_device),
        Err(unavailable) => {
            println!("skipping: no host Vulkan device ({unavailable})");
            None
        }
    }
}

/// On a device that exports no timeline the staging is registered alone and
/// the copy's reply carries no value: the check-out takes the one fd, the
/// copy waits on nothing, and the mapping holds the engine's frame the
/// moment the reply lands. Needs a Vulkan device; skips where none comes up.
#[test]
fn a_staging_without_a_timeline_reads_after_the_reply() {
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    let share = SurfaceShareUnderTest::start("staging-no-timeline");
    let staging_share_id = "staging-without-a-timeline-under-test";
    let (_staging, _held_registration) =
        register_a_copied_staging(&share, &host_device, staging_share_id, None);

    Python::initialize();
    let parent = Python::attach(|python| {
        let answers = readback_answers(python, staging_share_id, &host_device, None);
        recording_parent_answering(python, &answers)
    });
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "staging-no-timeline",
        Ok(host_device.physical_device_uuid()),
        Python::attach(|python| parent.clone_ref(python)),
    );

    Python::attach(|python| {
        let export = exchange_client
            .open_cpu_readback_export(python, staging_share_id)
            .expect("a staging registered without a timeline checks out on its one fd");
        assert!(
            export.copy_done.is_none(),
            "no timeline was registered, so none may be imported"
        );
        exchange_client
            .run_cpu_readback_copy(
                python,
                CpuReadbackCopyDirection::SurfaceIntoStaging,
                staging_share_id,
                &export,
            )
            .expect("a copy answering no timeline value waits on nothing");
        // SAFETY: the import maps the staging's STAGING_BYTE_SIZE bytes.
        let read_after_the_reply = unsafe {
            std::slice::from_raw_parts(
                export.consumer_buffer.mapped_ptr(),
                STAGING_BYTE_SIZE as usize,
            )
        };
        assert!(
            read_after_the_reply
                .iter()
                .all(|byte| *byte == ENGINE_COPIED_STAMP),
            "the helper must map the engine's staging, not a fresh allocation"
        );
        assert_eq!(
            ops_the_parent_was_asked(python, &parent),
            ["open_cpu_readback_staging", "run_cpu_readback_copy"]
        );
    });
}

/// A copy answering a timeline value over a staging checked out with no
/// timeline is a parent the check-out disagrees with: refused by name,
/// never read past.
#[test]
fn a_timeline_value_answered_for_a_staging_checked_out_without_one_is_refused() {
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    let share = SurfaceShareUnderTest::start("staging-stray-value");
    let staging_share_id = "staging-answered-a-stray-value-under-test";
    let (_staging, _held_registration) =
        register_a_copied_staging(&share, &host_device, staging_share_id, None);

    Python::initialize();
    let parent = Python::attach(|python| {
        let answers = readback_answers(python, staging_share_id, &host_device, Some("1"));
        recording_parent_answering(python, &answers)
    });
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "staging-stray-value",
        Ok(host_device.physical_device_uuid()),
        parent,
    );

    Python::attach(|python| {
        let export = exchange_client
            .open_cpu_readback_export(python, staging_share_id)
            .expect("the staging checks out");
        let refusal = exchange_client
            .run_cpu_readback_copy(
                python,
                CpuReadbackCopyDirection::SurfaceIntoStaging,
                staging_share_id,
                &export,
            )
            .expect_err("a value with no timeline to wait on must be refused")
            .to_string();
        assert!(
            refusal.contains("checked out with no timeline") && refusal.contains(staging_share_id),
            "the refusal names the disagreement and the surface: {refusal}"
        );
    });
}

/// Where the device exports a timeline the staging crosses with it, the
/// check-out imports it, and the copy waits for the answered value — and a
/// reply that leaves the value out is refused rather than read past. Skips
/// on a device that exports no timeline, which has no such registration.
#[test]
fn a_staging_with_its_timeline_waits_for_the_answered_value_and_refuses_a_reply_without_one() {
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    if !host_device.supports_semaphore_export() {
        println!(
            "skipping: {} exports no timeline semaphore, so no staging crosses with one",
            host_device.name()
        );
        return;
    }
    let copy_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("a device that exports a timeline mints one");
    copy_done.signal_host(1).expect("the copy signals value 1");
    let share = SurfaceShareUnderTest::start("staging-with-timeline");

    for answered_timeline_value in [Some("1"), None] {
        let staging_share_id = match answered_timeline_value {
            Some(_) => "staging-with-a-timeline-answered-under-test",
            None => "staging-with-a-timeline-unanswered-under-test",
        };
        let (_staging, _held_registration) =
            register_a_copied_staging(&share, &host_device, staging_share_id, Some(&copy_done));
        Python::initialize();
        let parent = Python::attach(|python| {
            let answers = readback_answers(
                python,
                staging_share_id,
                &host_device,
                answered_timeline_value,
            );
            recording_parent_answering(python, &answers)
        });
        let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
            staging_share_id,
            Ok(host_device.physical_device_uuid()),
            parent,
        );

        Python::attach(|python| {
            let export = exchange_client
                .open_cpu_readback_export(python, staging_share_id)
                .expect("a staging registered with its timeline checks out on two fds");
            assert!(
                export.copy_done.is_some(),
                "the registered timeline is imported"
            );
            let copied = exchange_client.run_cpu_readback_copy(
                python,
                CpuReadbackCopyDirection::SurfaceIntoStaging,
                staging_share_id,
                &export,
            );
            match answered_timeline_value {
                Some(_) => copied.expect("the answered value was already signaled"),
                None => {
                    let refusal = copied
                        .expect_err("a reply with no value over an imported timeline")
                        .to_string();
                    assert!(
                        refusal.contains("answered no timeline value"),
                        "the refusal names the missing value: {refusal}"
                    );
                }
            }
        });
    }
}

/// The device-tensor doors all open the device export, and on a software
/// device it refuses by the device's name before the parent is asked for
/// anything — no staging opens for a tensor no GPU package can import. On a
/// hardware device the same call goes on to ask the parent.
#[test]
fn as_device_tensor_refuses_on_a_software_device_naming_it_before_any_staging_opens() {
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    let share = SurfaceShareUnderTest::start("device-export-software");
    Python::initialize();
    let parent = Python::attach(|python| recording_parent_answering(python, &PyDict::new(python)));
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "device-export-software",
        Ok(host_device.physical_device_uuid()),
        Python::attach(|python| parent.clone_ref(python)),
    );

    Python::attach(|python| {
        let refusal = exchange_client
            .open_device_export(python, "frame-under-test")
            .err()
            .expect("the fake parent answers nothing, so no device export can open")
            .to_string();
        let ops_asked = ops_the_parent_was_asked(python, &parent);
        if host_device.device_is_software() {
            assert!(
                refusal.contains(&host_device.name()) && refusal.contains("software"),
                "the refusal names the software device: {refusal}"
            );
            assert!(
                ops_asked.is_empty(),
                "nothing may escalate on a software device, yet the parent was asked {ops_asked:?}"
            );
        } else {
            assert!(
                !refusal.contains("software Vulkan device"),
                "{} is a hardware device and must not be refused as software: {refusal}",
                host_device.name()
            );
            assert_eq!(ops_asked, ["open_device_export_staging"]);
        }
    });
}

/// A tensor storage buffer's capsule reaches CUDA through the buffer's own
/// import, and on a software device that import refuses by the device's name
/// before CUDA is asked anything. On a hardware device the same call reaches
/// CUDA, whatever CUDA then answers.
#[test]
fn a_tensor_storage_buffers_cuda_import_refuses_on_a_software_device_naming_it() {
    const TENSOR_ELEMENT_COUNT: u64 = 64;
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    let tensor_byte_size = TENSOR_ELEMENT_COUNT * 4;
    let tensor_memory =
        HostVulkanBuffer::new_exported_as_an_opaque_handle(&host_device, tensor_byte_size)
            .expect("an OPAQUE_FD tensor allocation");
    let memory_type_index = tensor_memory
        .vma_allocation_memory_type_index()
        .expect("a VMA allocation states its memory type");
    let tensor_memory_fd = tensor_memory
        .export_opaque_handle_to_memory()
        .expect("the tensor memory exports");
    let share = SurfaceShareUnderTest::start("tensor-software");
    let tensor_surface_id = "tensor-storage-buffer-under-test";
    let (_response, _publisher) = share.ask_over_a_connection_of_its_own(
        &serde_json::json!({
            "op": "register",
            "surface_id": tensor_surface_id,
            "runtime_id": "engine:tensor-storage-buffer-under-test",
            "resource_type": "storage_buffer",
            "handle_type": "opaque_fd",
            "plane_sizes": [tensor_byte_size],
            "plane_offsets": [0],
            "plane_strides": [0],
            "vk_memory_type_index": memory_type_index,
            "exporting_device_uuid": streamlib_consumer_rhi::lowercase_hex_of_vulkan_device_uuid(
                host_device.physical_device_uuid(),
            ),
            "shape": [TENSOR_ELEMENT_COUNT],
            "dtype": "float32",
        }),
        &[tensor_memory_fd],
    );
    let exchange_client = share.exchange_client_labeled_importing_on(
        "tensor-software",
        Ok(host_device.physical_device_uuid()),
    );

    let HelperCheckedOutSurface::StorageBuffer(storage_buffer) = exchange_client
        .check_out_and_import(tensor_surface_id)
        .expect("a tensor storage buffer checks out")
    else {
        panic!("a storage_buffer registration must check out as a storage buffer");
    };
    let cuda_import = storage_buffer.cuda_import();
    if host_device.device_is_software() {
        let refusal = cuda_import
            .err()
            .expect("a software device has no memory any GPU package can import");
        assert!(
            refusal.contains(&host_device.name()) && refusal.contains("software Vulkan device"),
            "the refusal names the software device: {refusal}"
        );
        assert!(
            refusal.starts_with("surface "),
            "the refusal is the message itself, never a stringified Python error: {refusal}"
        );
    } else if let Err(cuda_answer) = cuda_import {
        assert!(
            !cuda_answer.contains("software Vulkan device"),
            "{} is a hardware device and must not be refused as software: {cuda_answer}",
            host_device.name()
        );
    }
}

/// A device export's copy back is not waited for: its reply names the layout
/// it left the texture in and the value it signals on the texture's
/// completion timeline, which the helper records on the descriptor of the
/// frame it acquired, so a write of the frame carries them; and the helper
/// returns while the staging's timeline stands short of the value the parent
/// answered on it.
///
/// Fail-without-fix: wait for a copy back as for a refill, and the call waits
/// out its bound for a value the staging's timeline never reaches and is
/// refused; record no texture layout off a copy's reply, and the descriptor
/// names the layout and value the acquire did.
#[test]
fn a_device_export_copy_back_is_not_waited_for_and_records_the_texture_it_leaves() {
    const THE_FRAME: &str = "texture-written-back-slot#1";
    const VALUE_ON_THE_TEXTURE: u64 = 7;
    let Some(host_device) = host_device_or_skip() else {
        return;
    };
    if !host_device.supports_semaphore_export() {
        println!(
            "hardware test skipped, needing timeline semaphore export: {} exports none",
            host_device.name()
        );
        return;
    }
    let copy_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("a device that exports a timeline mints one");
    let share = SurfaceShareUnderTest::start("copy-back-not-waited-for");
    let staging_share_id = "device-export-staging-written-back-under-test";
    let (_staging, _held_registration) =
        register_a_copied_staging(&share, &host_device, staging_share_id, Some(&copy_done));
    Python::initialize();
    let pool = [0x42_u8; 16];
    let parent = Python::attach(|python| {
        let answers = readback_answers(python, staging_share_id, &host_device, Some("1"));
        let texture_after = PyDict::new(python);
        texture_after.set_item("surface_id", THE_FRAME).unwrap();
        texture_after
            .set_item(
                "image_layout",
                streamlib_consumer_rhi::VulkanLayout::GENERAL.0,
            )
            .unwrap();
        texture_after
            .set_item("timeline_value", VALUE_ON_THE_TEXTURE.to_string())
            .unwrap();
        let copied_back = PyDict::new(python);
        copied_back.set_item("handle_id", THE_FRAME).unwrap();
        copied_back.set_item("timeline_value", "1").unwrap();
        copied_back
            .set_item("texture_layouts_after_the_run", vec![texture_after])
            .unwrap();
        answers
            .set_item("copy_device_export_staging_back_to_surface", copied_back)
            .unwrap();
        recording_parent_answering(python, &answers)
    });
    let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
        "copy-back-not-waited-for",
        Ok(host_device.physical_device_uuid()),
        parent,
    );

    Python::attach(|python| {
        let export = exchange_client
            .open_cpu_readback_export(python, THE_FRAME)
            .expect("a staging registered with its timeline checks out on two fds");
        let acquired = PyDict::new(python);
        acquired
            .set_item(
                "pool",
                streamlib_surface_client::gpu_pool_uuid_wire_name(&pool),
            )
            .unwrap();
        acquired.set_item("slot", 3_u32).unwrap();
        acquired.set_item("generation", "1").unwrap();
        exchange_client
            .note_the_pooled_frame_an_acquire_answered(THE_FRAME, Some(acquired.as_any()))
            .expect("the acquire's frame is noted");

        exchange_client
            .send_a_device_export_copy(
                python,
                DeviceExportCopy::CopyTheStagingBackIntoTheSurface,
                THE_FRAME,
                export.copy_done.as_ref(),
            )
            .expect("a copy back returns without waiting on the staging's timeline");
        assert_eq!(
            copy_done.current_value().expect("a timeline read"),
            0,
            "the staging's timeline never reached the value the copy back answered"
        );
        let descriptor = exchange_client
            .descriptor_of_the_pooled_gpu_frame_named(THE_FRAME)
            .expect("the helper knows the frame it acquired");
        assert_eq!(
            (descriptor.timeline_value, descriptor.image_layout),
            (
                VALUE_ON_THE_TEXTURE,
                streamlib_consumer_rhi::VulkanLayout::GENERAL.0
            ),
            "a write of the frame carries the value and layout the copy back left it with"
        );
    });
}

/// A surface a test acquired outside any pool, over a service and a fake
/// parent that publish one staging for it.
struct AnAcquiredSurfaceWithAPublishedStaging {
    _staging: HostVulkanBuffer,
    _held_registration: streamlib_surface_client::SurfaceShareConnection,
    _share: SurfaceShareUnderTest,
    exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

impl AnAcquiredSurfaceWithAPublishedStaging {
    fn or_skip(label: &str) -> Option<Self> {
        let host_device = host_device_or_skip()?;
        let share = SurfaceShareUnderTest::start(label);
        let (staging, held_registration) =
            register_a_copied_staging(&share, &host_device, label, None);
        Python::initialize();
        let parent = Python::attach(|python| {
            let answers = readback_answers(python, label, &host_device, None);
            answers.set_item("release_handle", python.None()).unwrap();
            recording_parent_answering(python, &answers)
        });
        let exchange_client = share.exchange_client_labeled_importing_on_answered_by(
            label,
            Ok(host_device.physical_device_uuid()),
            parent,
        );
        Some(Self {
            _staging: staging,
            _held_registration: held_registration,
            _share: share,
            exchange_client,
        })
    }

    fn a_release_owed_for(&self, surface_id: &str) -> HelperSurfaceReleaseDebt {
        HelperSurfaceReleaseDebt::owed_through(Arc::clone(&self.exchange_client), surface_id)
    }

    fn a_handles_memory(
        &self,
        surface_id: &str,
        release_to_parent: Option<HelperSurfaceReleaseDebt>,
    ) -> Arc<GpuSurfaceOwnedMemory> {
        GpuSurfaceOwnedMemory::new(
            HelperCheckedOutSurface::AcquiredDeviceTexture(HelperAcquiredTexture {
                surface_id: surface_id.to_string(),
                width: STAGING_WIDTH,
                height: STAGING_HEIGHT,
                format: TextureFormat::Rgba8Unorm,
                release_to_parent,
                exchange_client: Arc::clone(&self.exchange_client),
            }),
            Some(surface_id.to_string()),
        )
    }
}

/// A helper that acquires a texture, writes it on the CPU and lets go of it,
/// over and over, keeps no mapping of those it let go of.
#[test]
fn letting_go_of_an_acquired_surface_unmaps_its_readback_staging() {
    let Some(acquired) =
        AnAcquiredSurfaceWithAPublishedStaging::or_skip("staging-of-a-released-surface")
    else {
        return;
    };
    let surface_id = "acquired-outside-a-pool-under-test";
    let release = acquired.a_release_owed_for(surface_id);
    let mapped = Python::attach(|python| {
        let export = acquired
            .exchange_client
            .open_cpu_readback_export(python, surface_id)
            .expect("the staging checks out");
        Arc::downgrade(&export)
    });
    assert!(
        mapped.upgrade().is_some(),
        "the staging stays mapped while the surface is held"
    );

    drop(release);

    assert!(
        mapped.upgrade().is_none(),
        "the staging of a surface let go of is still mapped"
    );
}

/// A pool slot's staging serves every frame over the slot, so the release of
/// one frame leaves it mapped.
#[test]
fn letting_go_of_a_pooled_frame_keeps_its_slots_readback_staging() {
    let Some(acquired) =
        AnAcquiredSurfaceWithAPublishedStaging::or_skip("staging-of-a-released-pooled-frame")
    else {
        return;
    };
    let release = acquired.a_release_owed_for("pool-slot-under-test#1");
    Python::attach(|python| {
        acquired
            .exchange_client
            .open_cpu_readback_export(python, "pool-slot-under-test#1")
            .expect("the staging checks out");
    });

    drop(release);

    assert!(
        acquired
            .exchange_client
            .cpu_readback_export_already_open("pool-slot-under-test#2")
            .is_some(),
        "the slot's next frame would map its staging anew"
    );
}

/// Two handles over one surface share its staging, so the one that acquired
/// it can be let go of while the other's view still reads it.
#[test]
fn a_view_outlives_the_release_of_the_handle_that_acquired_the_surface() {
    let Some(acquired) =
        AnAcquiredSurfaceWithAPublishedStaging::or_skip("staging-read-past-the-release")
    else {
        return;
    };
    let surface_id = "read-past-its-release-under-test";
    let acquirer =
        acquired.a_handles_memory(surface_id, Some(acquired.a_release_owed_for(surface_id)));
    let reader = acquired.a_handles_memory(surface_id, None);
    Python::attach(|python| {
        read_the_frame_into_its_cpu_staging(python, &reader).expect("the frame reads in");
    });

    drop(acquirer);

    let plane = reader
        .host_visible_pixel_plane()
        .expect("the reader keeps the staging its view addresses");
    // SAFETY: the plane maps the staging's STAGING_BYTE_SIZE bytes.
    let read =
        unsafe { std::slice::from_raw_parts(plane.base_address, STAGING_BYTE_SIZE as usize) };
    assert!(read.iter().all(|byte| *byte == ENGINE_COPIED_STAMP));
}
