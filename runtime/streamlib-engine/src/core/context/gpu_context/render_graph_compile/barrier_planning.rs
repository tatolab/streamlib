// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Planning the barriers the graph records in one call before a pass, each
//! image's subresources that need one alike gathered into as few ranges as
//! they cover.

use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use super::subresource_states::BarrierNeeded;
use crate::vulkan::rhi::{
    BarrierBatch, BufferBarrierOfABatch, ImageAspect, ImageBarrierOfABatch, StagesAndAccesses,
};

/// What one image barrier is, apart from the subresources it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OneTransition {
    pub(crate) image: u64,
    pub(crate) aspect: ImageAspect,
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
    /// The layout it moves the image from, and the one it moves it to.
    pub(crate) layouts: (VulkanLayout, VulkanLayout),
}

/// The barriers one batch gathers as subresources are found to need them,
/// in the order the first of each kind is found.
#[derive(Default)]
pub(crate) struct BarrierBatchBeingPlanned {
    /// Each transition, with the layer and level of every subresource it
    /// covers in rising order.
    image_transitions: Vec<(OneTransition, Vec<(u32, u32)>)>,
    buffers: Vec<BufferBarrierOfABatch>,
}

impl BarrierBatchBeingPlanned {
    /// Add `transition` for the `(layer, level)` `subresource` of its image,
    /// each of an image's subresources added once, in rising order.
    pub(crate) fn add_image_subresource(
        &mut self,
        transition: OneTransition,
        subresource: (u32, u32),
    ) {
        match self
            .image_transitions
            .iter_mut()
            .find(|(planned, _)| *planned == transition)
        {
            Some((_, subresources)) => subresources.push(subresource),
            None => self.image_transitions.push((transition, vec![subresource])),
        }
    }

    /// Add `needed` for the whole of `buffer`, which a batch adds once.
    pub(crate) fn add_buffer(&mut self, buffer: u64, needed: &BarrierNeeded) {
        self.buffers.push(BufferBarrierOfABatch {
            buffer,
            src: needed.src,
            dst: needed.dst,
        });
    }

    /// The batch, each image transition's subresources gathered into runs of
    /// levels, and runs alike in neighboring layers into one range.
    pub(crate) fn planned(self) -> BarrierBatch {
        let mut images = Vec::new();
        for (transition, subresources) in self.image_transitions {
            for (levels, layers) in ranges_covering(&subresources) {
                images.push(ImageBarrierOfABatch {
                    image: transition.image,
                    aspect: transition.aspect,
                    levels,
                    layers,
                    src: transition.src,
                    dst: transition.dst,
                    old_layout: transition.layouts.0,
                    new_layout: transition.layouts.1,
                });
            }
        }
        BarrierBatch {
            images,
            buffers: self.buffers,
        }
    }
}

/// The ranges of levels and of layers that cover just `subresources`, each
/// a layer and a level, in rising order.
fn ranges_covering(subresources: &[(u32, u32)]) -> Vec<(Range<u32>, Range<u32>)> {
    let mut runs: Vec<(u32, Range<u32>)> = Vec::new();
    for &(layer, level) in subresources {
        match runs.last_mut() {
            Some((run_layer, levels)) if *run_layer == layer && levels.end == level => {
                levels.end = level + 1;
            }
            _ => runs.push((layer, level..level + 1)),
        }
    }
    let mut ranges: Vec<(Range<u32>, Range<u32>)> = Vec::new();
    for (layer, levels) in runs {
        match ranges
            .iter_mut()
            .find(|(earlier_levels, layers)| *earlier_levels == levels && layers.end == layer)
        {
            Some((_, layers)) => layers.end = layer + 1,
            None => ranges.push((levels, layer..layer + 1)),
        }
    }
    ranges
}
