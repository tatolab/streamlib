// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{
    DrawCall, DrawIndexedCall, GraphicsBindingKind, GraphicsDynamicState, ScissorRect,
    VertexInputState, Viewport,
};
use crate::core::{Error, Result};

use super::{
    BindingResource, OffscreenAttachmentStart, OffscreenColorTarget, OffscreenDepthTarget,
    OffscreenDraw, OffscreenScaffold, PendingState, VulkanGraphicsKernelInner,
};

use super::pipeline_creation::{allocate_command_buffer, create_command_pool};

impl VulkanGraphicsKernelInner {
    /// Render into one or more offscreen color attachments, and the depth
    /// attachment the pipeline declares, using slot 0 of the descriptor ring.
    /// Owns its own command buffer and fence; submits, waits, and returns.
    /// Convenience for unit tests and one-shot renderers; a caller drawing
    /// several passes records each with [`Self::record_offscreen_pass`] into
    /// one command buffer instead, and waits once.
    pub(crate) fn offscreen_render(
        &self,
        frame_index: u32,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        let scaffold_handles = self.offscreen_scaffold()?;
        let (command_buffer, fence) = (scaffold_handles.command_buffer, scaffold_handles.fence);

        unsafe {
            self.device
                .wait_for_fences(&[fence], true, u64::MAX)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Graphics kernel '{}': wait_for_fences failed: {e}",
                        self.label
                    ))
                })?;

            self.device
                .reset_command_buffer(command_buffer, vk::CommandBufferResetFlags::empty())
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Graphics kernel '{}': reset_command_buffer failed: {e}",
                        self.label
                    ))
                })?;

            let begin_info = vk::CommandBufferBeginInfo::builder()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)
                .build();
            self.device
                .begin_command_buffer(command_buffer, &begin_info)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Graphics kernel '{}': begin_command_buffer failed: {e}",
                        self.label
                    ))
                })?;
        }

        self.record_offscreen_pass(
            command_buffer,
            frame_index,
            color_targets,
            depth_target,
            extent,
            draw,
        )?;

        unsafe {
            self.device
                .end_command_buffer(command_buffer)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Graphics kernel '{}': end_command_buffer failed: {e}",
                        self.label
                    ))
                })?;

            let cmd_info = vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build();
            let cmd_infos = [cmd_info];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&cmd_infos)
                .build();
            // Unsignalled only now, so a pass refused while it was being
            // recorded leaves the fence signalled for the next one to pass.
            self.device.reset_fences(&[fence]).map_err(|e| {
                Error::GpuError(format!(
                    "Graphics kernel '{}': reset_fences failed: {e}",
                    self.label
                ))
            })?;
            self.vulkan_device
                .submit_to_queue(self.queue, &[submit], fence)?;

            self.device
                .wait_for_fences(&[fence], true, u64::MAX)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Graphics kernel '{}': post-submit wait failed: {e}",
                        self.label
                    ))
                })?;
        }
        Ok(())
    }

    /// Record one offscreen pass into `command_buffer`, which the caller has
    /// begun and submits: each attachment's entry barrier, the rendering scope,
    /// and the bind and draw through slot `frame_index` of the descriptor ring.
    ///
    /// Each attachment enters behind a barrier on every prior stage and
    /// write, so a pass recorded after another in the same command buffer
    /// starts once the earlier one is done with its targets. A cleared
    /// attachment enters from UNDEFINED, discarding what it held; a kept one
    /// enters from the layout its start names, and the pass draws over its
    /// pixels. The targets are left in `COLOR_ATTACHMENT_OPTIMAL` and
    /// `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`, which the caller tracks.
    ///
    /// The targets and the staged state are checked before anything is
    /// recorded, so a refused pass leaves the command buffer as it found it:
    /// one colour target per colour format the pipeline declares, each of
    /// that format, and the depth target [`Self::depth_attachment_of`] takes.
    pub(crate) fn record_offscreen_pass(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        self.check_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let (width, height) = extent;
        let viewport = Viewport::full(width, height);
        let scissor = ScissorRect::full(width, height);
        let offscreen_draw = match draw {
            OffscreenDraw::Draw(d) => DrawKind::Draw(DrawCall {
                viewport: d.viewport.or(Some(viewport)),
                scissor: d.scissor.or(Some(scissor)),
                ..d
            }),
            OffscreenDraw::DrawIndexed(d) => DrawKind::DrawIndexed(DrawIndexedCall {
                viewport: d.viewport.or(Some(viewport)),
                scissor: d.scissor.or(Some(scissor)),
                ..d
            }),
        };
        let pending = self.take_the_pending_state_checked_for(frame_index, &offscreen_draw)?;

        use crate::host_rhi::HostTextureExt;
        let mut color_images = Vec::with_capacity(color_targets.len());
        for target in color_targets {
            color_images.push(target.texture.vulkan_inner().image().ok_or_else(|| {
                Error::GpuError(format!(
                    "Graphics kernel '{}': offscreen color target has no VkImage",
                    self.label
                ))
            })?);
        }

        unsafe {
            // An earlier submission on this queue can still be touching a
            // target — a pool slot can be handed back while a reader's submit
            // is still in flight — so the transition waits on every prior
            // stage and write.
            let mut barriers: Vec<vk::ImageMemoryBarrier2> =
                Vec::with_capacity(color_targets.len() + 1);
            for (image, target) in color_images.iter().zip(color_targets) {
                // A kept target's pixels are loaded, which is a read the
                // barrier must make the earlier writes visible to.
                let dst_access = match target.start {
                    OffscreenAttachmentStart::ClearTo(_) => {
                        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                    }
                    OffscreenAttachmentStart::Keep { .. } => {
                        vk::AccessFlags2::COLOR_ATTACHMENT_READ
                            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                    }
                };
                barriers.push(attachment_entry_barrier(
                    *image,
                    layout_the_attachment_enters_from(&target.start),
                    vk::ImageAspectFlags::COLOR,
                    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                    dst_access,
                    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                ));
            }
            if let Some(depth) = &depth_attachment {
                barriers.push(attachment_entry_barrier(
                    depth.image,
                    layout_the_attachment_enters_from(&depth.start),
                    vk::ImageAspectFlags::DEPTH,
                    vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS
                        | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                    vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ
                        | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE,
                    vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                ));
            }
            let dep = vk::DependencyInfo::builder()
                .image_memory_barriers(&barriers)
                .build();
            self.device.cmd_pipeline_barrier2(command_buffer, &dep);

            // Build dynamic-rendering color attachments.
            let color_attachments: Vec<vk::RenderingAttachmentInfo> = color_targets
                .iter()
                .map(|t| {
                    let view = t
                        .texture
                        .vulkan_inner()
                        .image_view()
                        .unwrap_or(vk::ImageView::null());
                    let mut attachment = vk::RenderingAttachmentInfo::builder()
                        .image_view(view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .store_op(vk::AttachmentStoreOp::STORE);
                    attachment = match t.start {
                        OffscreenAttachmentStart::ClearTo(c) => attachment
                            .load_op(vk::AttachmentLoadOp::CLEAR)
                            .clear_value(vk::ClearValue {
                                color: vk::ClearColorValue { float32: c },
                            }),
                        OffscreenAttachmentStart::Keep { .. } => {
                            attachment.load_op(vk::AttachmentLoadOp::LOAD)
                        }
                    };
                    attachment.build()
                })
                .collect();
            let depth_rendering_attachment = depth_attachment.as_ref().map(|depth| {
                let attachment = vk::RenderingAttachmentInfo::builder()
                    .image_view(depth.view)
                    .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .store_op(vk::AttachmentStoreOp::STORE);
                match depth.start {
                    OffscreenAttachmentStart::ClearTo(clear_depth) => attachment
                        .load_op(vk::AttachmentLoadOp::CLEAR)
                        .clear_value(vk::ClearValue {
                            depth_stencil: vk::ClearDepthStencilValue {
                                depth: clear_depth,
                                stencil: 0,
                            },
                        }),
                    OffscreenAttachmentStart::Keep { .. } => {
                        attachment.load_op(vk::AttachmentLoadOp::LOAD)
                    }
                }
                .build()
            });
            let rendering_info = vk::RenderingInfo::builder()
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D { width, height },
                })
                .layer_count(1)
                .color_attachments(&color_attachments);
            let rendering_info = match &depth_rendering_attachment {
                Some(depth) => rendering_info.depth_attachment(depth),
                None => rendering_info,
            }
            .build();
            self.device
                .cmd_begin_rendering(command_buffer, &rendering_info);
        }

        self.record_bind_and_draw_into_the_command_buffer(
            command_buffer,
            frame_index,
            &pending,
            offscreen_draw,
        );

        unsafe {
            self.device.cmd_end_rendering(command_buffer);
        }
        Ok(())
    }

    /// The depth attachment a pass of `extent` draws with, checked against the
    /// depth format the pipeline declares before anything is recorded: a
    /// pipeline with a depth format draws only with a depth target of that
    /// format, at least the pass's extent, and one without draws with none.
    fn depth_attachment_of(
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
        let image = target.texture.vulkan_inner().image().ok_or_else(|| {
            Error::GpuError(format!(
                "Graphics kernel '{}': the depth target has no VkImage",
                self.label
            ))
        })?;
        Ok(Some(ResolvedDepthAttachment {
            image,
            view: target.texture.vulkan_inner().image_view()?,
            start: target.start,
        }))
    }

    /// Refuse colour targets the pipeline cannot draw into: one per colour
    /// format it declares, in order, each of that format and at least the
    /// pass's extent. A fragment stage writes its outputs by position, so a
    /// target out of place would take another output's values.
    fn check_the_color_targets(
        &self,
        color_targets: &[OffscreenColorTarget<'_>],
        extent: (u32, u32),
    ) -> Result<()> {
        let declared = &self.pipeline_state.attachment_formats.color;
        if color_targets.len() != declared.len() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': the pass names {} colour targets, and the pipeline \
                 declares {} colour attachments; a pass draws into one target per attachment",
                self.label,
                color_targets.len(),
                declared.len()
            )));
        }
        let (width, height) = extent;
        for (index, (target, format)) in color_targets.iter().zip(declared).enumerate() {
            if target.texture.format() != *format {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': colour target {index} is {}, but the pipeline \
                     declares a {} colour attachment there",
                    self.label,
                    target.texture.format().wire_name(),
                    format.wire_name()
                )));
            }
            if target.texture.width() < width || target.texture.height() < height {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': colour target {index} is {}x{}, smaller than the \
                     pass's {width}x{height} extent",
                    self.label,
                    target.texture.width(),
                    target.texture.height()
                )));
            }
        }
        Ok(())
    }

    /// Take what was staged on slot `frame_index` for this draw, refused
    /// when any of it is missing. Drained up front, so nothing staged for a
    /// refused draw leaks into the next one; the descriptor writes are flushed
    /// here too, so recording itself cannot fail.
    fn take_the_pending_state_checked_for(
        &self,
        frame_index: u32,
        draw: &DrawKind,
    ) -> Result<PendingState> {
        if frame_index >= self.descriptor_sets_in_flight {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': frame_index {frame_index} out of range (ring depth {})",
                self.label, self.descriptor_sets_in_flight
            )));
        }
        // Drain pending state for this slot up-front to avoid leaks across
        // back-to-back records.
        let pending = {
            let mut guard = self.pending.lock();
            let slot = &mut guard[frame_index as usize];
            PendingState {
                bindings: std::mem::take(&mut slot.bindings),
                push_constants: std::mem::take(&mut slot.push_constants),
                vertex_buffers: std::mem::take(&mut slot.vertex_buffers),
                index_buffer: slot.index_buffer.take(),
            }
        };

        for spec in &self.bindings {
            if !pending.bindings.contains_key(&spec.binding) {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': binding {} ({:?}) not set before draw",
                    self.label, spec.binding, spec.kind
                )));
            }
        }
        if self.push_constant_size > 0 && pending.push_constants.is_empty() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': push constants not set before draw",
                self.label
            )));
        }
        if let VertexInputState::Buffers { bindings, .. } = &self.pipeline_state.vertex_input {
            for vb in bindings {
                if !pending.vertex_buffers.contains_key(&vb.binding) {
                    return Err(Error::GpuError(format!(
                        "Graphics kernel '{}': vertex buffer at binding {} not set before draw",
                        self.label, vb.binding
                    )));
                }
            }
        }
        if matches!(draw, DrawKind::DrawIndexed(_)) && pending.index_buffer.is_none() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': indexed draw requested but no index buffer set",
                self.label
            )));
        }

        if self.pipeline_state.dynamic_state == GraphicsDynamicState::ViewportScissor {
            let (viewport, scissor) = match draw {
                DrawKind::Draw(d) => (d.viewport, d.scissor),
                DrawKind::DrawIndexed(d) => (d.viewport, d.scissor),
            };
            if viewport.is_none() {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': pipeline has dynamic viewport but DrawCall has none",
                    self.label
                )));
            }
            if scissor.is_none() {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': pipeline has dynamic scissor but DrawCall has none",
                    self.label
                )));
            }
        }

        self.flush_descriptor_writes(frame_index, &pending)?;
        Ok(pending)
    }

    /// Record the bind and draw of a draw whose staged state
    /// [`Self::take_the_pending_state_checked_for`] has taken and checked.
    fn record_bind_and_draw_into_the_command_buffer(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        pending: &PendingState,
        draw: DrawKind,
    ) {
        let descriptor_set = self.descriptor_sets[frame_index as usize];

        unsafe {
            self.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline,
            );

            if self.pipeline_state.dynamic_state == GraphicsDynamicState::ViewportScissor {
                let (viewport, scissor) = match &draw {
                    DrawKind::Draw(d) => (d.viewport, d.scissor),
                    DrawKind::DrawIndexed(d) => (d.viewport, d.scissor),
                };
                let (Some(viewport), Some(scissor)) = (viewport, scissor) else {
                    unreachable!("checked when the pending state was taken")
                };
                self.device.cmd_set_viewport(
                    command_buffer,
                    0,
                    &[vk::Viewport {
                        x: viewport.x,
                        y: viewport.y,
                        width: viewport.width,
                        height: viewport.height,
                        min_depth: viewport.min_depth,
                        max_depth: viewport.max_depth,
                    }],
                );
                self.device.cmd_set_scissor(
                    command_buffer,
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D {
                            x: scissor.x,
                            y: scissor.y,
                        },
                        extent: vk::Extent2D {
                            width: scissor.width,
                            height: scissor.height,
                        },
                    }],
                );
            }

            self.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );

            if self.push_constant_size > 0 {
                self.device.cmd_push_constants(
                    command_buffer,
                    self.pipeline_layout,
                    self.push_constant_stages,
                    0,
                    &pending.push_constants,
                );
            }

            // Vertex buffers — bind in declared order.
            if let VertexInputState::Buffers { bindings, .. } = &self.pipeline_state.vertex_input {
                let mut sorted: Vec<u32> = bindings.iter().map(|b| b.binding).collect();
                sorted.sort_unstable();
                if let (Some(&first), Some(&last)) = (sorted.first(), sorted.last()) {
                    let count = (last - first + 1) as usize;
                    if sorted == (first..=last).collect::<Vec<_>>() {
                        // Contiguous range — single bind call.
                        let buffers: Vec<vk::Buffer> = sorted
                            .iter()
                            .map(|b| pending.vertex_buffers.get(b).expect("checked").buffer)
                            .collect();
                        let offsets: Vec<vk::DeviceSize> = sorted
                            .iter()
                            .map(|b| pending.vertex_buffers.get(b).expect("checked").offset)
                            .collect();
                        self.device.cmd_bind_vertex_buffers(
                            command_buffer,
                            first,
                            &buffers,
                            &offsets,
                        );
                        let _ = count;
                    } else {
                        // Non-contiguous — bind each individually.
                        for &b in &sorted {
                            let bb = pending.vertex_buffers.get(&b).expect("checked");
                            self.device.cmd_bind_vertex_buffers(
                                command_buffer,
                                b,
                                &[bb.buffer],
                                &[bb.offset],
                            );
                        }
                    }
                }
            }

            // Index buffer — only bound when an indexed draw is recorded.
            if let DrawKind::DrawIndexed(_) = &draw {
                let ib = pending
                    .index_buffer
                    .expect("checked when the pending state was taken");
                self.device.cmd_bind_index_buffer(
                    command_buffer,
                    ib.buffer,
                    ib.offset,
                    ib.index_type,
                );
            }

            match draw {
                DrawKind::Draw(d) => {
                    self.device.cmd_draw(
                        command_buffer,
                        d.vertex_count,
                        d.instance_count,
                        d.first_vertex,
                        d.first_instance,
                    );
                }
                DrawKind::DrawIndexed(d) => {
                    self.device.cmd_draw_indexed(
                        command_buffer,
                        d.index_count,
                        d.instance_count,
                        d.first_index,
                        d.vertex_offset,
                        d.first_instance,
                    );
                }
            }
        }
    }

    fn offscreen_scaffold(&self) -> Result<OffscreenScaffoldHandles> {
        let mut guard = self.offscreen.lock();
        if let Some(s) = guard.as_ref() {
            return Ok(OffscreenScaffoldHandles {
                command_buffer: s.command_buffer,
                fence: s.fence,
            });
        }
        let command_pool = create_command_pool(&self.device, self.queue_family_index)?;
        let command_buffer = match allocate_command_buffer(&self.device, command_pool) {
            Ok(b) => b,
            Err(e) => {
                unsafe { self.device.destroy_command_pool(command_pool, None) };
                return Err(e);
            }
        };
        let fence_info = vk::FenceCreateInfo::builder()
            .flags(vk::FenceCreateFlags::SIGNALED)
            .build();
        let fence = match unsafe { self.device.create_fence(&fence_info, None) } {
            Ok(f) => f,
            Err(e) => {
                unsafe { self.device.destroy_command_pool(command_pool, None) };
                return Err(Error::GpuError(format!(
                    "Failed to create offscreen fence: {e}"
                )));
            }
        };
        *guard = Some(OffscreenScaffold {
            command_pool,
            command_buffer,
            fence,
        });
        Ok(OffscreenScaffoldHandles {
            command_buffer,
            fence,
        })
    }

    fn flush_descriptor_writes(&self, frame_index: u32, pending: &PendingState) -> Result<()> {
        let descriptor_set = self.descriptor_sets[frame_index as usize];

        let mut buffer_infos: Vec<vk::DescriptorBufferInfo> =
            Vec::with_capacity(self.bindings.len());
        let mut image_infos: Vec<vk::DescriptorImageInfo> = Vec::with_capacity(self.bindings.len());

        struct Slot {
            binding: u32,
            ty: vk::DescriptorType,
            buffer_idx: Option<usize>,
            image_idx: Option<usize>,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(self.bindings.len());

        for spec in &self.bindings {
            let res = pending.bindings.get(&spec.binding).expect("checked above");
            match (spec.kind, res) {
                (GraphicsBindingKind::StorageBuffer, BindingResource::Buffer { buffer, size }) => {
                    let idx = buffer_infos.len();
                    buffer_infos.push(
                        vk::DescriptorBufferInfo::builder()
                            .buffer(*buffer)
                            .offset(0)
                            .range(*size)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        buffer_idx: Some(idx),
                        image_idx: None,
                    });
                }
                (GraphicsBindingKind::UniformBuffer, BindingResource::Buffer { buffer, size }) => {
                    let idx = buffer_infos.len();
                    buffer_infos.push(
                        vk::DescriptorBufferInfo::builder()
                            .buffer(*buffer)
                            .offset(0)
                            .range(*size)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::UNIFORM_BUFFER,
                        buffer_idx: Some(idx),
                        image_idx: None,
                    });
                }
                (
                    GraphicsBindingKind::SampledTexture,
                    BindingResource::SampledImage { view, sampler },
                ) => {
                    let idx = image_infos.len();
                    image_infos.push(
                        vk::DescriptorImageInfo::builder()
                            .sampler(*sampler)
                            .image_view(*view)
                            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                        buffer_idx: None,
                        image_idx: Some(idx),
                    });
                }
                (GraphicsBindingKind::StorageImage, BindingResource::StorageImage { view }) => {
                    let idx = image_infos.len();
                    image_infos.push(
                        vk::DescriptorImageInfo::builder()
                            .image_view(*view)
                            .image_layout(vk::ImageLayout::GENERAL)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::STORAGE_IMAGE,
                        buffer_idx: None,
                        image_idx: Some(idx),
                    });
                }
                _ => {
                    return Err(Error::GpuError(format!(
                        "Graphics kernel '{}': binding {} kind/resource mismatch (declared {:?})",
                        self.label, spec.binding, spec.kind
                    )));
                }
            }
        }

        let mut writes: Vec<vk::WriteDescriptorSet> = Vec::with_capacity(slots.len());
        for slot in &slots {
            let mut write = vk::WriteDescriptorSet::builder()
                .dst_set(descriptor_set)
                .dst_binding(slot.binding)
                .descriptor_type(slot.ty);
            if let Some(i) = slot.buffer_idx {
                write = write.buffer_info(std::slice::from_ref(&buffer_infos[i]));
            }
            if let Some(i) = slot.image_idx {
                write = write.image_info(std::slice::from_ref(&image_infos[i]));
            }
            writes.push(write.build());
        }

        unsafe {
            self.device
                .update_descriptor_sets(&writes, &[] as &[vk::CopyDescriptorSet]);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct OffscreenScaffoldHandles {
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
}

#[derive(Clone, Copy)]
enum DrawKind {
    Draw(DrawCall),
    DrawIndexed(DrawIndexedCall),
}

/// The layout an attachment's entry barrier leaves: UNDEFINED for one the
/// pass clears, which discards what it held, and the layout it is in for one
/// the pass keeps.
fn layout_the_attachment_enters_from<V>(start: &OffscreenAttachmentStart<V>) -> vk::ImageLayout {
    match start {
        OffscreenAttachmentStart::ClearTo(_) => vk::ImageLayout::UNDEFINED,
        OffscreenAttachmentStart::Keep { layout_now } => layout_now.as_vk(),
    }
}

/// The barrier that takes an attachment from `old_layout` into the layout its
/// pass draws in, waiting on every prior stage and write: an earlier pass of
/// the recording can have written it, and a pool slot can be handed back
/// while a reader's submit is still in flight.
fn attachment_entry_barrier(
    image: vk::Image,
    old_layout: vk::ImageLayout,
    aspect: vk::ImageAspectFlags,
    dst_stage: vk::PipelineStageFlags2,
    dst_access: vk::AccessFlags2,
    new_layout: vk::ImageLayout,
) -> vk::ImageMemoryBarrier2 {
    vk::ImageMemoryBarrier2::builder()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(dst_stage)
        .dst_access_mask(dst_access)
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::builder()
                .aspect_mask(aspect)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1)
                .build(),
        )
        .build()
}

/// A pass's depth attachment, its image and view resolved before recording.
struct ResolvedDepthAttachment {
    image: vk::Image,
    view: vk::ImageView,
    start: OffscreenAttachmentStart<f32>,
}
