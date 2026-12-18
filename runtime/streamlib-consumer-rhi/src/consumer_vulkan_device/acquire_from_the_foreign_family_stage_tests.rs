// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which stages an acquire recorded into a submission may be ordered after,
//! decided with no GPU.

use vulkanalia::vk;

use super::consumer_vulkan_device_queue_submission::the_stages_an_acquire_orders_after;
use crate::ConsumerRhiError;

#[test]
fn an_ownership_transfer_is_ordered_only_after_a_wait_at_all_commands() {
    assert!(
        the_stages_an_acquire_orders_after(true, vk::PipelineStageFlags2::ALL_COMMANDS).is_ok()
    );
    let narrower =
        the_stages_an_acquire_orders_after(true, vk::PipelineStageFlags2::COMPUTE_SHADER);
    assert!(
        matches!(&narrower, Err(ConsumerRhiError::Configuration(why)) if why.contains("ALL_COMMANDS")),
        "a narrower stage is refused, as Vulkan ignores it for an acquire: {narrower:?}"
    );
}

#[test]
fn a_same_family_transition_is_ordered_after_any_stages() {
    assert!(
        the_stages_an_acquire_orders_after(false, vk::PipelineStageFlags2::COMPUTE_SHADER).is_ok()
    );
}
