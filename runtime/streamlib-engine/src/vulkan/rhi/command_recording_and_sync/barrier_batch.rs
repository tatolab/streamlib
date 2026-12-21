// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The barriers one `vkCmdPipelineBarrier2` records, as data: each names an
//! image or buffer by its raw Vulkan handle and the stages and accesses on
//! each side, so what plans them never holds a command buffer.

use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use super::vulkan_pipeline_flags::{VulkanAccess, VulkanStage};
use crate::core::rhi::TextureFormat;

/// Stages, and the accesses made in them, as one barrier side names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StagesAndAccesses {
    pub(crate) stages: VulkanStage,
    pub(crate) accesses: VulkanAccess,
}

impl StagesAndAccesses {
    pub(crate) const NOTHING: Self = Self {
        stages: VulkanStage::NONE,
        accesses: VulkanAccess::NONE,
    };

    pub(crate) const fn of(stages: VulkanStage, accesses: VulkanAccess) -> Self {
        Self { stages, accesses }
    }

    /// Whether no stage and no access is named.
    pub(crate) fn is_nothing(self) -> bool {
        self.stages.0 == 0 && self.accesses.0 == 0
    }

    /// Whether every stage and access of `other` is named here too.
    pub(crate) fn covers(self, other: Self) -> bool {
        other.stages.0 & !self.stages.0 == 0 && other.accesses.0 & !self.accesses.0 == 0
    }

    /// Every stage and access named here or in `other`.
    pub(crate) fn and(self, other: Self) -> Self {
        Self {
            stages: self.stages | other.stages,
            accesses: self.accesses | other.accesses,
        }
    }

    /// The stages and accesses named both here and in `other`.
    pub(crate) fn in_common_with(self, other: Self) -> Self {
        Self {
            stages: VulkanStage(self.stages.0 & other.stages.0),
            accesses: VulkanAccess(self.accesses.0 & other.accesses.0),
        }
    }
}

/// Which aspect of an image its barriers name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ImageAspect {
    Color,
    Depth,
}

impl ImageAspect {
    /// The aspect an image of `format` has.
    pub(crate) fn of_the_format(format: TextureFormat) -> Self {
        if format.is_depth() {
            Self::Depth
        } else {
            Self::Color
        }
    }
}

/// One image barrier of a batch, over `levels` of `layers`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageBarrierOfABatch {
    /// The image, by its raw Vulkan handle.
    pub(crate) image: u64,
    pub(crate) aspect: ImageAspect,
    pub(crate) levels: Range<u32>,
    pub(crate) layers: Range<u32>,
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
    pub(crate) old_layout: VulkanLayout,
    pub(crate) new_layout: VulkanLayout,
}

/// One buffer barrier of a batch, over the whole buffer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BufferBarrierOfABatch {
    /// The buffer, by its raw Vulkan handle.
    pub(crate) buffer: u64,
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
}

/// Every barrier recorded in one call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BarrierBatch {
    pub(crate) images: Vec<ImageBarrierOfABatch>,
    pub(crate) buffers: Vec<BufferBarrierOfABatch>,
}

impl BarrierBatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.images.is_empty() && self.buffers.is_empty()
    }
}
