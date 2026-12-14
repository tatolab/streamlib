// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one recorder every lowered pass is recorded by.

use super::*;
use std::collections::HashSet;

use super::pass_lowering::{
    LoweredPass, LoweredPassNamed, LoweredRasterPass, LoweredTarget, LoweredTargetStart,
};
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::core::context::texture_pools_and_rings::texture_registration::TextureLayoutSettledByThisCopy;

/// What a recording of lowered passes has done so far: the layout it left
/// each image in, which a later pass barriers from and the submission
/// publishes, and the images it wrote, which a later copy may read.
///
/// Layouts are tracked by image, which is what a layout belongs to: two
/// registrations of one image, as an imported surface resolved twice, are one
/// layout. The barriers here take the wide source scope: whatever wrote a
/// resource before a pass, an earlier pass, a transfer upload, a camera,
/// another node, is not the recording's to know.
#[derive(Default)]
pub(super) struct PassRecorder {
    pub(super) layout_each_image_landed_in: HashMap<vulkanalia::vk::Image, VulkanLayout>,
    images_written: HashSet<vulkanalia::vk::Image>,
    pub(super) copied_layouts: Vec<TextureLayoutSettledByThisCopy>,
    a_raster_pass_recorded: bool,
}

/// Where a recording of lowered passes writes its GPU timestamp marks.
pub(super) struct GpuTimestampMarksOfAPassList {
    /// Whether the copies ahead of the first raster pass end an interval of
    /// their own, so the first raster pass's GPU time is its own.
    pub(super) after_the_leading_copies: bool,
}

impl GpuTimestampMarksOfAPassList {
    /// The marks a recording of `passes` writes: one after each raster pass,
    /// and one after the copies ahead of the first, unless the raster passes
    /// take every mark a recording holds.
    pub(super) fn of(passes: &[LoweredPassNamed]) -> Self {
        let leading_copies = passes
            .iter()
            .take_while(|named| matches!(named.pass, LoweredPass::Copy(_)))
            .count();
        let raster_passes = passes
            .iter()
            .filter(|named| matches!(named.pass, LoweredPass::Raster(_)))
            .count();
        Self {
            after_the_leading_copies: leading_copies > 0
                && raster_passes < crate::vulkan::rhi::MOST_GPU_TIMESTAMP_MARKS as usize,
        }
    }
}

impl PassRecorder {
    /// Record `passes` in order into `recorder`, each raster pass through the
    /// slot of its kernel's descriptor ring at its index in `slots`, with the
    /// marks `marks` names. A refusal names the pass it came from.
    pub(super) fn record(
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
        marks: &GpuTimestampMarksOfAPassList,
    ) -> Result<Self> {
        let mut recorded = Self::default();
        let mut leading_copies_ended = false;
        for (named, slot) in passes.iter().zip(slots) {
            match (&named.pass, slot) {
                (LoweredPass::Copy(copy), _) => recorded
                    .record_one_copy(recorder, copy)
                    .map_err(|refusal| named.refusal_in_this_pass(refusal))?,
                (LoweredPass::Raster(raster), Some(slot)) => {
                    if marks.after_the_leading_copies && !leading_copies_ended {
                        recorder.record_a_gpu_timestamp_mark();
                    }
                    leading_copies_ended = true;
                    recorded
                        .record_one_raster_pass(recorder, raster, *slot)
                        .map_err(|refusal| named.refusal_in_this_pass(refusal))?;
                    recorder.record_a_gpu_timestamp_mark();
                }
                (LoweredPass::Raster(_), None) => {
                    return Err(named.refusal_in_this_pass(Error::GpuError(
                        "a raster pass was given no slot of its kernel's descriptor ring".into(),
                    )));
                }
            }
        }
        // A list of copies alone ends their interval as one ahead of draws.
        if marks.after_the_leading_copies && !leading_copies_ended {
            recorder.record_a_gpu_timestamp_mark();
        }
        Ok(recorded)
    }

    /// The layout `registration`'s image is in so far: where the recording
    /// left it, else `before_the_recording`.
    fn layout_so_far(
        &mut self,
        registration: &TextureRegistration,
        before_the_recording: impl FnOnce() -> VulkanLayout,
    ) -> Option<(vulkanalia::vk::Image, VulkanLayout)> {
        let image = registration.texture().vulkan_inner().image()?;
        let layout = *self
            .layout_each_image_landed_in
            .entry(image)
            .or_insert_with(before_the_recording);
        Some((image, layout))
    }

    /// Record `copy`, each texture found where the recording has left its
    /// image so far, its source refused unless written before the recording or
    /// by a pass recorded ahead of it.
    fn record_one_copy(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        copy: &ResolvedSurfaceCopy,
    ) -> Result<()> {
        let layouts = &self.layout_each_image_landed_in;
        let written = &self.images_written;
        let settled = copy.record_in_a_batch(
            recorder,
            &|registration| {
                let image = registration.texture().vulkan_inner().image()?;
                layouts.get(&image).copied()
            },
            &|registration| {
                registration
                    .texture()
                    .vulkan_inner()
                    .image()
                    .is_some_and(|image| written.contains(&image))
            },
        )?;
        if let Some(settled) = settled {
            if let Some(image) = settled.registration.texture().vulkan_inner().image() {
                self.layout_each_image_landed_in
                    .insert(image, settled.settled_layout);
                self.images_written.insert(image);
            }
            self.copied_layouts.push(settled);
        }
        Ok(())
    }

