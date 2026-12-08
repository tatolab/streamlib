// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layout an offscreen attachment enters a pass from, for each way the
//! pass may start it.

use vulkanalia::vk;

use super::super::OffscreenAttachmentStart;
use super::super::offscreen_attachment_entry::layout_the_attachment_enters_from;
use crate::core::rhi::VulkanLayout;

#[test]
fn a_whole_clear_enters_from_undefined_and_a_kept_or_level_cleared_target_from_its_layout() {
    assert_eq!(
        layout_the_attachment_enters_from(&OffscreenAttachmentStart::ClearTo([0.0f32; 4])),
        vk::ImageLayout::UNDEFINED
    );
    assert_eq!(
        layout_the_attachment_enters_from(&OffscreenAttachmentStart::<[f32; 4]>::Keep {
            layout_now: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        }),
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
    );
    assert_eq!(
        layout_the_attachment_enters_from(&OffscreenAttachmentStart::ClearLevelTo {
            value: 1.0f32,
            layout_now: VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        }),
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
    );
    assert_eq!(
        layout_the_attachment_enters_from(&OffscreenAttachmentStart::ClearLevelTo {
            value: [0.0f32; 4],
            layout_now: VulkanLayout::UNDEFINED,
        }),
        vk::ImageLayout::UNDEFINED,
        "a level clear of a texture holding nothing yet enters from UNDEFINED"
    );
}
