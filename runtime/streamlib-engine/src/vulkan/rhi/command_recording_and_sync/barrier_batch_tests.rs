// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a barrier side names on a queue that runs compute and copies alone.

use super::barrier_batch::StagesAndAccesses;
use super::vulkan_pipeline_flags::{VulkanAccess, VulkanStage};

/// A side naming the graphics queue's stages beside the compute queue's own
/// keeps its own alone: `vkCmdPipelineBarrier2` refuses a stage the queue's
/// family cannot run.
#[test]
fn a_compute_queue_names_its_own_stages_and_accesses_alone() {
    let read_by_both = StagesAndAccesses::of(
        VulkanStage::FRAGMENT_SHADER | VulkanStage::COMPUTE_SHADER,
        VulkanAccess::SHADER_SAMPLED_READ | VulkanAccess::COLOR_ATTACHMENT_READ,
    );
    assert_eq!(
        read_by_both.as_a_compute_queue_names_it(),
        StagesAndAccesses::of(
            VulkanStage::COMPUTE_SHADER,
            VulkanAccess::SHADER_SAMPLED_READ
        )
    );
}

/// A side naming a draw alone is ordered by the semaphore between the queues:
/// it names every command, so the barrier chains with that wait, and no access.
#[test]
fn a_compute_queue_chains_a_draws_side_to_what_it_waits_for() {
    let drawn = StagesAndAccesses::of(
        VulkanStage::COLOR_ATTACHMENT_OUTPUT,
        VulkanAccess::COLOR_ATTACHMENT_WRITE,
    );
    let chained = StagesAndAccesses::of(VulkanStage::ALL_COMMANDS, VulkanAccess::NONE);
    assert_eq!(drawn.as_a_compute_queue_names_it(), chained);
    assert_eq!(
        StagesAndAccesses::NOTHING.as_a_compute_queue_names_it(),
        chained
    );
}
