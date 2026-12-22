// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Planning the barriers the graph records in one call before a pass, each
//! image's subresources that need one alike gathered into as few ranges as
//! they cover.

use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use super::GraphBarrierBatch;
use super::subresource_states::BarrierNeeded;
use crate::vulkan::rhi::{
    BarrierBatch, BufferBarrierOfABatch, ImageAspect, ImageBarrierOfABatch, StagesAndAccesses,
};

/// What one image barrier is, apart from the subresources it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OneTransition {
    /// The image, by its place among the graph's resources.
    pub(crate) image: usize,
    pub(crate) aspect: ImageAspect,
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
    /// The layout it moves the image from, and the one it moves it to.
    pub(crate) layouts: (VulkanLayout, VulkanLayout),
}

impl OneTransition {
    fn over(&self, levels: Range<u32>, layers: Range<u32>) -> ImageBarrierOfABatch<usize> {
        ImageBarrierOfABatch {
            image: self.image,
            aspect: self.aspect,
            levels,
            layers,
            src: self.src,
            dst: self.dst,
            old_layout: self.layouts.0,
            new_layout: self.layouts.1,
        }
    }
}

/// The subresources of its image one transition covers.
enum SubresourcesCovered {
    /// Every one, as these levels of these layers.
    Whole {
        levels: Range<u32>,
        layers: Range<u32>,
    },
    /// Each by its layer and level, in rising order.
    Each(Vec<(u32, u32)>),
}

/// The barriers one batch gathers as subresources are found to need them,
/// in the order the first of each kind is found.
#[derive(Default)]
pub(crate) struct BarrierBatchBeingPlanned {
    image_transitions: Vec<(OneTransition, SubresourcesCovered)>,
    buffers: Vec<BufferBarrierOfABatch<usize>>,
}

impl BarrierBatchBeingPlanned {
    /// Add `transition` for the `(layer, level)` `subresource` of its image,
    /// each of an image's subresources added once, in rising order.
    pub(crate) fn add_image_subresource(
        &mut self,
        transition: OneTransition,
        subresource: (u32, u32),
    ) {
        for (planned, covered) in &mut self.image_transitions {
            if let SubresourcesCovered::Each(subresources) = covered
                && *planned == transition
            {
                subresources.push(subresource);
                return;
            }
        }
        self.image_transitions
            .push((transition, SubresourcesCovered::Each(vec![subresource])));
    }

    /// Add `transition` for the whole of its image, which is `levels` of
    /// `layers`, and which the batch adds nothing else for.
    pub(crate) fn add_whole_image(
        &mut self,
        transition: OneTransition,
        levels: Range<u32>,
        layers: Range<u32>,
    ) {
        self.image_transitions
            .push((transition, SubresourcesCovered::Whole { levels, layers }));
    }

    /// Add `needed` for the whole of `buffer`, which a batch adds once.
    pub(crate) fn add_buffer(&mut self, buffer: usize, needed: &BarrierNeeded) {
        self.buffers.push(BufferBarrierOfABatch {
            buffer,
            src: needed.src,
            dst: needed.dst,
        });
    }

    /// The batch, each image transition's subresources gathered into runs of
    /// levels, and runs alike in neighboring layers into one range.
    pub(crate) fn planned(self) -> GraphBarrierBatch {
        let mut images = Vec::new();
        for (transition, covered) in self.image_transitions {
            match covered {
                SubresourcesCovered::Whole { levels, layers } => {
                    images.push(transition.over(levels, layers));
                }
                SubresourcesCovered::Each(subresources) => images.extend(
                    ranges_covering(&subresources)
                        .into_iter()
                        .map(|(levels, layers)| transition.over(levels, layers)),
                ),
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
