// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Command buffers, queues, recorders and their barrier flags, submission completion and
//! timeline semaphores.

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "only a render graph's tests plan a batch until the recorder records one"
    )
)]
pub(super) mod barrier_batch;
pub(super) mod timeline_submit_infos;
pub(super) mod vulkan_command_buffer;
pub(super) mod vulkan_command_queue;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) mod vulkan_command_recorder;
pub(super) mod vulkan_pipeline_flags;
pub(super) mod vulkan_queue_submission_completion;
pub(super) mod vulkan_queue_submissions_using_a_resource;
pub(super) mod vulkan_sync;
