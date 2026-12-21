// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one recorder every lowered pass is recorded by.

use super::*;
use std::collections::HashSet;

use super::pass_lowering::{
    LoweredComputePass, LoweredExportsLeftForTheirReaders, LoweredPass, LoweredPassNamed,
    LoweredRasterPass, LoweredTarget, LoweredTargetStart,
    the_layout_a_texture_rests_in_for_its_readers,
};
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::core::context::texture_pools_and_rings::texture_registration::TextureLayoutSettledByThisCopy;

/// What a recording of lowered passes has done so far: the layout it left
/// each image in, which a later pass barriers from and the submission
/// publishes, and the images it wrote, through an attachment, a storage
/// binding or a copy, which a later pass reads only behind a barrier and a
/// later copy may read.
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
    /// The images and buffers compute passes have touched since the last pass
    /// of another kind: the one writer a compute pass's barrier on them names,
    /// compute to compute, rather than every earlier stage and write.
    images_compute_passes_touched_last: HashSet<vulkanalia::vk::Image>,
    buffers_compute_passes_touched_last: HashSet<vulkanalia::vk::Buffer>,
    /// The layout the recording found each image in before any pass of it
    /// moved it, read from the image's registration as it found it then: a
    /// recording made outside the lock its list submits under is still good
    /// at its submit only while each image is still in the layout found.
    pub(super) found_before_the_recording:
        HashMap<vulkanalia::vk::Image, LayoutFoundBeforeTheRecording>,
}

/// How a recording reads the layout an image is in before it moves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HowALayoutIsReadBeforeTheRecording {
    /// The layout its registration last recorded.
    AsRegistered,
    /// The layout a reader barriers from, which on macOS names an IOSurface
    /// never yet transitioned `GENERAL`, the layout its memory holds.
    AsAReaderBarriersFrom,
}

impl HowALayoutIsReadBeforeTheRecording {
    /// `registration`'s layout, read this way.
    pub(super) fn read(self, registration: &TextureRegistration) -> VulkanLayout {
        match self {
            Self::AsRegistered => registration.current_layout(),
            Self::AsAReaderBarriersFrom => registration.layout_a_reader_barriers_from(),
        }
    }
}

/// The layout a recording found one image in before it moved it, the
/// registration it read it from, and how it read it.
pub(super) struct LayoutFoundBeforeTheRecording {
    pub(super) registration: TextureRegistration,
    pub(super) read: HowALayoutIsReadBeforeTheRecording,
    pub(super) layout: VulkanLayout,
}

/// The layout `image`, `registration`'s, was found in before the recording,
/// as read `read`, noted in `found_before_the_recording` the first time it is
/// asked for.
fn note_the_layout_found_before_the_recording_of(
    found_before_the_recording: &mut HashMap<vulkanalia::vk::Image, LayoutFoundBeforeTheRecording>,
    image: vulkanalia::vk::Image,
    registration: &TextureRegistration,
    read: HowALayoutIsReadBeforeTheRecording,
) -> VulkanLayout {
    found_before_the_recording
        .entry(image)
        .or_insert_with(|| LayoutFoundBeforeTheRecording {
            registration: registration.clone(),
            read,
            layout: read.read(registration),
        })
        .layout
}

impl PassRecorder {
    /// Record `passes` in order into `recorder`, each raster and compute pass
    /// through the slot of its kernel's descriptor ring at its index in
    /// `slots`, with a GPU timestamp mark after every pass timed on its own,
    /// so each such pass's GPU time is its own and a clear's is counted in
    /// the pass after it. A refusal names the pass it came from.
    pub(super) fn record(
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
    ) -> Result<Self> {
        Self::default().record_the_passes(recorder, passes, slots)
    }

    /// Record `passes` as [`Self::record`] does, each image found first in
    /// the layout `layouts_the_lists_before_it_leave` names for it, where it
    /// names one: the lists submitted ahead of this one in the same queue
    /// submission leave it there.
    pub(super) fn record_after_the_lists_before_it(
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
        layouts_the_lists_before_it_leave: &HashMap<vulkanalia::vk::Image, VulkanLayout>,
    ) -> Result<Self> {
        Self {
            layout_each_image_landed_in: layouts_the_lists_before_it_leave.clone(),
            ..Self::default()
        }
        .record_the_passes(recorder, passes, slots)
    }

