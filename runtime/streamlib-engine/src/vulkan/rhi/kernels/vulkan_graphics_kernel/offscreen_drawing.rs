// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{
    DrawCall, DrawIndexedCall, GraphicsBindingKind, GraphicsDynamicState, ScissorRect,
    VertexInputState, Viewport,
};
use crate::core::{Error, Result};
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

use super::offscreen_attachment_entry::{
    ResolvedColorAttachment, ResolvedDepthAttachment, attachment_entry_barrier,
    layout_the_attachment_enters_from,
};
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
    /// several passes records each with
    /// [`Self::record_offscreen_pass_behind_its_barriers`] into one command
    /// buffer instead, and waits once.
    ///
    /// Each attachment enters behind a barrier on every prior stage and
    /// write. A cleared attachment enters from UNDEFINED, discarding what it
    /// held; a kept one enters from the layout its start names, and the draw
    /// goes over its pixels. The targets are left in
    /// `COLOR_ATTACHMENT_OPTIMAL` and `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`,
    /// which the caller tracks.
    ///
    /// A color target draws into one mip level, its `mip_level`, but the entry
    /// barrier covers every level, so the one layout the caller tracks stays
    /// true of each. That is why a texture with a mip chain is refused
    /// [`OffscreenAttachmentStart::ClearTo`], whose UNDEFINED entry would
    /// discard the levels the draw leaves alone, and clears its drawn level
    /// with [`OffscreenAttachmentStart::ClearLevelTo`], which names the layout
    /// every level is in now.
    pub(crate) fn offscreen_render(
        &self,
        frame_index: u32,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        // Refused before the staged slot is drained, so a refused target
        // leaves the bindings, push constants and geometry staged for the
        // draw that names a target the pipeline takes.
        let color_attachments = self.resolve_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let scaffold_handles = self.offscreen_scaffold()?;
        let (command_buffer, fence) = (scaffold_handles.command_buffer, scaffold_handles.fence);

        unsafe {
            self.device
                .wait_for_every_fence_timed(&[fence], u64::MAX)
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

        let staged = self.with_slot(frame_index, |slot| {
            Ok(std::mem::replace(slot, PendingState::new()))
        })?;
        self.record_resolved_offscreen_pass(
            command_buffer,
            frame_index,
            staged,
            &color_attachments,
            depth_attachment.as_ref(),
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
            // Unsignaled only now, so a pass refused while it was being
            // recorded leaves the fence signaled for the next one to pass.
            self.device.reset_fences(&[fence]).map_err(|e| {
                Error::GpuError(format!(
                    "Graphics kernel '{}': reset_fences failed: {e}",
                    self.label
                ))
            })?;
            let this_submission = self.vulkan_device.submit_to_queue_naming_its_completion(
                self.queue,
                &[submit],
                fence,
            )?;
            self.submissions_using_it
                .note_a_submission_using_it(&this_submission);

            self.device
                .wait_for_every_fence_timed(&[fence], u64::MAX)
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
    /// begun and submits: whatever `record_its_barriers` records, which
    /// leaves each target's drawn level in its attachment layout with its
    /// earlier accesses waited on, then the rendering scope, and the bind and
    /// draw through slot `frame_index` of the descriptor ring. The layout each
    /// start names is not read, and each drawn level is left in its attachment
    /// layout.
    ///
    /// The targets and the staged state are checked before anything is
    /// recorded, so a refused pass leaves the command buffer as it found it:
    /// the color targets [`Self::resolve_the_color_targets`] takes and the
    /// depth target [`Self::depth_attachment_of`] takes.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pass's command buffer, ring slot, staged state, targets, extent, draw and barriers"
    )]
    pub(crate) fn record_offscreen_pass_behind_its_barriers(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        staged: PendingState,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
        record_its_barriers: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let color_attachments = self.resolve_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let offscreen_draw = Self::draw_over_the_whole_extent(draw, extent);
        let pending = self.check_the_staged_state_for(frame_index, staged, &offscreen_draw)?;
        record_its_barriers()?;
        self.record_the_rendering_scope(
            command_buffer,
            frame_index,
            &pending,
            &color_attachments,
            depth_attachment.as_ref(),
            extent,
            offscreen_draw,
        );
        Ok(())
    }

    /// `draw`, its viewport and scissor the whole of `extent` where it names
    /// none.
    fn draw_over_the_whole_extent(draw: OffscreenDraw, extent: (u32, u32)) -> DrawKind {
        let (width, height) = extent;
        let viewport = Viewport::full(width, height);
        let scissor = ScissorRect::full(width, height);
        match draw {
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
        }
    }

    /// Record the pass of [`Self::offscreen_render`], its attachments already
    /// resolved and checked: each one's entry barrier, then the rendering
    /// scope, refusing only staged state the draw is missing.
    fn record_resolved_offscreen_pass(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        staged: PendingState,
        color_attachments_resolved: &[ResolvedColorAttachment],
        depth_attachment: Option<&ResolvedDepthAttachment>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        let offscreen_draw = Self::draw_over_the_whole_extent(draw, extent);
        let pending = self.check_the_staged_state_for(frame_index, staged, &offscreen_draw)?;

        unsafe {
            // An earlier submission on this queue can still be touching a
            // target — a pool slot can be handed back while a reader's submit
            // is still in flight — so the transition waits on every prior
            // stage and write.
            let mut barriers: Vec<vk::ImageMemoryBarrier2> =
                Vec::with_capacity(color_attachments_resolved.len() + 1);
            for target in color_attachments_resolved {
                // A kept target's pixels are loaded, which is a read the
                // barrier must make the earlier writes visible to.
                let dst_access = match target.start {
                    OffscreenAttachmentStart::ClearTo(_)
                    | OffscreenAttachmentStart::ClearLevelTo { .. } => {
                        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                    }
                    OffscreenAttachmentStart::Keep { .. } => {
                        vk::AccessFlags2::COLOR_ATTACHMENT_READ
                            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                    }
                };
                barriers.push(attachment_entry_barrier(
                    target.image,
                    layout_the_attachment_enters_from(&target.start),
                    vk::ImageAspectFlags::COLOR,
                    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                    dst_access,
                    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                ));
            }
            if let Some(depth) = depth_attachment {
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
        }
        self.record_the_rendering_scope(
            command_buffer,
            frame_index,
            &pending,
            color_attachments_resolved,
            depth_attachment,
            extent,
            offscreen_draw,
        );
        Ok(())
    }

    /// Begin rendering into the attachments, each cleared or loaded as its
    /// start says and stored, record the draw, and end rendering: the
    /// pass's rendering scope, each attachment already in its attachment
    /// layout.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pass's command buffer, ring slot, staged state, attachments, extent and draw"
    )]
    fn record_the_rendering_scope(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        pending: &PendingState,
        color_attachments_resolved: &[ResolvedColorAttachment],
        depth_attachment: Option<&ResolvedDepthAttachment>,
        extent: (u32, u32),
        offscreen_draw: DrawKind,
    ) {
        let (width, height) = extent;
        // SAFETY: the command buffer is recording, and every view names a
        // live image the recording holds until its submission completes.
        unsafe {
            // Build dynamic-rendering color attachments.
            let color_attachments: Vec<vk::RenderingAttachmentInfo> = color_attachments_resolved
                .iter()
                .map(|t| {
                    let mut attachment = vk::RenderingAttachmentInfo::builder()
                        .image_view(t.view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .store_op(vk::AttachmentStoreOp::STORE);
                    attachment = match t.start {
                        OffscreenAttachmentStart::ClearTo(c)
                        | OffscreenAttachmentStart::ClearLevelTo { value: c, .. } => attachment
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
            let depth_rendering_attachment = depth_attachment.map(|depth| {
                let attachment = vk::RenderingAttachmentInfo::builder()
                    .image_view(depth.view)
                    .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .store_op(vk::AttachmentStoreOp::STORE);
                match depth.start {
                    OffscreenAttachmentStart::ClearTo(clear_depth)
                    | OffscreenAttachmentStart::ClearLevelTo {
                        value: clear_depth, ..
                    } => attachment.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(
                        vk::ClearValue {
                            depth_stencil: vk::ClearDepthStencilValue {
                                depth: clear_depth,
                                stencil: 0,
                            },
                        },
                    ),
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
            pending,
            offscreen_draw,
        );

        // SAFETY: the rendering scope begun above is open on this command
        // buffer.
        unsafe {
            self.device.cmd_end_rendering(command_buffer);
        }
    }

    /// `staged`, refused when any of it this draw needs is missing, with its
    /// descriptor writes flushed into slot `frame_index` of the ring, so
    /// recording itself cannot fail.
    fn check_the_staged_state_for(
        &self,
        frame_index: u32,
        pending: PendingState,
        draw: &DrawKind,
    ) -> Result<PendingState> {
        self.refuse_a_slot_past_the_ring(frame_index)?;
        // An array's elements past those set read element 0's texture, so only
        // element 0 of each binding is required.
        for spec in &self.bindings {
            if !pending.bindings.contains_key(&(spec.binding, 0)) {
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
    /// [`Self::check_the_staged_state_for`] has checked.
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
                self.shared_pipeline.pipeline,
            );

            if self.pipeline_state.dynamic_state == GraphicsDynamicState::ViewportScissor {
                let (viewport, scissor) = match &draw {
                    DrawKind::Draw(d) => (d.viewport, d.scissor),
                    DrawKind::DrawIndexed(d) => (d.viewport, d.scissor),
                };
                let (Some(viewport), Some(scissor)) = (viewport, scissor) else {
                    unreachable!("checked when the staged state was checked")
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
                self.shared_pipeline.pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );

            if self.push_constant_size > 0 {
                self.device.cmd_push_constants(
                    command_buffer,
                    self.shared_pipeline.pipeline_layout,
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
                    .expect("checked when the staged state was checked");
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
            /// The first of the binding's image infos, which are contiguous.
            image_idx: Option<usize>,
            count: usize,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(self.bindings.len());

        for spec in &self.bindings {
            let res = pending
                .bindings
                .get(&(spec.binding, 0))
                .expect("checked above");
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
                        count: 1,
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
                        count: 1,
                    });
                }
                (GraphicsBindingKind::SampledTexture, BindingResource::SampledImage { .. }) => {
                    let idx = image_infos.len();
                    for element in 0..spec.count {
                        // An element left unset reads element 0's texture.
                        let Some(BindingResource::SampledImage { view, sampler }) =
                            pending.bindings.get(&(spec.binding, element)).or(Some(res))
                        else {
                            return Err(Error::GpuError(format!(
                                "Graphics kernel '{}': element {element} of binding {} holds no \
                                 sampled texture",
                                self.label, spec.binding
                            )));
                        };
                        image_infos.push(
                            vk::DescriptorImageInfo::builder()
                                .sampler(*sampler)
                                .image_view(*view)
                                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                                .build(),
                        );
                    }
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                        buffer_idx: None,
                        image_idx: Some(idx),
                        count: spec.count as usize,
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
                        count: 1,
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
                write = write.image_info(&image_infos[i..i + slot.count]);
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
