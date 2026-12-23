// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The barriers one `vkCmdPipelineBarrier2` records, as data: each names an
//! image or buffer, by its raw Vulkan handle where it is recorded, and the
//! stages and accesses on each side, so what plans them never holds a command
//! buffer.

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

    /// What a queue that runs compute and copies alone names of this side: its
    /// own stages and accesses. Where none of the stages is one of its own,
    /// every command's, which chains the barrier to what the submission waits
    /// for and to what waits for it: work of the graphics queue is ahead of it
    /// or behind it through a semaphore, never through this barrier.
    pub(crate) fn as_a_compute_queue_names_it(self) -> Self {
        let own_stages = VulkanStage::ALL_COMMANDS
            | VulkanStage::ALL_TRANSFER
            | VulkanStage::COPY
            | VulkanStage::COMPUTE_SHADER
            | VulkanStage::HOST
            | VulkanStage::TOP_OF_PIPE
            | VulkanStage::BOTTOM_OF_PIPE;
        let own_accesses = VulkanAccess::SHADER_READ
            | VulkanAccess::SHADER_SAMPLED_READ
            | VulkanAccess::SHADER_WRITE
            | VulkanAccess::SHADER_STORAGE_READ
            | VulkanAccess::SHADER_STORAGE_WRITE
            | VulkanAccess::TRANSFER_READ
            | VulkanAccess::TRANSFER_WRITE
            | VulkanAccess::HOST_READ
            | VulkanAccess::HOST_WRITE
            | VulkanAccess::MEMORY_READ
            | VulkanAccess::MEMORY_WRITE;
        let stages = VulkanStage(self.stages.0 & own_stages.0);
        if stages != VulkanStage::NONE {
            Self {
                stages,
                accesses: VulkanAccess(self.accesses.0 & own_accesses.0),
            }
        } else {
            Self {
                stages: VulkanStage::ALL_COMMANDS,
                accesses: VulkanAccess::NONE,
            }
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
pub(crate) struct ImageBarrierOfABatch<Named = u64> {
    /// The image, by its raw Vulkan handle or as what planned it names it.
    pub(crate) image: Named,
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
pub(crate) struct BufferBarrierOfABatch<Named = u64> {
    /// The buffer, by its raw Vulkan handle or as what planned it names it.
    pub(crate) buffer: Named,
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
}

/// Every barrier recorded in one call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BarrierBatch<Named = u64> {
    pub(crate) images: Vec<ImageBarrierOfABatch<Named>>,
    pub(crate) buffers: Vec<BufferBarrierOfABatch<Named>>,
}

impl<Named> BarrierBatch<Named> {
    pub(crate) fn is_empty(&self) -> bool {
        self.images.is_empty() && self.buffers.is_empty()
    }

    /// Hold in `into`, in place of what it held, these barriers with each
    /// image and buffer named as `renamed` names it.
    pub(crate) fn rename_into<Renamed>(
        &self,
        into: &mut BarrierBatch<Renamed>,
        renamed: impl Fn(&Named) -> Renamed,
    ) {
        into.images.clear();
        into.images
            .extend(self.images.iter().map(|barrier| ImageBarrierOfABatch {
                image: renamed(&barrier.image),
                aspect: barrier.aspect,
                levels: barrier.levels.clone(),
                layers: barrier.layers.clone(),
                src: barrier.src,
                dst: barrier.dst,
                old_layout: barrier.old_layout,
                new_layout: barrier.new_layout,
            }));
        into.buffers.clear();
        into.buffers
            .extend(self.buffers.iter().map(|barrier| BufferBarrierOfABatch {
                buffer: renamed(&barrier.buffer),
                src: barrier.src,
                dst: barrier.dst,
            }));
    }
}
