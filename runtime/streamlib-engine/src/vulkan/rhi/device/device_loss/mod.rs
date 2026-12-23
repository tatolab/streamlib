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
pub(crate) mod loss_faked_under_test;

#[cfg(test)]
mod tests;
