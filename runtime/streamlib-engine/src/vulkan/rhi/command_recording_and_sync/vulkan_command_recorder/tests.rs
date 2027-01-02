// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::media_clock::MediaClock;
use crate::core::rhi::{ComputeBindingSpec, ComputeKernelDescriptor, PixelBuffer};
use crate::vulkan::rhi::HostVulkanBuffer;

fn try_vulkan_device() -> Option<Arc<HostVulkanDevice>> {
    match HostVulkanDevice::new() {
        Ok(d) => Some(d),
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            None
        }
    }
}

fn make_storage_buffer(device: &Arc<HostVulkanDevice>, element_count: u32) -> PixelBuffer {
    let vk_buf = HostVulkanBuffer::new(device, (element_count as u64) * 4).expect("storage buffer");
    PixelBuffer::from_host_vulkan_buffer(
        Arc::new(vk_buf),
        element_count,
        1,
        4,
        crate::core::rhi::PixelFormat::Bgra32,
    )
}

fn write_buffer_u32(buf: &PixelBuffer, values: &[u32]) {
    let ptr = buf.buffer_ref().inner.mapped_ptr() as *mut u32;
    unsafe {
        std::ptr::copy_nonoverlapping(values.as_ptr(), ptr, values.len());
    }
}

fn read_buffer_u32(buf: &PixelBuffer, len: usize) -> Vec<u32> {
    let ptr = buf.buffer_ref().inner.mapped_ptr() as *const u32;
    let mut out = vec![0u32; len];
    unsafe {
        std::ptr::copy_nonoverlapping(ptr, out.as_mut_ptr(), len);
    }
    out
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn record_before_begin_is_typed_error() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let mut rec = RhiCommandRecorder::new(&device, "no-begin").expect("create");
    let buf = make_storage_buffer(&device, 4);
    let err = rec
        .record_buffer_barrier(
            &buf,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::HOST_READ,
        )
        .expect_err("expected typed error");
    let msg = format!("{err}");
    assert!(msg.contains("outside an active recording"), "got: {msg}");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn double_begin_is_typed_error() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let mut rec = RhiCommandRecorder::new(&device, "double-begin").expect("create");
    rec.begin().expect("first begin");
    let err = rec.begin().expect_err("expected typed error");
    let msg = format!("{err}");
    assert!(msg.contains("already in progress"), "got: {msg}");
    // submit so Drop cleans up cleanly.
    rec.submit_and_wait().expect("submit_and_wait");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn submit_without_begin_is_typed_error() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let mut rec = RhiCommandRecorder::new(&device, "no-begin-submit").expect("create");
    let err = rec.submit().expect_err("expected typed error");
    let msg = format!("{err}");
    assert!(msg.contains("without an active recording"), "got: {msg}");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn first_begin_does_not_block_on_unsignaled_fence() {
    // `submission_in_flight=false` at construction must gate the
    // fence wait — otherwise the first `begin()` would block forever
    // on the unsignaled fence (the fence is created without
    // `SIGNALED` flag now, since the gate makes pre-signaling
    // unnecessary). Mentally revert the gate: the wait_for_fences
    // call at begin() blocks indefinitely and this test hangs.
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let mut rec = RhiCommandRecorder::new(&device, "first-begin-no-block").expect("create");
    rec.begin()
        .expect("first begin must not block on unsignaled fence");
    rec.submit_and_wait().expect("submit_and_wait");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn begin_after_submit_succeeds() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let mut rec = RhiCommandRecorder::new(&device, "begin-after-submit").expect("create");
    rec.begin().expect("begin 1");
    rec.submit_and_wait().expect("submit_and_wait");
    // Second begin should pick up the now-Idle state.
    rec.begin().expect("begin 2");
    rec.submit_and_wait().expect("submit_and_wait 2");
}

// Mirrors the camera-shape pattern: compute dispatch into a storage
// buffer, post-compute buffer barrier so HOST reads see the result,
// submit signaling a timeline at value N, wait on the timeline,
// verify mapped contents.

fn blend_descriptor(input_count: u32) -> Vec<ComputeBindingSpec> {
    let mut bindings: Vec<ComputeBindingSpec> = (0..input_count)
        .map(ComputeBindingSpec::storage_buffer)
        .collect();
    bindings.push(ComputeBindingSpec::storage_buffer(8));
    bindings
}

fn blend_spv(input_count: u32) -> &'static [u8] {
    match input_count {
        1 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_1.spv")),
        2 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_2.spv")),
        _ => panic!("unexpected input_count for record-test fixture"),
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn dispatch_via_recorder_matches_direct_kernel_dispatch() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let element_count = 256u32;
    let bindings = blend_descriptor(2);
    let kernel = VulkanComputeKernel::new(
        &device,
        &ComputeKernelDescriptor {
            entry_point: "main",
            label: "recorder-test",
            spv: blend_spv(2),
            bindings: &bindings,
            push_constant_size: 4,
            specialization_constants: &[],
        },
    )
    .expect("kernel");

    let input_a = make_storage_buffer(&device, element_count);
    let input_b = make_storage_buffer(&device, element_count);
    let output = make_storage_buffer(&device, element_count);

    let pattern_a: Vec<u32> = (0..element_count).map(|i| i + 1).collect();
    let pattern_b: Vec<u32> = (0..element_count).map(|i| (i + 1) * 2).collect();
    write_buffer_u32(&input_a, &pattern_a);
    write_buffer_u32(&input_b, &pattern_b);

    kernel.set_storage_buffer(0, &input_a).expect("set 0");
    kernel.set_storage_buffer(1, &input_b).expect("set 1");
    kernel.set_storage_buffer(8, &output).expect("set 8");
    let push: [u32; 1] = [element_count];
    kernel
        .set_push_constants_value(&push)
        .expect("push constants");

    let timeline = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("timeline");

    let mut rec = RhiCommandRecorder::new(&device, "recorder-test").expect("recorder");
    rec.begin().expect("begin");
    let group_count_x = element_count.div_ceil(64);
    rec.record_dispatch(&kernel, group_count_x, 1, 1)
        .expect("dispatch");
    rec.record_buffer_barrier(
        &output,
        VulkanStage::COMPUTE_SHADER,
        VulkanStage::HOST,
        VulkanAccess::SHADER_WRITE,
        VulkanAccess::HOST_READ,
    )
    .expect("post-dispatch barrier");
    rec.submit_signaling_timeline(&timeline, 1).expect("submit");

    timeline.wait(1, u64::MAX).expect("wait");

    let actual = read_buffer_u32(&output, element_count as usize);
    let expected: Vec<u32> = (0..element_count as usize)
        .map(|i| pattern_a[i] + pattern_b[i])
        .collect();
    assert_eq!(actual, expected, "recorder dispatch result mismatch");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn back_to_back_recordings_signal_distinct_timeline_values() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let element_count = 64u32;
    let bindings = blend_descriptor(1);
    let kernel = VulkanComputeKernel::new(
        &device,
        &ComputeKernelDescriptor {
            entry_point: "main",
            label: "recorder-back-to-back",
            spv: blend_spv(1),
            bindings: &bindings,
            push_constant_size: 4,
            specialization_constants: &[],
        },
    )
    .expect("kernel");

    let input = make_storage_buffer(&device, element_count);
    let output = make_storage_buffer(&device, element_count);
    let pattern: Vec<u32> = (0..element_count).map(|i| i + 1).collect();
    write_buffer_u32(&input, &pattern);

    let timeline = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("timeline");
    let mut rec = RhiCommandRecorder::new(&device, "recorder-back-to-back").expect("recorder");

    for frame in 1..=3u64 {
        kernel.set_storage_buffer(0, &input).expect("set 0");
        kernel.set_storage_buffer(8, &output).expect("set 8");
        let push: [u32; 1] = [element_count];
        kernel.set_push_constants_value(&push).expect("push");

        rec.begin().expect("begin");
        let group_count_x = element_count.div_ceil(64);
        rec.record_dispatch(&kernel, group_count_x, 1, 1)
            .expect("dispatch");
        rec.record_buffer_barrier(
            &output,
            VulkanStage::COMPUTE_SHADER,
            VulkanStage::HOST,
            VulkanAccess::SHADER_WRITE,
            VulkanAccess::HOST_READ,
        )
        .expect("barrier");
        rec.submit_signaling_timeline(&timeline, frame)
            .expect("submit");

        timeline.wait(frame, u64::MAX).expect("wait");
        assert_eq!(
            timeline.current_value().expect("current_value"),
            frame,
            "timeline counter mismatch after frame {frame}"
        );
    }
}

/// A timed recorder reads back how long the GPU spent on a submission once it
/// has completed, and nothing before the first one or while timing is off.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_timed_recorder_reads_its_submissions_gpu_time_once_it_has_completed() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let buf = make_storage_buffer(&device, 1024);
    let record_a_fill = |rec: &mut RhiCommandRecorder| {
        rec.begin().expect("begin");
        rec.record_buffer_barrier(
            &buf,
            VulkanStage::HOST,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::HOST_WRITE,
            VulkanAccess::TRANSFER_WRITE,
        )
        .expect("barrier");
    };

    let mut untimed = RhiCommandRecorder::new(&device, "untimed").expect("create");
    record_a_fill(&mut untimed);
    untimed.submit_and_wait().expect("submit");
    assert_eq!(untimed.gpu_time_of_the_latest_submission(), None);

    let mut timed = RhiCommandRecorder::new(&device, "timed").expect("create");
    if !timed.time_each_recording_on_the_gpu(1).expect("timing") {
        println!("Skipping - this queue writes no timestamps");
        return;
    }
    assert_eq!(
        timed.gpu_time_of_the_latest_submission(),
        None,
        "nothing has been submitted yet"
    );
    for _ in 0..2 {
        record_a_fill(&mut timed);
        timed.submit().expect("submit");
        timed.wait_for_completion().expect("wait");
        let gpu = timed
            .gpu_time_of_the_latest_submission()
            .expect("a completed timed submission has a GPU time");
        assert!(
            gpu < std::time::Duration::from_secs(1),
            "a barrier takes the GPU well under a second: {gpu:?}"
        );
    }
}

