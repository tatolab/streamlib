// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One draw's own bindings, staged apart from every other draw of the same
//! kernel.

use crate::core::Result;
use std::sync::Arc;

use crate::core::rhi::{IndexRange, IndexType, MeshesOfADraw, Texture};
use crate::vulkan::rhi::VulkanBufferLike;

use super::{PendingState, VulkanGraphicsKernel};

/// The bindings, push constants, uniform bytes and geometry of one draw of a
/// graphics kernel, staged on this value and never on the kernel, so draws of
/// one kernel staged at once never bind into each other. Taken with
/// [`VulkanGraphicsKernel::begin_draw`], and recorded through whichever slot
/// of the kernel's descriptor ring the recording picks.
#[must_use = "a draw runs nothing until it is recorded"]
pub struct StagedGraphicsDrawBindings {
    kernel: VulkanGraphicsKernel,
    staged: PendingState,
    /// The bytes each uniform buffer is filled with, by binding, written into
    /// the buffer of the slot the draw is recorded through.
    uniform_fills: Vec<(u32, Vec<u8>)>,
}

impl VulkanGraphicsKernel {
    /// Stage one draw of this kernel, apart from every other.
    pub fn begin_draw(&self) -> StagedGraphicsDrawBindings {
        StagedGraphicsDrawBindings {
            kernel: self.clone(),
            staged: PendingState::new(),
            uniform_fills: Vec::new(),
        }
    }
}

impl StagedGraphicsDrawBindings {
    /// The kernel this draw runs.
    pub fn kernel(&self) -> &VulkanGraphicsKernel {
        &self.kernel
    }

    /// Bind `texture` as the sampled texture at `binding`.
    pub fn set_sampled_texture(&mut self, binding: u32, texture: &Texture) -> Result<()> {
        self.set_sampled_texture_element(binding, 0, texture)
    }

    /// Bind `texture` as element `element` of the sampled-texture array at
    /// `binding`; element 0 of a binding of one texture is that texture, and
    /// an element left unset reads element 0's.
    pub fn set_sampled_texture_element(
        &mut self,
        binding: u32,
        element: u32,
        texture: &Texture,
    ) -> Result<()> {
        self.kernel.host_inner().stage_sampled_texture_element(
            &mut self.staged,
            binding,
            element,
            texture,
        )
    }

    /// Bind level 0 of `texture` as the storage image at `binding`.
    pub fn set_storage_image(&mut self, binding: u32, texture: &Texture) -> Result<()> {
        self.kernel
            .host_inner()
            .stage_storage_image(&mut self.staged, binding, texture)
    }

    /// Bind a storage buffer at `binding`.
    pub fn set_storage_buffer(
        &mut self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.kernel
            .host_inner()
            .stage_storage_buffer(&mut self.staged, binding, buffer)
    }

    /// Fill the uniform buffer at `binding` with `bytes`, at least the bytes
    /// the shaders lay it out over, once the draw is recorded.
    pub fn set_uniform_bytes(&mut self, binding: u32, bytes: Vec<u8>) -> Result<()> {
        let kernel = self.kernel.host_inner();
        kernel.expect_kind(
            binding,
            crate::core::rhi::GraphicsBindingKind::UniformBuffer,
        )?;
        kernel.refuse_a_short_uniform_fill(binding, bytes.len())?;
        self.uniform_fills
            .retain(|(filled_binding, _)| *filled_binding != binding);
        self.uniform_fills.push((binding, bytes));
        Ok(())
    }

    /// Stage this draw's push constants, exactly the kernel's declared size.
    pub fn set_push_constants(&mut self, bytes: &[u8]) -> Result<()> {
        self.kernel
            .host_inner()
            .stage_push_constants(&mut self.staged, bytes)
    }

    /// Stage the bytes of `value` as this draw's push constants, its size
    /// exactly the kernel's declared one.
    pub fn set_push_constants_value<T: Copy>(&mut self, value: &T) -> Result<()> {
        // SAFETY: `value` is a live `T`, read as its own bytes.
        let bytes = unsafe {
            std::slice::from_raw_parts(std::ptr::from_ref(value).cast::<u8>(), size_of::<T>())
        };
        self.set_push_constants(bytes)
    }

    /// Bind the vertex buffer the pipeline's vertex input binding `binding`
    /// pulls from, from `offset`.
    pub fn set_vertex_buffer(
        &mut self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
        offset: u64,
    ) -> Result<()> {
        self.kernel
            .host_inner()
            .stage_vertex_buffer(&mut self.staged, binding, buffer, offset)
    }

    /// Bind the index buffer an indexed draw reads, from `offset`.
    pub fn set_index_buffer(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
        offset: u64,
        index_type: IndexType,
    ) -> Result<()> {
        self.kernel
            .host_inner()
            .stage_index_buffer(&mut self.staged, buffer, offset, index_type)
    }

    /// Have an indexed draw read `ranges` of the index buffer, one after
    /// another, in place of the stretch its call names.
    pub(crate) fn set_index_ranges(&mut self, ranges: Arc<[IndexRange]>) {
        self.staged.read_the_index_ranges(ranges);
    }

    /// Have an indexed draw count each of `meshes` by itself, where the
    /// recorder counts.
    pub(crate) fn count_apart(&mut self, meshes: Arc<MeshesOfADraw>) {
        self.staged.count_apart(meshes);
    }

    /// How many parts the draw is taken apart into where each is counted.
    pub(crate) fn parts_counted_apart(&self) -> usize {
        self.staged
            .meshes
            .as_ref()
            .map_or(1, |meshes| meshes.parts.len())
    }

    /// Have the draw shade each tile of its picture at the rate `texture`
    /// holds of it.
    pub(crate) fn set_shading_rates(&mut self, texture: &Texture) -> Result<()> {
        use crate::host_rhi::HostTextureExt;
        self.staged
            .shade_at_the_rates_of(texture.vulkan_inner().shading_rate_view()?);
        Ok(())
    }

    /// What this draw staged, with each uniform buffer filled into the buffer
    /// the kernel holds for descriptor-ring slot `slot` and bound there.
    pub(crate) fn staged_through_slot(&self, slot: u32) -> Result<PendingState> {
        let kernel = self.kernel.host_inner();
        kernel.refuse_a_slot_past_the_ring(slot)?;
        let mut staged = self.staged.clone();
        for (binding, bytes) in &self.uniform_fills {
            kernel.fill_and_stage_the_uniform_buffer_of_slot(slot, *binding, bytes, &mut staged)?;
        }
        Ok(staged)
    }
}