    /// Whether every image the recording found before it moved it is in that
    /// layout still: where `layouts_the_lists_before_it_leave` names one,
    /// that the lists submitted ahead of it leave it in, else as its
    /// registration reads now.
    pub(super) fn found_each_image_as_it_is_now(
        &self,
        layouts_the_lists_before_it_leave: &HashMap<vulkanalia::vk::Image, VulkanLayout>,
    ) -> bool {
        self.found_before_the_recording
            .iter()
            .all(|(image, found)| {
                let layout_now = layouts_the_lists_before_it_leave
                    .get(image)
                    .copied()
                    .unwrap_or_else(|| found.read.read(&found.registration));
                layout_now == found.layout
            })
    }

    fn record_the_passes(
        mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
    ) -> Result<Self> {
        let recorded = &mut self;
        for (named, slot) in passes.iter().zip(slots) {
            let in_this_pass = |refusal| named.refusal_in_this_pass(refusal);
            match (&named.pass, slot) {
                (LoweredPass::Copy(copy), _) => {
                    recorded.forget_what_compute_passes_touched_last();
                    recorded
                        .record_one_copy(recorder, copy)
                        .map_err(in_this_pass)?;
                }
                (LoweredPass::MipChainFill(fill), _) => {
                    recorded.forget_what_compute_passes_touched_last();
                    recorded
                        .record_one_mip_chain_fill(recorder, fill)
                        .map_err(in_this_pass)?;
                }
                (LoweredPass::Clear(clear), _) => {
                    recorded.forget_what_compute_passes_touched_last();
                    recorded
                        .record_one_clear(recorder, clear)
                        .map_err(in_this_pass)?;
                }
                (LoweredPass::ExportsLeftForTheirReaders(exports), _) => {
                    recorded.forget_what_compute_passes_touched_last();
                    recorded
                        .record_the_exports_left_for_their_readers(recorder, exports)
                        .map_err(in_this_pass)?;
                }
                (LoweredPass::Compute(compute), Some(set)) => recorded
                    .record_one_compute_pass(recorder, compute, *set)
                    .map_err(in_this_pass)?,
                (LoweredPass::Raster(raster), Some(slot)) => {
                    recorded.forget_what_compute_passes_touched_last();
                    recorded
                        .record_one_raster_pass(recorder, raster, *slot)
                        .map_err(in_this_pass)?;
                }
                (LoweredPass::Raster(_) | LoweredPass::Compute(_), None) => {
                    return Err(in_this_pass(Error::GpuError(
                        "the pass was given no slot of its kernel's descriptor ring".into(),
                    )));
                }
            }
            if named.pass.is_timed_on_its_own() {
                recorder.record_a_gpu_timestamp_mark();
            }
        }
        Ok(self)
    }

    /// The layout `registration`'s image is in so far: where the recording
    /// left it, else as read before the recording, noted as found then.
    fn layout_so_far(
        &mut self,
        registration: &TextureRegistration,
        read: HowALayoutIsReadBeforeTheRecording,
    ) -> Option<(vulkanalia::vk::Image, VulkanLayout)> {
        let image = registration.texture().vulkan_inner().image()?;
        let found_before_the_recording = &mut self.found_before_the_recording;
        let layout = *self
            .layout_each_image_landed_in
            .entry(image)
            .or_insert_with(|| {
                note_the_layout_found_before_the_recording_of(
                    found_before_the_recording,
                    image,
                    registration,
                    read,
                )
            });
        Some((image, layout))
    }

    /// Note the layout `registration`'s image is in before the recording, as
    /// read `read`, where no pass of the recording has moved it yet: what a
    /// copy, which reads it itself, finds it in.
    fn note_the_layout_found_before_the_recording(
        &mut self,
        registration: &TextureRegistration,
        read: HowALayoutIsReadBeforeTheRecording,
    ) {
        let Some(image) = registration.texture().vulkan_inner().image() else {
            return;
        };
        if self.layout_each_image_landed_in.contains_key(&image) {
            return;
        }
        note_the_layout_found_before_the_recording_of(
            &mut self.found_before_the_recording,
            image,
            registration,
            read,
        );
    }

    /// Forget which images and buffers compute passes touched last, as a pass
    /// of another kind is recorded: a compute pass after it barriers from
    /// every earlier stage and write again.
    fn forget_what_compute_passes_touched_last(&mut self) {
        self.images_compute_passes_touched_last.clear();
        self.buffers_compute_passes_touched_last.clear();
    }

