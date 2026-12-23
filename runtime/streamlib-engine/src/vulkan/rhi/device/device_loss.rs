// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether the process's one GPU device is lost: a call on it answered
//! `VK_ERROR_DEVICE_LOST`, the one proof taken, since a wait that times out
//! proves nothing. Every project of the runtime works on that one device, so
//! its loss ends them all, and it is not made again while the process lives. A
//! wait on a lost device may still answer success, so each wait's success is
//! read against this.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use vulkanalia::VkResult;
use vulkanalia::vk;

use crate::core::{Error, Result};

/// Whether a call answered `VK_ERROR_DEVICE_LOST`.
struct LossAnsweredByACall(AtomicBool);

static THE_PROCESSES_GPU: LossAnsweredByACall = LossAnsweredByACall::none_yet();

/// What the driver calls the process's GPU.
static THE_PROCESSES_GPU_IS_NAMED: OnceLock<String> = OnceLock::new();

impl LossAnsweredByACall {
    const fn none_yet() -> Self {
        Self(AtomicBool::new(false))
    }

    fn note<Answer>(&self, answered: &VkResult<Answer>) {
        if matches!(answered, Err(vk::ErrorCode::DEVICE_LOST)) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn was_answered(&self) -> bool {
        #[cfg(test)]
        if loss_faked_under_test::THIS_THREAD_FINDS_THE_GPU_LOST.get() {
            return true;
        }
        self.0.load(Ordering::Acquire)
    }

    fn refuse_a_success_after_it<Answer>(&self, answered: VkResult<Answer>) -> VkResult<Answer> {
        self.note(&answered);
        if answered.is_ok() && self.was_answered() {
            return Err(vk::ErrorCode::DEVICE_LOST);
        }
        answered
    }
}

/// Whether a call answered that the process's GPU device is lost.
pub(crate) fn the_gpu_is_lost() -> bool {
    THE_PROCESSES_GPU.was_answered()
}

/// Name the process's GPU `device_name` wherever its loss is told.
pub(crate) fn name_the_processes_gpu(device_name: &str) {
    let _ = THE_PROCESSES_GPU_IS_NAMED.set(device_name.to_owned());
}

/// Refused, naming the GPU, where it is lost.
pub(crate) fn refuse_where_the_gpu_is_lost() -> Result<()> {
    if !the_gpu_is_lost() {
        return Ok(());
    }
    let name = THE_PROCESSES_GPU_IS_NAMED
        .get()
        .map_or("unnamed", String::as_str);
    Err(Error::GpuError(format!(
        "the GPU `{name}` is lost (VK_ERROR_DEVICE_LOST)"
    )))
}

/// What failed GPU work is told as: the loss of the GPU where it is lost, which
/// the failure's own `reason` does not name, else `reason`.
pub(crate) fn the_lost_gpu_or_else(reason: String) -> String {
    match refuse_where_the_gpu_is_lost() {
        Ok(()) => reason,
        Err(lost) => lost.to_string(),
    }
}

/// `answered`, by a call handing the GPU work or a signal, with the process's
/// GPU device noted lost where it says so.
pub(crate) fn with_a_loss_noted<Answer>(answered: VkResult<Answer>) -> VkResult<Answer> {
    #[cfg(test)]
    if loss_faked_under_test::this_threads_submissions_find_the_gpu_lost() {
        if matches!(answered, Err(vk::ErrorCode::DEVICE_LOST)) {
            loss_faked_under_test::THIS_THREAD_FINDS_THE_GPU_LOST.set(true);
        }
        return answered;
    }
    THE_PROCESSES_GPU.note(&answered);
    answered
}

/// `answered`, by a wait on the GPU or a read of how far its work is, with a
/// success refused where the GPU is lost: it proves no work was done.
pub(crate) fn refused_where_the_gpu_is_lost<Answer>(
    answered: VkResult<Answer>,
) -> VkResult<Answer> {
    THE_PROCESSES_GPU.refuse_a_success_after_it(answered)
}

/// A loss only the test's own thread finds: every test of a process shares
/// its one device.
#[cfg(test)]
pub(crate) mod loss_faked_under_test {
    use std::cell::Cell;

    thread_local! {
        pub(super) static THIS_THREAD_FINDS_THE_GPU_LOST: Cell<bool> = const { Cell::new(false) };
        static THIS_THREADS_SUBMISSIONS_FIND_THE_GPU_LOST: Cell<bool> = const { Cell::new(false) };
    }

    /// Lets this thread find the GPU again.
    struct FoundAgainOnDrop;

    impl Drop for FoundAgainOnDrop {
        fn drop(&mut self) {
            THIS_THREAD_FINDS_THE_GPU_LOST.set(false);
            THIS_THREADS_SUBMISSIONS_FIND_THE_GPU_LOST.set(false);
        }
    }

    /// Do `work` with each of this thread's submissions to a queue answered
    /// `VK_ERROR_DEVICE_LOST`, the GPU lost to this thread alone once one is
    /// noted.
    pub(crate) fn with_this_threads_submissions_finding_the_gpu_lost<Outcome>(
        work: impl FnOnce() -> Outcome,
    ) -> Outcome {
        THIS_THREADS_SUBMISSIONS_FIND_THE_GPU_LOST.set(true);
        let _found_again = FoundAgainOnDrop;
        work()
    }

    /// Whether a submission this thread makes is to answer that the GPU is
    /// lost.
    pub(crate) fn this_threads_submissions_find_the_gpu_lost() -> bool {
        THIS_THREADS_SUBMISSIONS_FIND_THE_GPU_LOST.get()
    }

    /// Do `work` with this thread finding the GPU lost.
    pub(crate) fn with_the_gpu_lost_on_this_thread<Outcome>(
        work: impl FnOnce() -> Outcome,
    ) -> Outcome {
        THIS_THREAD_FINDS_THE_GPU_LOST.set(true);
        let _found_again = FoundAgainOnDrop;
        work()
    }
}

#[cfg(test)]
mod tests {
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
                    .wait_for_every_queue_submission_in_snapshot(
                        &submissions,
                        Duration::from_secs(10),
                    )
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
}