    /// Record `raster`'s input barriers and its pass through `slot`.
    fn record_one_raster_pass(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        raster: &LoweredRasterPass,
        slot: u32,
    ) -> Result<()> {
        use crate::vulkan::rhi::{
            OffscreenColorTarget, OffscreenDepthTarget, VulkanAccess, VulkanStage,
        };

        // A buffer has no layout to compare, so it is barriered on every
        // pass: the barrier is the memory dependency itself.
        for buffer in &raster.bound_storage_buffers {
            recorder.record_buffer_barrier(
                buffer,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_GRAPHICS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
            )?;
        }
        let mut images_barriered_for_this_pass = Vec::new();
        for bound in &raster.bound_textures {
            let (image, layout_so_far) = self
                .layout_so_far(&bound.registration, || bound.registration.current_layout())
                .ok_or_else(|| {
                    Error::GpuError(
                        "a binding names a texture with no image, which a descriptor cannot be \
                         written from"
                            .to_string(),
                    )
                })?;
            // One texture bound at two bindings is one image and one barrier.
            if images_barriered_for_this_pass.contains(&image) {
                continue;
            }
            images_barriered_for_this_pass.push(image);
            // A storage image the pass writes is barriered even with no
            // layout to change: the barrier orders the write after the
            // image's earlier readers.
            if layout_so_far == bound.required_layout && !bound.written {
                continue;
            }
            recorder.record_image_barrier(
                bound.registration.texture(),
                layout_so_far,
                bound.required_layout,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_GRAPHICS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
            )?;
            self.layout_each_image_landed_in
                .insert(image, bound.required_layout);
        }
        // Geometry an earlier pass of this recording wrote through a storage
        // binding reaches the vertex fetch only behind a barrier of its own.
        if self.a_raster_pass_recorded {
            for buffer in &raster.geometry_buffers {
                recorder.record_buffer_barrier(
                    buffer,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::VERTEX_INPUT,
                    VulkanAccess::MEMORY_WRITE,
                    VulkanAccess::VERTEX_ATTRIBUTE_READ | VulkanAccess::INDEX_READ,
                )?;
            }
        }

        let color_targets: Vec<OffscreenColorTarget<'_>> = raster
            .color_targets
            .iter()
            .map(|target| OffscreenColorTarget {
                texture: target.registration.texture(),
                mip_level: target.mip_level,
                array_layer: target.array_layer,
                start: self.attachment_start(target),
            })
            .collect();
        let depth_target = raster
            .depth_target
            .as_ref()
            .map(|target| OffscreenDepthTarget {
                texture: target.registration.texture(),
                start: self.attachment_start(target),
            });
        recorder.record_offscreen_graphics_pass(
            &raster.draw_bindings,
            slot,
            &color_targets,
            depth_target,
            raster.extent,
            raster.draw,
        )?;
        self.a_raster_pass_recorded = true;
        let drawn = raster
            .color_targets
            .iter()
            .map(|target| (target, VulkanLayout::COLOR_ATTACHMENT_OPTIMAL))
            .map(|(target, layout)| (&target.registration, layout))
            .chain(raster.depth_target.iter().map(|target| {
                (
                    &target.registration,
                    VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                )
            }));
        for (registration, layout) in drawn {
            if let Some(image) = registration.texture().vulkan_inner().image() {
                self.layout_each_image_landed_in.insert(image, layout);
                self.images_written.insert(image);
            }
        }
        Ok(())
    }

    /// What `target` holds when its pass starts, entered from the layout the
    /// recording has left its image in so far — read as a reader reads it,
    /// so a macOS surface a CPU lock filled keeps what it holds.
    ///
    /// A kept target still UNDEFINED there holds nothing any write left, so
    /// it is cleared rather than drawn over undefined pixels. A target with a
    /// mip chain or a cube's faces clears only the level of the face drawn: a
    /// whole clear enters from UNDEFINED, which would discard every level of
    /// every face.
    fn attachment_start<V: Copy>(
        &mut self,
        target: &LoweredTarget<V>,
    ) -> crate::vulkan::rhi::OffscreenAttachmentStart<V> {
        use crate::vulkan::rhi::OffscreenAttachmentStart;
        // A chain or a cube is never an IOSurface, so the reader's view of an
        // UNDEFINED macOS surface as GENERAL would name a layout its image is
        // not in.
        let texture = target.registration.texture();
        let has_images_the_draw_leaves_alone =
            texture.mip_level_count() > 1 || !texture.shape().is_flat();
        let layout_at_the_start = || {
            if has_images_the_draw_leaves_alone {
                target.registration.current_layout()
            } else {
                target.registration.layout_a_reader_barriers_from()
            }
        };
        let layout_now = match self.layout_so_far(&target.registration, layout_at_the_start) {
            Some((_, layout)) => layout,
            None => layout_at_the_start(),
        };
        let clear_value = match target.start {
            LoweredTargetStart::Keep { .. } if layout_now != VulkanLayout::UNDEFINED => {
                return OffscreenAttachmentStart::Keep { layout_now };
            }
            LoweredTargetStart::Keep {
                where_never_written,
            } => where_never_written,
            LoweredTargetStart::ClearTo(value) => value,
        };
        if has_images_the_draw_leaves_alone {
            return OffscreenAttachmentStart::ClearLevelTo {
                value: clear_value,
                layout_now,
            };
        }
        OffscreenAttachmentStart::ClearTo(clear_value)
    }
}
