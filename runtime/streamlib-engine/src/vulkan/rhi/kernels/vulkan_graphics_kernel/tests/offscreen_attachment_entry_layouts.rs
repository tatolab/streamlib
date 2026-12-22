// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layout an offscreen attachment enters a pass from, for each way the
//! pass may start it.

use super::super::OffscreenAttachmentStart;
use crate::core::rhi::VulkanLayout;

#[test]
fn a_whole_clear_enters_from_undefined_and_a_kept_or_level_cleared_target_from_its_layout() {
    assert_eq!(
        OffscreenAttachmentStart::ClearTo([0.0f32; 4]).layout_it_enters_from(),
        VulkanLayout::UNDEFINED
    );
    assert_eq!(
        OffscreenAttachmentStart::<[f32; 4]>::Keep {
            layout_now: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        }
        .layout_it_enters_from(),
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    );
    assert_eq!(
        OffscreenAttachmentStart::ClearLevelTo {
            value: 1.0f32,
            layout_now: VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        }
        .layout_it_enters_from(),
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL
    );
    assert_eq!(
        OffscreenAttachmentStart::ClearLevelTo {
            value: [0.0f32; 4],
            layout_now: VulkanLayout::UNDEFINED,
        }
        .layout_it_enters_from(),
        VulkanLayout::UNDEFINED,
        "a level clear of a texture holding nothing yet enters from UNDEFINED"
    );
}
