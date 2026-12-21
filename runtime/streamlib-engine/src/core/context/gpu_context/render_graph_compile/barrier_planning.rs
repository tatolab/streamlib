// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Planning the barriers the graph records in one call before a pass, each image's
//! subresources that need one alike gathered into as few ranges as they
//! cover.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use super::subresource_states::BarrierNeeded;
use crate::vulkan::rhi::{
    BarrierBatch, BufferBarrierOfABatch, ImageAspect, ImageBarrierOfABatch, StagesAndAccesses,
    VulkanAccess, VulkanStage,
};

/// What one image barrier is, apart from the subresources it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct OneTransition {
    image: u64,
    aspect: ImageAspect,
    src: (u64, u64),
    dst: (u64, u64),
    layouts: (i32, i32),
}

/// The barriers one batch gathers as subresources are found to need them,
/// in the order the first of each kind is found.
#[derive(Default)]
pub(crate) struct BarrierBatchBeingPlanned {
    image_transitions: BTreeMap<OneTransition, (usize, BTreeSet<(u32, u32)>)>,
    buffers: Vec<BufferBarrierOfABatch>,
    found: usize,
}

impl BarrierBatchBeingPlanned {
    /// Add `needed` for `level` of `layer` of `image`.
    pub(crate) fn add_image_subresource(
        &mut self,
        image: u64,
        aspect: ImageAspect,
        layer: u32,
        level: u32,
        needed: &BarrierNeeded,
    ) {
        let (old_layout, new_layout) = needed
            .layouts
            .expect("an image's barrier names the layouts it moves it between");
        let transition = OneTransition {
            image,
            aspect,
            src: (needed.src.stages.0, needed.src.accesses.0),
            dst: (needed.dst.stages.0, needed.dst.accesses.0),
            layouts: (old_layout.0, new_layout.0),
        };
        let found = self.found;
        let (_, subresources) = self
            .image_transitions
            .entry(transition)
            .or_insert_with(|| (found, BTreeSet::new()));
        subresources.insert((layer, level));
        self.found += 1;
    }

    /// Add `needed` for the whole of `buffer`, merged with what the batch
    /// already waits for there.
    pub(crate) fn add_buffer(&mut self, buffer: u64, needed: &BarrierNeeded) {
        match self
            .buffers
            .iter_mut()
            .find(|planned| planned.buffer == buffer)
        {
            Some(planned) => {
                planned.src = planned.src.and(needed.src);
                planned.dst = planned.dst.and(needed.dst);
            }
            None => self.buffers.push(BufferBarrierOfABatch {
                buffer,
                src: needed.src,
                dst: needed.dst,
            }),
        }
    }

    /// The batch, each image transition's subresources gathered into runs of
    /// levels, and runs alike in neighboring layers into one range.
    pub(crate) fn planned(self) -> BarrierBatch {
        let mut transitions: Vec<_> = self.image_transitions.into_iter().collect();
        transitions.sort_by_key(|(_, (found, _))| *found);
        let mut images = Vec::new();
        for (transition, (_, subresources)) in transitions {
            let mut levels_of_each_layer: BTreeMap<u32, Vec<Range<u32>>> = BTreeMap::new();
            for (layer, level) in subresources {
                let runs = levels_of_each_layer.entry(layer).or_default();
                match runs.last_mut() {
                    Some(run) if run.end == level => run.end = level + 1,
                    _ => runs.push(level..level + 1),
                }
            }
            let mut ranges: Vec<(Range<u32>, Range<u32>)> = Vec::new();
            for (layer, runs) in levels_of_each_layer {
                for levels in runs {
                    match ranges.iter_mut().find(|(earlier_levels, layers)| {
                        *earlier_levels == levels && layers.end == layer
                    }) {
                        Some((_, layers)) => layers.end = layer + 1,
                        None => ranges.push((levels, layer..layer + 1)),
                    }
                }
            }
            for (levels, layers) in ranges {
                images.push(ImageBarrierOfABatch {
                    image: transition.image,
                    aspect: transition.aspect,
                    levels,
                    layers,
                    src: StagesAndAccesses::of(
                        VulkanStage(transition.src.0),
                        VulkanAccess(transition.src.1),
                    ),
                    dst: StagesAndAccesses::of(
                        VulkanStage(transition.dst.0),
                        VulkanAccess(transition.dst.1),
                    ),
                    old_layout: VulkanLayout(transition.layouts.0),
                    new_layout: VulkanLayout(transition.layouts.1),
                });
            }
        }
        BarrierBatch {
            images,
            buffers: self.buffers,
        }
    }
}