    /// Record `compute`'s binding barriers and its dispatch through its
    /// kernel's batch descriptor set `set`.
    ///
    /// Each binding is barriered into the layout its descriptor requires,
    /// recorded even when the layout already matches: the barrier carries the
    /// previous pass's stores to this pass's reads. A resource a compute pass
    /// touched since the last pass of another kind barriers compute to
    /// compute; any other barriers from every earlier stage and write, which
    /// are not the recording's to know.
    fn record_one_compute_pass(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        compute: &LoweredComputePass,
        set: u32,
    ) -> Result<()> {
        use crate::vulkan::rhi::{VulkanAccess, VulkanBufferLike as _, VulkanStage};
        let source_of = |touched_last_by_a_compute_pass: bool| {
            if touched_last_by_a_compute_pass {
                (VulkanStage::COMPUTE_SHADER, VulkanAccess::SHADER_WRITE)
            } else {
                (VulkanStage::ALL_COMMANDS, VulkanAccess::MEMORY_WRITE)
            }
        };
        for bound in &compute.bindings {
            let resource = &bound.dispatch_binding.surface_bound_resource;
            if let Some(buffer) = resource.storage_buffer() {
                let (from_stage, from_access) = source_of(
                    !self
                        .buffers_compute_passes_touched_last
                        .insert(buffer.vk_buffer()),
                );
                recorder.record_buffer_barrier(
                    buffer,
                    from_stage,
                    VulkanStage::COMPUTE_SHADER,
                    from_access,
                    VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
                )?;
                continue;
            }
            let Some((registration, required_layout)) = resource.texture_and_required_layout()
            else {
                continue;
            };
            let (image, layout_so_far) = self
                .layout_so_far(
                    registration,
                    HowALayoutIsReadBeforeTheRecording::AsRegistered,
                )
                .ok_or_else(|| {
                    Error::GpuError(format!(
                        "binding {} names a texture with no image, which a descriptor cannot be \
                         written from",
                        bound.dispatch_binding.binding
                    ))
                })?;
            let (from_stage, from_access) =
                source_of(!self.images_compute_passes_touched_last.insert(image));
            recorder.record_image_barrier(
                registration.texture(),
                layout_so_far,
                required_layout,
                from_stage,
                VulkanStage::COMPUTE_SHADER,
                from_access,
                VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
            )?;
            self.layout_each_image_landed_in
                .insert(image, required_layout);
            if bound.written {
                self.images_written.insert(image);
            }
        }

        let mut staged = compute.kernel.begin_dispatch();
        for bound in &compute.bindings {
            bound.dispatch_binding.stage_into(&mut staged)?;
        }
        // A kernel that declares push constants must be given them even when
        // the payload is empty, so the size mismatch is refused rather than
        // the dispatch running without them.
        if compute.kernel.push_constant_size() > 0 || !compute.push_constants.is_empty() {
            staged.set_push_constants(&compute.push_constants)?;
        }
        let [group_count_x, group_count_y, group_count_z] = compute.group_count;
        recorder.record_staged_dispatch(
            staged,
            set as usize,
            group_count_x,
            group_count_y,
            group_count_z,
        )
    }

