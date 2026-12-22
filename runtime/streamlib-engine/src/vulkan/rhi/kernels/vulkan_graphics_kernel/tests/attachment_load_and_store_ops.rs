// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The load op and store op each start and store of an attachment is recorded
//! as.

use vulkanalia::vk;

use super::super::offscreen_attachment_entry::{load_op_and_clear_value_of, store_op_of};
use super::super::{AttachmentStore, OffscreenAttachmentStart};
use crate::core::rhi::VulkanLayout;

/// Fail-without-fix: begin a target nothing cares for with a load or a
/// clear, or store one nothing reads, and its op is another than named.
#[test]
fn each_start_and_store_of_an_attachment_is_the_op_it_names() {
    let layout_now = VulkanLayout::COLOR_ATTACHMENT_OPTIMAL;
    let starts = [
        OffscreenAttachmentStart::ClearTo(0.5),
        OffscreenAttachmentStart::ClearLevelTo {
            value: 0.25,
            layout_now,
        },
        OffscreenAttachmentStart::Keep { layout_now },
        OffscreenAttachmentStart::DontCare { layout_now },
    ];
    assert_eq!(
        starts.map(|start| load_op_and_clear_value_of(&start)),
        [
            (vk::AttachmentLoadOp::CLEAR, Some(0.5)),
            (vk::AttachmentLoadOp::CLEAR, Some(0.25)),
            (vk::AttachmentLoadOp::LOAD, None),
            (vk::AttachmentLoadOp::DONT_CARE, None),
        ]
    );
    assert_eq!(
        [
            AttachmentStore::Stored,
            AttachmentStore::NotStored,
            AttachmentStore::LeftAsItWas
        ]
        .map(store_op_of),
        [
            vk::AttachmentStoreOp::STORE,
            vk::AttachmentStoreOp::DONT_CARE,
            vk::AttachmentStoreOp::NONE
        ]
    );
}