/// A timed recorder reads back one GPU time per mark: from the recording's
/// start to its first mark, then from each mark to the next.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_timed_recorder_reads_one_gpu_time_per_mark() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let buf = make_storage_buffer(&device, 1024);
    let mut timed = RhiCommandRecorder::new(&device, "marked").expect("create");
    if !timed.time_each_recording_on_the_gpu(1).expect("timing") {
        println!("Skipping - this queue writes no timestamps");
        return;
    }
    // More marks than a recorder's first pool has room for, so it makes room.
    for marks in [3usize, 1, 200, 2] {
        timed
            .time_each_recording_on_the_gpu(marks as u32)
            .expect("make room for the marks");
        timed.begin().expect("begin");
        for _ in 0..marks {
            timed
                .record_buffer_barrier(
                    &buf,
                    VulkanStage::HOST,
                    VulkanStage::ALL_TRANSFER,
                    VulkanAccess::HOST_WRITE,
                    VulkanAccess::TRANSFER_WRITE,
                )
                .expect("barrier");
            timed.record_a_gpu_timestamp_mark();
        }
        let submitted_at_ns = MediaClock::now().as_nanos() as u64;
        let submitting = std::time::Instant::now();
        timed.submit().expect("submit");
        timed.wait_for_completion().expect("wait");
        let completed_at_ns = MediaClock::now().as_nanos() as u64;
        if let Some(ran) = timed
            .host_inner()
            .start_and_marks_of_the_latest_submission_on_the_machines_clock(submitting.elapsed())
        {
            assert_eq!(ran.at_ns.len(), marks + 1, "its start, then one per mark");
            assert!(ran.at_ns.is_sorted(), "{ran:?}");
            assert!(
                ran.at_ns[0] + ran.off_by_at_most_ns >= submitted_at_ns
                    && ran.at_ns[marks] <= completed_at_ns + ran.off_by_at_most_ns,
                "it ran between {submitted_at_ns} and {completed_at_ns}: {ran:?}"
            );
        } else {
            println!("this device does not read its GPU's clock");
        }
        let parts = timed
            .gpu_times_between_the_latest_submissions_marks()
            .expect("a completed timed submission has its marks' times");
        assert_eq!(parts.len(), marks, "one time per mark: {parts:?}");
        let whole = timed
            .gpu_time_of_the_latest_submission()
            .expect("and its whole time");
        assert!(
            parts.iter().sum::<std::time::Duration>() <= whole,
            "the parts {parts:?} fit inside the whole {whole:?}"
        );
    }
}

