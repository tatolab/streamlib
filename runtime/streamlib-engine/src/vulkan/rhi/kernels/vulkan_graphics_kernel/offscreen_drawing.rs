// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{
    DrawCall, DrawIndexedCall, GraphicsBindingKind, GraphicsDynamicState, IndexRange,
    MeshesOfADraw, PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE, ScissorRect, VertexInputState,
    Viewport,
};
use crate::core::{Error, Result};

use crate::vulkan::rhi::DrawsOfAPass;
use crate::vulkan::rhi::kernels::pipeline_counting_in_its_shader::{
    PassCountingInItsShader, PipelineRecordedThrough,
};

use super::offscreen_attachment_entry::{
    ResolvedColorAttachment, ResolvedDepthAttachment, load_op_and_clear_value_of, store_op_of,
};
use super::{
    AttachmentStore, BindingResource, OffscreenColorTarget, OffscreenDepthTarget, OffscreenDraw,
    PendingState, VulkanGraphicsKernelInner,
};

impl VulkanGraphicsKernelInner {
    /// Check one offscreen pass and flush its staged state into slot
    /// `slot` of the descriptor ring, so recording it cannot fail: the
    /// color targets [`Self::resolve_the_color_targets`] takes and the depth
    /// target [`Self::depth_attachment_of`] takes, with nothing the draw needs
    /// left unstaged.
    pub(crate) fn check_an_offscreen_pass(
        &self,
        slot: u32,
        staged: PendingState,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<OffscreenPassChecked> {
        let color_attachments = self.resolve_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let draw = Self::draw_over_the_whole_extent(draw, extent);
        let staged = self.check_the_staged_state_for(slot, staged, &draw)?;
        Ok(OffscreenPassChecked {
            slot,
            staged,
            color_attachments,
            depth_attachment,
            extent,
            draw,
        })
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

    /// Begin the rendering scope `pass` is the first of: each attachment,
    /// already in its attachment layout, starting as the pass says and stored
    /// as `stores` says, the color ones in order and then the depth one.
    pub(crate) fn begin_the_rendering_scope_of(
        &self,
        command_buffer: vk::CommandBuffer,
        pass: &OffscreenPassChecked,
        stores: &[AttachmentStore],
    ) {
        let (width, height) = pass.extent;
        #[cfg(test)]
        self.rendering_scopes_begun
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let store_op_at =
            |attachment: usize| store_op_of(stores.get(attachment).copied().unwrap_or_default());
        // SAFETY: the command buffer is recording, and every view names a
        // live image the recording holds until its submission completes.
        unsafe {
            // Build dynamic-rendering color attachments.
            let color_attachments: Vec<vk::RenderingAttachmentInfo> = pass
                .color_attachments
                .iter()
                .enumerate()
                .map(|(index, t)| {
                    let (load_op, cleared_to) = load_op_and_clear_value_of(&t.start);
                    vk::RenderingAttachmentInfo::builder()
                        .image_view(t.view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .load_op(load_op)
                        .clear_value(vk::ClearValue {
                            color: vk::ClearColorValue {
                                float32: cleared_to.unwrap_or_default(),
                            },
                        })
                        .store_op(store_op_at(index))
                        .build()
                })
                .collect();
            let depth_rendering_attachment = pass.depth_attachment.as_ref().map(|depth| {
                let (load_op, cleared_to) = load_op_and_clear_value_of(&depth.start);
                vk::RenderingAttachmentInfo::builder()
                    .image_view(depth.view)
                    .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .load_op(load_op)
                    .clear_value(vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: cleared_to.unwrap_or_default(),
                            stencil: 0,
                        },
                    })
                    .store_op(store_op_at(pass.color_attachments.len()))
                    .build()
            });
            let tile = vk::Extent2D {
                width: PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE,
                height: PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE,
            };
            let mut shading_rates = pass.staged.shading_rates.map(|view| {
                vk::RenderingFragmentShadingRateAttachmentInfoKHR::builder()
                    .image_view(view)
                    .image_layout(vk::ImageLayout::GENERAL)
                    .shading_rate_attachment_texel_size(tile)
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
            };
            let rendering_info = match &mut shading_rates {
                Some(shading_rates) => rendering_info.push_next(shading_rates),
                None => rendering_info,
            }
            .build();
            self.device
                .cmd_begin_rendering(command_buffer, &rendering_info);
        }
    }

    /// Record the bind and draw of `pass` into the rendering scope open on
    /// `command_buffer`, whose attachments are its own; `counted` has each
    /// mesh of it drawn by itself, in the same order, inside a query of its own, and
    /// `counting_in_its_shader` has it drawn through the pipeline that counts.
    pub(crate) fn record_the_draw_of(
        &self,
        command_buffer: vk::CommandBuffer,
        pass: &OffscreenPassChecked,
        counted: Option<&DrawCountedByItsMeshes>,
        counting_in_its_shader: Option<PassCountingInItsShader>,
    ) {
        self.record_bind_and_draw_into_the_command_buffer(
            command_buffer,
            pass.slot,
            &pass.staged,
            pass.draw,
            counted,
            counting_in_its_shader,
        );
    }

    /// End the rendering scope
    /// [`Self::begin_the_rendering_scope_of`] began.
    pub(crate) fn end_the_rendering_scope(&self, command_buffer: vk::CommandBuffer) {
        // SAFETY: a rendering scope is open on this command buffer.
        unsafe {
            self.device.cmd_end_rendering(command_buffer);
        }
    }

    /// `staged`, refused when any of it this draw needs is missing, with its
    /// descriptor writes flushed into slot `slot` of the ring, so
    /// recording itself cannot fail.
    fn check_the_staged_state_for(
        &self,
        slot: u32,
        pending: PendingState,
        draw: &DrawKind,
    ) -> Result<PendingState> {
        self.refuse_a_slot_past_the_ring(slot)?;
        // An array's elements past those set read element 0's texture, so only
        // element 0 of each binding is required.
        for spec in &self.bindings {
            if pending.bindings.first_element_of(spec.binding).is_none() {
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

        self.flush_descriptor_writes(slot, &pending)?;
        Ok(pending)
    }

    /// Record the bind and draw of a draw whose staged state
    /// [`Self::check_the_staged_state_for`] has checked.
    fn record_bind_and_draw_into_the_command_buffer(
        &self,
        command_buffer: vk::CommandBuffer,
        slot: u32,
        pending: &PendingState,
        draw: DrawKind,
        counted: Option<&DrawCountedByItsMeshes>,
        counting_in_its_shader: Option<PassCountingInItsShader>,
    ) {
        let descriptor_set = self.descriptor_sets[slot as usize];
        let PipelineRecordedThrough {
            pipeline,
            pipeline_layout,
        } = counting_in_its_shader.map_or(
            PipelineRecordedThrough {
                pipeline: self.shared_pipeline.pipeline,
                pipeline_layout: self.shared_pipeline.pipeline_layout,
            },
            |counting| counting.through,
        );

        unsafe {
            self.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline,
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
                pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );
            if let Some(counting) = counting_in_its_shader {
                counting.bind_its_counts(
                    &self.device,
                    command_buffer,
                    vk::PipelineBindPoint::GRAPHICS,
                );
            }

            if self.push_constant_size > 0 {
                self.device.cmd_push_constants(
                    command_buffer,
                    pipeline_layout,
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
                    let the_calls_own = [IndexRange {
                        first_index: d.first_index,
                        index_count: d.index_count,
                    }];
                    let draw_the_range = |range: &IndexRange| {
                        self.device.cmd_draw_indexed(
                            command_buffer,
                            range.index_count,
                            d.instance_count,
                            range.first_index,
                            d.vertex_offset,
                            d.first_instance,
                        );
                    };
                    match counted {
                        Some(counted) => {
                            for (query, part) in (counted.first_query..).zip(&counted.meshes.parts)
                            {
                                self.device.cmd_begin_query(
                                    command_buffer,
                                    counted.query_pool,
                                    query,
                                    vk::QueryControlFlags::empty(),
                                );
                                draw_the_range(&part.reads);
                                self.device.cmd_end_query(
                                    command_buffer,
                                    counted.query_pool,
                                    query,
                                );
                            }
                        }
                        None => pending
                            .index_ranges
                            .as_deref()
                            .unwrap_or(&the_calls_own)
                            .iter()
                            .for_each(draw_the_range),
                    }
                }
            }
        }
    }

    fn flush_descriptor_writes(&self, slot: u32, pending: &PendingState) -> Result<()> {
        let descriptor_set = self.descriptor_sets[slot as usize];

        let mut buffer_infos: Vec<vk::DescriptorBufferInfo> =
            Vec::with_capacity(self.bindings.len());
        let mut image_infos: Vec<vk::DescriptorImageInfo> = Vec::with_capacity(self.bindings.len());

        struct BindingToWrite {
            binding: u32,
            ty: vk::DescriptorType,
            buffer_idx: Option<usize>,
            /// The first of the binding's image infos, which are contiguous.
            image_idx: Option<usize>,
            count: usize,
        }
        let mut bindings_to_write: Vec<BindingToWrite> = Vec::with_capacity(self.bindings.len());

        for spec in &self.bindings {
            let res = pending
                .bindings
                .first_element_of(spec.binding)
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
                    bindings_to_write.push(BindingToWrite {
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
                    bindings_to_write.push(BindingToWrite {
                        binding: spec.binding,
                        ty: vk::DescriptorType::UNIFORM_BUFFER,
                        buffer_idx: Some(idx),
                        image_idx: None,
                        count: 1,
                    });
                }
                (
                    GraphicsBindingKind::SampledTexture,
                    BindingResource::SampledImage { view, sampler },
                ) => {
                    let idx = image_infos.len();
                    let sampled = |view: vk::ImageView, sampler: vk::Sampler| {
                        vk::DescriptorImageInfo::builder()
                            .sampler(sampler)
                            .image_view(view)
                            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .build()
                    };
                    // An element left unset reads element 0's texture.
                    image_infos.resize(idx + spec.count as usize, sampled(*view, *sampler));
                    for (element, set) in pending.bindings.elements_of(spec.binding) {
                        if element >= spec.count {
                            continue;
                        }
                        let BindingResource::SampledImage { view, sampler } = set else {
                            return Err(Error::GpuError(format!(
                                "Graphics kernel '{}': element {element} of binding {} holds no \
                                 sampled texture",
                                self.label, spec.binding
                            )));
                        };
                        image_infos[idx + element as usize] = sampled(*view, *sampler);
                    }
                    bindings_to_write.push(BindingToWrite {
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
                    bindings_to_write.push(BindingToWrite {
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

        let mut writes: Vec<vk::WriteDescriptorSet> = Vec::with_capacity(bindings_to_write.len());
        for to_write in &bindings_to_write {
            let mut write = vk::WriteDescriptorSet::builder()
                .dst_set(descriptor_set)
                .dst_binding(to_write.binding)
                .descriptor_type(to_write.ty);
            if let Some(i) = to_write.buffer_idx {
                write = write.buffer_info(std::slice::from_ref(&buffer_infos[i]));
            }
            if let Some(i) = to_write.image_idx {
                write = write.image_info(&image_infos[i..i + to_write.count]);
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

/// One offscreen pass of a kernel, checked by
/// [`VulkanGraphicsKernelInner::check_an_offscreen_pass`]: all its recording
/// needs, with nothing left to refuse.
pub(crate) struct OffscreenPassChecked {
    slot: u32,
    staged: PendingState,
    color_attachments: Vec<ResolvedColorAttachment>,
    depth_attachment: Option<ResolvedDepthAttachment>,
    extent: (u32, u32),
    draw: DrawKind,
}

/// A draw whose meshes are each counted by a query of their own, the first
/// `first_query` of `query_pool`.
pub(crate) struct DrawCountedByItsMeshes {
    pub(crate) query_pool: vk::QueryPool,
    pub(crate) first_query: u32,
    pub(crate) meshes: Arc<MeshesOfADraw>,
}

impl OffscreenPassChecked {
    /// The meshes it is taken apart by where each is counted.
    pub(crate) fn meshes(&self) -> Option<&Arc<MeshesOfADraw>> {
        self.staged.meshes.as_ref()
    }

    /// How many targets it draws into, its depth target among them.
    pub(crate) fn attachment_count(&self) -> usize {
        self.color_attachments.len() + usize::from(self.depth_attachment.is_some())
    }

    /// What it draws, in how many draws.
    pub(crate) fn draws(&self) -> DrawsOfAPass {
        let (draws, instances_of_each) = match self.draw {
            DrawKind::Draw(draw) => (1, draw.instance_count),
            DrawKind::DrawIndexed(draw) => (
                self.staged
                    .index_ranges
                    .as_ref()
                    .map_or(1, |ranges| ranges.len()),
                draw.instance_count,
            ),
        };
        DrawsOfAPass {
            draws: draws as u64,
            instances: draws as u64 * u64::from(instances_of_each),
            picture_size: self.extent,
        }
    }
}

#[derive(Clone, Copy)]
enum DrawKind {
    Draw(DrawCall),
    DrawIndexed(DrawIndexedCall),
}
