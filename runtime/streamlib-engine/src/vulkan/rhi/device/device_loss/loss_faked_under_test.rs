// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
pub(crate) fn with_the_gpu_lost_on_this_thread<Outcome>(work: impl FnOnce() -> Outcome) -> Outcome {
    THIS_THREAD_FINDS_THE_GPU_LOST.set(true);
    let _found_again = FoundAgainOnDrop;
    work()
}