/// A recording abandoned before its submit leaves none in progress.
///
/// Fail-without-fix: keep counting the abandoned recording's timestamps, and
/// room for more marks is refused as if it were still in progress.
#[test]
fn a_recorder_makes_room_for_more_marks_after_a_recording_is_abandoned() {
    let device = match try_vulkan_device() {
        Some(device) => device,
        None => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    let mut timed = RhiCommandRecorder::new(&device, "abandoned").expect("create");
    if !timed.time_each_recording_on_the_gpu(1).expect("timing") {
        println!("Skipping - this queue writes no timestamps");
        return;
    }
    timed.begin().expect("begin");
    timed.abort_recording();
    assert!(
        timed
            .time_each_recording_on_the_gpu(200)
            .expect("room for more marks is made")
    );
}

/// A host may see a submission's fence signal before its queue completion
/// timeline value: once the recorder has waited out its fence, the
/// submission's mark times and whole time read however far the timeline lags.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_waited_out_timed_submission_reads_its_marks_while_the_completion_timeline_lags() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let buf = make_storage_buffer(&device, 1024);
    let mut timed = RhiCommandRecorder::new(&device, "timeline lags the fence").expect("create");
    if !timed.time_each_recording_on_the_gpu(1).expect("timing") {
        println!("Skipping - this queue writes no timestamps");
        return;
    }
    timed.begin().expect("begin");
    timed
        .record_buffer_barrier(
            &buf,
            VulkanStage::HOST,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::HOST_WRITE,
            VulkanAccess::TRANSFER_WRITE,
        )
        .expect("barrier");
    timed.record_a_gpu_timestamp_mark();
    timed.submit().expect("submit");
    timed.wait_for_completion().expect("wait");

    let inner = timed.host_inner_mut();
    inner.latest_submission = inner
        .latest_submission
        .naming_a_later_submission_on_each_queue();
    assert!(
        !device
            .every_queue_submission_in_snapshot_has_completed(&inner.latest_submission)
            .expect("read the completion timelines"),
        "the completion timeline reads as not yet reached"
    );

    let parts = timed
        .gpu_times_between_the_latest_submissions_marks()
        .expect("a submission whose fence was waited out has its marks' times");
    assert_eq!(parts.len(), 1, "one time per mark: {parts:?}");
    assert!(
        timed.gpu_time_of_the_latest_submission().is_some(),
        "and its whole time"
    );
}

