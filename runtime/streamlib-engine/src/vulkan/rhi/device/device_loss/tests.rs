// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use vulkanalia::vk;

use super::LossAnsweredByACall;
use super::loss_faked_under_test::{
    with_the_gpu_lost_on_this_thread, with_this_threads_submissions_finding_the_gpu_lost,
};
use crate::core::context::GpuContext;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// Fail-without-fix: take a wait that ran out, or any other failure, for a lost device, and a
/// slow frame ends every project.
#[test]
fn only_a_device_lost_answer_proves_a_loss_and_a_success_after_it_is_refused() {
    let loss = LossAnsweredByACall::none_yet();
    for answered in [
        Ok(vk::SuccessCode::TIMEOUT),
        Err(vk::ErrorCode::OUT_OF_DEVICE_MEMORY),
        Ok(vk::SuccessCode::SUCCESS),
    ] {
        assert_eq!(loss.refuse_a_success_after_it(answered), answered);
    }
    assert!(!loss.was_answered());

    loss.note::<()>(&Err(vk::ErrorCode::DEVICE_LOST));
    assert_eq!(
        loss.refuse_a_success_after_it(Ok(vk::SuccessCode::SUCCESS)),
        Err(vk::ErrorCode::DEVICE_LOST)
    );
}

/// Fail-without-fix: answer the submission's refusal without noting the
/// loss, and nothing ends the projects of a GPU that only submissions find
/// lost.
#[test]
fn a_submission_refused_by_a_lost_device_has_the_loss_noted() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let device = &gpu.device().inner;
    let timeline = HostVulkanTimelineSemaphore::new(device.device(), 1).expect("a timeline");

    let (before, submitted, after) = with_this_threads_submissions_finding_the_gpu_lost(|| {
        (
            device.refuse_where_it_is_lost(),
            device.submit_a_timeline_signal_with_no_work(&timeline, 2, None),
            device.refuse_where_it_is_lost(),
        )
    });

    before.expect("no submission answered yet");
    submitted.expect_err("the submission is refused");
    let lost = after.expect_err("the loss is noted").to_string();
    assert!(
        lost.contains("is lost (VK_ERROR_DEVICE_LOST)") && !lost.contains("unnamed"),
        "{lost}"
    );
    device
        .refuse_where_it_is_lost()
        .expect("the loss was this test's alone");
}

/// Fail-without-fix: take the driver's success for the work done, and a
/// reader is handed a picture the lost device never drew.
#[test]
fn a_wait_a_lost_device_answers_with_success_is_refused() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let device = &gpu.device().inner;
    let timeline = HostVulkanTimelineSemaphore::new(device.device(), 1).expect("a timeline");
    device
        .submit_a_timeline_signal_with_no_work(&timeline, 2, None)
        .expect("a submission");
    let submissions = device.snapshot_of_queue_submissions_made_so_far();
    let wait_for_each = || {
        [
            timeline.wait(2, u64::MAX),
            timeline.current_value().map(drop),
            device
                .wait_for_every_queue_submission_in_snapshot(&submissions, Duration::from_secs(10))
                .map(drop),
            device
                .every_queue_submission_in_snapshot_has_completed(&submissions)
                .map(drop),
        ]
    };
    for answered in wait_for_each() {
        answered.expect("the device is not lost");
    }
    for answered in with_the_gpu_lost_on_this_thread(wait_for_each) {
        answered.expect_err("the device is lost");
    }
}