    /// Record `fill`: every level of its texture below level 0 filled from
    /// level 0, each a linear-filtered blit of the one before, found where
    /// the recording has left its image so far. Refused for a texture nothing
    /// has written, before the recording or by a pass recorded ahead of it,
    /// whose level 0 holds nothing to fill the chain from. Every level rests in
    /// `SHADER_READ_ONLY_OPTIMAL` after the fill, ready for a kernel to
    /// sample, or in `GENERAL` when the texture cannot be sampled.
    fn record_one_mip_chain_fill(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        fill: &super::pass_lowering::LoweredMipChainFill,
    ) -> Result<()> {
        let texture = fill.registration.texture();
        let (image, layout_now) = self
            .layout_so_far(
                &fill.registration,
                HowALayoutIsReadBeforeTheRecording::AsRegistered,
            )
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "surface {} names a texture with no image, which has no chain to fill",
                    fill.surface_id
                ))
            })?;
        if layout_now == VulkanLayout::UNDEFINED {
            return Err(Error::GpuError(format!(
                "surface {} has never been written, so its level 0 holds nothing to fill the \
                 chain from",
                fill.surface_id
            )));
        }
        let layout_at_rest = the_layout_a_texture_rests_in_for_its_readers(texture);
        recorder.record_mip_chain_from_its_first_level(texture, layout_now, layout_at_rest)?;
        self.layout_each_image_landed_in
            .insert(image, layout_at_rest);
        self.images_written.insert(image);
        Ok(())
    }

    /// Record the barrier leaving each of `exports` in the layout its readers
    /// read it in, from wherever the passes before it left its image: every
    /// earlier stage's writes are made visible to every later stage, so a
    /// reader finding the layout it reads in records no barrier of its own.
    fn record_the_exports_left_for_their_readers(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        exports: &LoweredExportsLeftForTheirReaders,
    ) -> Result<()> {
        use crate::vulkan::rhi::{VulkanAccess, VulkanStage};
        for registration in &exports.registrations {
            let texture = registration.texture();
            let Some((image, layout_so_far)) = self.layout_so_far(
                registration,
                HowALayoutIsReadBeforeTheRecording::AsRegistered,
            ) else {
                continue;
            };
            let layout_for_its_readers = the_layout_a_texture_rests_in_for_its_readers(texture);
            recorder.record_image_barrier(
                texture,
                layout_so_far,
                layout_for_its_readers,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_COMMANDS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
            )?;
            self.layout_each_image_landed_in
                .insert(image, layout_for_its_readers);
        }
        Ok(())
    }

    /// Record `clear`: every level and layer of its texture cleared to its
    /// value from wherever the recording has left its image so far, the
    /// image then written and resting in `TRANSFER_DST_OPTIMAL`, which a
    /// later pass barriers from.
    fn record_one_clear(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        clear: &super::pass_lowering::LoweredClear,
    ) -> Result<()> {
        let (image, layout_now) = self
            .layout_so_far(
                &clear.registration,
                HowALayoutIsReadBeforeTheRecording::AsRegistered,
            )
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "surface {} names a texture with no image, which has nothing to clear",
                    clear.surface_id
                ))
            })?;
        let layout_after = recorder.record_clear_of_a_whole_texture(
            clear.registration.texture(),
            layout_now,
            clear.value,
        )?;
        self.layout_each_image_landed_in.insert(image, layout_after);
        self.images_written.insert(image);
        Ok(())
    }

    /// Record `copy`, each texture found where the recording has left its
    /// image so far, its source refused unless written before the recording or
    /// by a pass recorded ahead of it.
    fn record_one_copy(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        copy: &ResolvedSurfaceCopy,
    ) -> Result<()> {
        if let Some((_, source)) = copy.source_texture() {
            self.note_the_layout_found_before_the_recording(
                source,
                HowALayoutIsReadBeforeTheRecording::AsAReaderBarriersFrom,
            );
        }
        if let Some((_, destination)) = copy.destination_texture() {
            self.note_the_layout_found_before_the_recording(
                destination,
                HowALayoutIsReadBeforeTheRecording::AsRegistered,
            );
        }
        let layouts = &self.layout_each_image_landed_in;
        let written = &self.images_written;
        let settled = copy.record_in_a_pass_list(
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
        for bound in &raster.bound_storage_buffers {
            recorder.record_buffer_barrier(
                &bound.buffer,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_GRAPHICS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
            )?;
        }
        let mut images_barriered_for_this_pass = Vec::new();
        for bound in &raster.bound_textures {
            let (image, layout_so_far) = self
                .layout_so_far(
                    &bound.registration,
                    HowALayoutIsReadBeforeTheRecording::AsRegistered,
                )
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
            // image's earlier readers. So is one an earlier pass of the
            // recording wrote: the barrier orders that write before this
            // pass's reads.
            let written_by_this_pass = raster.bound_textures.iter().any(|other| {
                other.written && other.registration.texture().vulkan_inner().image() == Some(image)
            });
            if layout_so_far == bound.required_layout
                && !written_by_this_pass
                && !self.images_written.contains(&image)
            {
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
        // binding, compute or raster, reaches the vertex fetch only behind a
        // barrier of its own, the first raster pass's included.
        for buffer in &raster.geometry_buffers {
            recorder.record_buffer_barrier(
                buffer,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::VERTEX_INPUT,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::VERTEX_ATTRIBUTE_READ | VulkanAccess::INDEX_READ,
            )?;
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
        for bound in raster.bound_textures.iter().filter(|bound| bound.written) {
            if let Some(image) = bound.registration.texture().vulkan_inner().image() {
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
        let read_at_the_start = if has_images_the_draw_leaves_alone {
            HowALayoutIsReadBeforeTheRecording::AsRegistered
        } else {
            HowALayoutIsReadBeforeTheRecording::AsAReaderBarriersFrom
        };
        let layout_now = match self.layout_so_far(&target.registration, read_at_the_start) {
            Some((_, layout)) => layout,
            None => read_at_the_start.read(&target.registration),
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