/// Fail-without-fix: give every recording a batch of its own, and recordings
/// that wait for nothing are split over several.
#[test]
fn recordings_share_a_batch_but_for_one_that_waits_for_a_timeline() {
    use super::command_recorder_submission_with_others::recordings_of_each_batch;
    assert_eq!(
        recordings_of_each_batch(&[false, false, false]),
        std::slice::from_ref(&(0..3))
    );
    assert_eq!(
        recordings_of_each_batch(&[false, false, true, true, false]),
        [0..2, 2..3, 3..4, 4..5]
    );
}

/// A recorder let go of hands its command pool, command buffer and fence to the next one, which
/// records and submits with them as with new ones.
#[test]
fn a_recorder_records_with_what_one_let_go_of_recorded_with() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let buffer = HostVulkanBuffer::new(&device, 4).expect("a buffer");
    let pixels = PixelBuffer::from_host_vulkan_buffer(
        Arc::new(buffer),
        1,
        1,
        4,
        crate::core::rhi::PixelFormat::Bgra32,
    );
    let record_and_submit = |wait: bool| {
        let mut recorder = RhiCommandRecorder::new(&device, "used again").expect("a recorder");
        let fence = recorder.host_inner().completion_fence();
        recorder.begin().expect("it begins");
        recorder
            .record_buffer_barrier(
                &pixels,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_COMMANDS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::MEMORY_READ,
            )
            .expect("a barrier is recorded");
        if wait {
            recorder.submit_and_wait().expect("it is submitted");
        } else {
            recorder.submit().expect("it is submitted");
        }
        fence
    };
    let first = record_and_submit(true);
    let kept = device.recorder_objects_used_again.kept();
    assert_eq!(kept, 1);
    // One let go of with its submission under way waits for it, and its fence is handed on
    // unsignaled: the next would otherwise take its own submission for completed.
    assert_eq!(record_and_submit(false), first);
    assert_eq!(record_and_submit(true), first);
    assert_eq!(device.recorder_objects_used_again.kept(), kept);

    // One let go of in the middle of a recording hands them on as well.
    let mut recorder = RhiCommandRecorder::new(&device, "let go of").expect("a recorder");
    recorder.begin().expect("it begins");
    drop(recorder);
    assert_eq!(record_and_submit(true), first);
    // Two at once have their own.
    let one = RhiCommandRecorder::new(&device, "one").expect("a recorder");
    let other = RhiCommandRecorder::new(&device, "other").expect("a recorder");
    assert_ne!(
        one.host_inner().completion_fence(),
        other.host_inner().completion_fence()
    );
}
