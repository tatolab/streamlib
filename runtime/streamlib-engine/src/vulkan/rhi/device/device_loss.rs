// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which devices of this process answered a call with `VK_ERROR_DEVICE_LOST`,
//! the one proof taken that a device is lost: a wait that times out proves
//! nothing. A wait on a lost device may still answer success, so each wait's
//! success is read against this.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use vulkanalia::VkResult;
use vulkanalia::vk;

static DEVICES_LOST: Mutex<Vec<vk::Device>> = Mutex::new(Vec::new());

/// Read ahead of [`DEVICES_LOST`], whose lock no call takes while none is.
static A_DEVICE_WAS_LOST: AtomicBool = AtomicBool::new(false);

fn devices_lost() -> MutexGuard<'static, Vec<vk::Device>> {
    DEVICES_LOST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a call on `device` answered that it is lost.
pub(crate) fn is_lost(device: vk::Device) -> bool {
    #[cfg(test)]
    if loss_faked_under_test::THIS_THREAD_FINDS_THE_DEVICE_LOST.get() {
        return true;
    }
    A_DEVICE_WAS_LOST.load(Ordering::Acquire) && devices_lost().contains(&device)
}

/// Note `device` lost where `answered`, by a call on it, says so.
pub(crate) fn note_a_loss<Answer>(device: vk::Device, answered: &VkResult<Answer>) {
    if !matches!(answered, Err(vk::ErrorCode::DEVICE_LOST)) {
        return;
    }
    let mut lost = devices_lost();
    if !lost.contains(&device) {
        lost.push(device);
    }
    A_DEVICE_WAS_LOST.store(true, Ordering::Release);
}

/// `answered`, by a wait on `device` or a read of how far its work is, with a
/// success refused where the device is lost: it proves no work was done.
pub(crate) fn refused_where_the_device_is_lost<Answer>(
    device: vk::Device,
    answered: VkResult<Answer>,
) -> VkResult<Answer> {
    note_a_loss(device, &answered);
    if answered.is_ok() && is_lost(device) {
        return Err(vk::ErrorCode::DEVICE_LOST);
    }
    answered
}

/// Forget `device`, about to be destroyed: a later one may take its handle.
pub(crate) fn forget(device: vk::Device) {
    if A_DEVICE_WAS_LOST.load(Ordering::Acquire) {
        devices_lost().retain(|lost| *lost != device);
    }
}

#[cfg(test)]
mod register_tests {
    use vulkanalia::vk::{self, Handle};

    use super::*;

    /// A handle no driver of this test process answers with.
    fn a_device_never_created(raw: usize) -> vk::Device {
        vk::Device::from_raw(raw)
    }

    /// Fail-without-fix: note a loss for the process rather than the device, and the loss of one
    /// GPU ends the projects on another.
    #[test]
    fn a_loss_is_of_the_one_device_that_answered_it_until_it_is_destroyed() {
        let (lost, not_lost) = (a_device_never_created(1), a_device_never_created(2));
        note_a_loss::<()>(lost, &Err(vk::ErrorCode::DEVICE_LOST));
        assert!(is_lost(lost) && !is_lost(not_lost));
        assert_eq!(
            refused_where_the_device_is_lost(lost, Ok(vk::SuccessCode::SUCCESS)),
            Err(vk::ErrorCode::DEVICE_LOST)
        );
        assert_eq!(
            refused_where_the_device_is_lost(not_lost, Ok(vk::SuccessCode::SUCCESS)),
            Ok(vk::SuccessCode::SUCCESS)
        );
        forget(lost);
        assert!(!is_lost(lost));
    }

    /// Fail-without-fix: take a wait that ran out, or any other failure, for a lost device, and a
    /// slow frame shuts the project down.
    #[test]
    fn a_timeout_or_another_failure_proves_no_loss() {
        let device = a_device_never_created(3);
        for answered in [
            Ok(vk::SuccessCode::TIMEOUT),
            Err(vk::ErrorCode::OUT_OF_DEVICE_MEMORY),
        ] {
            assert_eq!(refused_where_the_device_is_lost(device, answered), answered);
        }
        assert!(!is_lost(device));
    }
}

/// A loss only the test's own thread finds: every test of a process shares
/// its one device.
#[cfg(test)]
pub(crate) mod loss_faked_under_test {
    use std::cell::Cell;

    thread_local! {
        pub(super) static THIS_THREAD_FINDS_THE_DEVICE_LOST: Cell<bool> = const { Cell::new(false) };
    }

    /// Do `work` with this thread finding every device lost.
    pub(crate) fn with_the_device_lost_on_this_thread<Outcome>(
        work: impl FnOnce() -> Outcome,
    ) -> Outcome {
        struct FoundAgainOnDrop;
        impl Drop for FoundAgainOnDrop {
            fn drop(&mut self) {
                THIS_THREAD_FINDS_THE_DEVICE_LOST.set(false);
            }
        }
        THIS_THREAD_FINDS_THE_DEVICE_LOST.set(true);
        let _found_again = FoundAgainOnDrop;
        work()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::loss_faked_under_test::with_the_device_lost_on_this_thread;
    use crate::core::context::GpuContext;
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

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
        for answered in with_the_device_lost_on_this_thread(wait_for_each) {
            answered.expect_err("the device is lost");
        }
    }
}
