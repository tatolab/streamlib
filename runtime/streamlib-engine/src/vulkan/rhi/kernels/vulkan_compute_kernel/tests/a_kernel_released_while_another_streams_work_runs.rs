// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A compute kernel let go of waits for the GPU work that used it alone: never
//! for another stream's, nor holding up that stream's submissions, and never
//! less than its own.

use super::concurrent_dispatches::{ELEMENT_COUNT, double_plus_one_kernel};
use super::*;
use crate::vulkan::rhi::kernels::a_release_while_another_streams_work_runs_test_fixture::release_while_another_streams_work_is_held_back;
use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

/// How long a release waiting for its own held-back work is watched, to see
/// it does not end before that work runs.
const A_RELEASE_WAITING_ON_ITS_OWN_WORK_IS_WATCHED_FOR: std::time::Duration =
    std::time::Duration::from_millis(300);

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
/// submission is held back on the GPU, is not destroyed until the submission
/// has run.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_compute_kernel_released_while_a_recording_of_it_is_held_waits_for_that_recording() {
    let device = vulkan_device_for_dispatch_tests();
    let kernel = double_plus_one_kernel(&device);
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

    let releasing = std::thread::spawn(move || drop(kernel));
    std::thread::sleep(A_RELEASE_WAITING_ON_ITS_OWN_WORK_IS_WATCHED_FOR);
    let ended_while_its_work_was_held = releasing.is_finished();
    gate.signal_host(1).expect("the recording is let go");
    releasing.join().expect("the release's thread");
    recorder
        .wait_for_completion()
        .expect("the recording completes once let go");
    assert!(
        !ended_while_its_work_was_held,
        "the kernel was destroyed while a submission recording it was still held on the GPU"
    );
}
