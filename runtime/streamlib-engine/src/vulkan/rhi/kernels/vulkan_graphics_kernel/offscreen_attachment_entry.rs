// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An offscreen pass's attachments: the checks that refuse a target before
//! anything is recorded, and the view each draws through.

use vulkanalia::vk;

use crate::core::rhi::Texture;
use crate::core::{Error, Result};

use super::{
    AttachmentStore, OffscreenAttachmentStart, OffscreenColorTarget, OffscreenDepthTarget,
    VulkanGraphicsKernelInner,
};

/// A pass's color attachment, the view of its drawn level resolved before recording.
pub(super) struct ResolvedColorAttachment {
    pub(super) view: vk::ImageView,
    pub(super) start: OffscreenAttachmentStart<[f32; 4]>,
}

/// A pass's depth attachment, its view resolved before recording.
pub(super) struct ResolvedDepthAttachment {
    pub(super) view: vk::ImageView,
    pub(super) start: OffscreenAttachmentStart<f32>,
}

impl VulkanGraphicsKernelInner {
    /// Refuse color targets the pipeline cannot draw into, and resolve the
    /// rest: one per color format it declares, in order, each of that
    /// format, naming a mip level the texture has, that level at least the
    /// pass's extent, and with a start that keeps the texture's other levels.
    /// A fragment stage writes its outputs by position, so a target out of
    /// place would take another output's values.
    pub(super) fn resolve_the_color_targets(
        &self,
        color_targets: &[OffscreenColorTarget<'_>],
        extent: (u32, u32),
    ) -> Result<Vec<ResolvedColorAttachment>> {
        use crate::host_rhi::HostTextureExt;
        let declared = &self.pipeline_state.attachment_formats.color;
        if color_targets.len() != declared.len() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': the pass names {} color targets, and the pipeline \
                 declares {} color attachments; a pass draws into one target per attachment",
                self.label,
                color_targets.len(),
                declared.len()
            )));
        }
        // Each target's entry barrier moves its whole image, so two targets on one
        // texture would transition the same levels twice in one barrier batch.
        for (index, target) in color_targets.iter().enumerate() {
            if color_targets[..index].iter().any(|earlier| {
                std::sync::Arc::ptr_eq(
                    earlier.texture.vulkan_inner(),
                    target.texture.vulkan_inner(),
                )
            }) {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': color target {index} names a texture an earlier \
                     color target already draws into; a pass draws into each texture once",
                    self.label
                )));
            }
        }
        let (width, height) = extent;
        let mut resolved = Vec::with_capacity(color_targets.len());
        for (index, (target, format)) in color_targets.iter().zip(declared).enumerate() {
            let site = format!("color target {index}");
            if target.texture.format() != *format {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': {site} is {}, but the pipeline declares a {} color \
                     attachment there",
                    self.label,
                    target.texture.format().wire_name(),
                    format.wire_name()
                )));
            }
            let host_texture = target.texture.vulkan_inner();
            let layer_count = host_texture.shape().drawable_layer_count();
            if target.array_layer >= layer_count {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': {site} names array layer {}, and its texture has \
                     {layer_count} layer(s)",
                    self.label, target.array_layer
                )));
            }
            let level_count = host_texture.mip_level_count();
            if target.mip_level >= level_count {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': {site} names mip level {}, and its texture has \
                     {level_count} level(s)",
                    self.label, target.mip_level
                )));
            }
            let (level_width, level_height) = host_texture.mip_level_extent(target.mip_level);
            if level_width < width || level_height < height {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': {site} is {level_width}x{level_height} at mip level \
                     {}, smaller than the pass's {width}x{height} extent",
                    self.label, target.mip_level
                )));
            }
            self.refuse_a_start_that_discards_the_other_levels(
                target.texture,
                &target.start,
                &site,
            )?;
            resolved.push(ResolvedColorAttachment {
                view: host_texture
                    .image_view_of_layer_and_level(target.array_layer, target.mip_level)?,
                start: target.start,
            });
        }
        Ok(resolved)
    }

    /// The depth attachment a pass of `extent` draws with, checked against the
    /// depth format the pipeline declares before anything is recorded: a
    /// pipeline with a depth format draws only with a depth target of that
    /// format, at least the pass's extent, and one without draws with none.
    /// A depth target is drawn at its level 0.
    pub(super) fn depth_attachment_of(
        &self,
        depth_target: Option<&OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
    ) -> Result<Option<ResolvedDepthAttachment>> {
        use crate::host_rhi::HostTextureExt;
        let declared = self.pipeline_state.attachment_formats.depth;
        let target = match (declared, depth_target) {
            (None, None) => return Ok(None),
            (Some(format), None) => {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': the pipeline declares a {} depth attachment, so \
                     every pass draws with a depth target of that format",
                    self.label,
                    format.wire_name()
                )));
            }
            (None, Some(_)) => {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': the pipeline declares no depth attachment, so a \
                     pass cannot draw with a depth target; build the kernel with one",
                    self.label
                )));
            }
            (Some(format), Some(target)) => {
                if target.texture.format() != format {
                    return Err(Error::GpuError(format!(
                        "Graphics kernel '{}': the depth target is {}, but the pipeline \
                         declares a {} depth attachment",
                        self.label,
                        target.texture.format().wire_name(),
                        format.wire_name()
                    )));
                }
                target
            }
        };
        let (width, height) = extent;
        if target.texture.width() < width || target.texture.height() < height {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': the depth target is {}x{}, smaller than the pass's \
                 {width}x{height} extent",
                self.label,
                target.texture.width(),
                target.texture.height()
            )));
        }
        self.refuse_a_start_that_discards_the_other_levels(
            target.texture,
            &target.start,
            "the depth target",
        )?;
        Ok(Some(ResolvedDepthAttachment {
            view: target.texture.vulkan_inner().image_view_of_level(0)?,
            start: target.start,
        }))
    }

    /// Refuse [`OffscreenAttachmentStart::ClearTo`] on a texture with a mip
    /// chain or a cube's faces: it enters from UNDEFINED, and the entry
    /// barrier covers every level of every face, so the levels and faces the
    /// pass does not draw would be discarded.
    fn refuse_a_start_that_discards_the_other_levels<V>(
        &self,
        texture: &Texture,
        start: &OffscreenAttachmentStart<V>,
        site: &str,
    ) -> Result<()> {
        if !matches!(start, OffscreenAttachmentStart::ClearTo(_)) {
            return Ok(());
        }
        if texture.mip_level_count() > 1 {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': {site} has {} mip levels, and a ClearTo start enters \
                 every level from UNDEFINED, discarding the levels the pass does not draw; \
                 start it with ClearLevelTo, naming the layout its levels are in now",
                self.label,
                texture.mip_level_count()
            )));
        }
        if !texture.shape().is_flat() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': {site} is a cube or a volume, and a ClearTo start enters \
                 every face or slice from UNDEFINED, discarding those the pass does not draw; \
                 start it with ClearLevelTo, naming the layout they are in now",
                self.label
            )));
        }
        Ok(())
    }
}

/// The load op an attachment starting as `start` says is begun with, and the
/// value it clears to where it clears.
pub(super) fn load_op_and_clear_value_of<V: Copy>(
    start: &OffscreenAttachmentStart<V>,
) -> (vk::AttachmentLoadOp, Option<V>) {
    match *start {
        OffscreenAttachmentStart::ClearTo(value)
        | OffscreenAttachmentStart::ClearLevelTo { value, .. } => {
            (vk::AttachmentLoadOp::CLEAR, Some(value))
        }
        OffscreenAttachmentStart::Keep { .. } => (vk::AttachmentLoadOp::LOAD, None),
        OffscreenAttachmentStart::DontCare { .. } => (vk::AttachmentLoadOp::DONT_CARE, None),
    }
}

/// The store op an attachment left as `store` says is ended with.
pub(super) fn store_op_of(store: AttachmentStore) -> vk::AttachmentStoreOp {
    match store {
        AttachmentStore::Stored => vk::AttachmentStoreOp::STORE,
        AttachmentStore::NotStored => vk::AttachmentStoreOp::DONT_CARE,
        AttachmentStore::LeftAsItWas => vk::AttachmentStoreOp::NONE,
    }
}
