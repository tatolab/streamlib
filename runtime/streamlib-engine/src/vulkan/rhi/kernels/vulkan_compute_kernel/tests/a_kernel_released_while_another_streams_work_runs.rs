// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A compute kernel let go of waits for the GPU work that used it alone: never
//! for another stream's, nor holding up that stream's submissions, and never
//! less than its own.

use super::concurrent_dispatches::{ELEMENT_COUNT, double_plus_one_kernel};
use super::*;
use crate::vulkan::rhi::kernels::a_release_while_gpu_work_is_held_back_test_fixture::{
    release_while_another_streams_work_is_held_back, release_while_its_own_work_is_held_back,
};
use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

/// Stage the kernel's two bindings on `dispatch`, both onto `buffer`.
fn bound_onto<'kernel>(
    mut dispatch: ComputeKernelDispatch<'kernel>,
    buffer: &PixelBuffer,
) -> ComputeKernelDispatch<'kernel> {
    dispatch
        .set_storage_buffer(0, buffer)
        .expect("the input binds");
    dispatch
        .set_storage_buffer(1, buffer)
        .expect("the output binds");
    dispatch
}

/// A kernel that dispatched, let go of while another stream's work is held
/// back on the GPU, is destroyed without waiting for that work, and the other
/// stream submits meanwhile without stalling.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_compute_kernel_released_while_another_streams_work_runs_waits_for_none_of_it() {
    let device = vulkan_device_for_dispatch_tests();
    let kernel = double_plus_one_kernel(&device);
    let buffer = make_storage_buffer(&device, ELEMENT_COUNT);
    bound_onto(kernel.begin_dispatch(), &buffer)
        .dispatch(ELEMENT_COUNT / 64, 1, 1)
        .expect("the kernel dispatches");

    release_while_another_streams_work_is_held_back(&device, move || drop(kernel))
        .assert_neither_waited_on_the_other("a compute kernel");
}

/// A kernel a command recorder recorded, let go of while that recording's
/// submission is held back on the GPU, is let go of at once and kept by the
/// recorder, not destroyed until the submission has run, and destroyed once
/// it has; the release waits for no GPU work, so dropping the last handle a
/// completed-hold sweep holds never blocks that sweep on a later submission.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_compute_kernel_released_while_a_recording_of_it_is_held_is_kept_by_the_recording_without_waiting()
 {
    let device = vulkan_device_for_dispatch_tests();
    let kernel = double_plus_one_kernel(&device);
    let kernel_destroyed_once_gone = kernel.downgrade();
    let buffer = make_storage_buffer(&device, ELEMENT_COUNT);
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let mut recorder = RhiCommandRecorder::new(&device, "a held-back recording").expect("recorder");
    recorder.begin().expect("begin");
    recorder
        .record_staged_dispatch(
            bound_onto(kernel.begin_dispatch(), &buffer),
            0,
            ELEMENT_COUNT / 64,
            1,
            1,
        )
        .expect("the dispatch records");
    recorder
        .host_inner_mut()
        .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
        .expect("the recording is held back");

    let what_it_did = release_while_its_own_work_is_held_back(&device, &gate, move || drop(kernel));
    let alive_once_released = kernel_destroyed_once_gone.upgrade().is_some();
    recorder
        .wait_for_completion()
        .expect("the recording completes once let go");
    what_it_did.assert_it_ended_while_the_work_was_held("a compute kernel a recording holds");
    assert!(
        alive_once_released,
        "the compute kernel was destroyed while a recording of it was still held on the GPU"
    );
    assert!(
        kernel_destroyed_once_gone.upgrade().is_none(),
        "the compute kernel outlived the recording that held it"
    );
}

/// A recording holding the last handle to a kernel it recorded submits
/// without waiting for the GPU to run what it submitted, and keeps the kernel
/// until it has.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_recording_holding_the_last_handle_to_its_kernel_submits_without_waiting_for_its_work() {
    let device = vulkan_device_for_dispatch_tests();
    let kernel = double_plus_one_kernel(&device);
    let kernel_destroyed_once_gone = kernel.downgrade();
    let buffer = make_storage_buffer(&device, ELEMENT_COUNT);
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let mut recorder =
        RhiCommandRecorder::new(&device, "a recording holding its kernel").expect("recorder");
    recorder.begin().expect("begin");
    recorder
        .record_staged_dispatch(
            bound_onto(kernel.begin_dispatch(), &buffer),
            0,
            ELEMENT_COUNT / 64,
            1,
            1,
        )
        .expect("the dispatch records");
    drop(kernel);

    let what_it_did = release_while_its_own_work_is_held_back(&device, &gate, || {
        recorder
            .host_inner_mut()
            .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
            .expect("the recording is held back");
    });
    let alive_once_submitted = kernel_destroyed_once_gone.upgrade().is_some();
    recorder
        .wait_for_completion()
        .expect("the recording completes once let go");
    what_it_did
        .assert_it_ended_while_the_work_was_held("a submit holding its kernel's last handle");
    assert!(
        alive_once_submitted,
        "the compute kernel was destroyed while the recording holding it was held on the GPU"
    );
    assert!(
        kernel_destroyed_once_gone.upgrade().is_none(),
        "the compute kernel outlived the recording that held its last handle"
    );
}
