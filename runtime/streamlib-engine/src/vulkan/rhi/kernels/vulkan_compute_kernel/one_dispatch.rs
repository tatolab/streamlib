// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One dispatch's own bindings, staged apart from every other dispatch on the
//! same kernel.

use crate::core::Result;
use crate::core::rhi::Texture;
use crate::vulkan::rhi::{SampledImageReadLayout, VulkanAccelerationStructure, VulkanBufferLike};
use vulkanalia::vk;

use super::{PendingState, VulkanComputeKernel, VulkanComputeKernelInner};
use crate::vulkan::rhi::PassCountingInItsShader;

/// The bindings and push constants of one dispatch, staged apart from the
/// kernel's own, so threads sharing a kernel never bind into each other's
/// dispatch. Taken with [`super::VulkanComputeKernel::begin_dispatch`].
///
/// The kernel runs [`COMPUTE_DISPATCH_SLOTS`](super::COMPUTE_DISPATCH_SLOTS)
/// dispatches at once; a dispatch past that waits for a slot to finish.
#[must_use = "a dispatch runs nothing until it is dispatched or recorded"]
pub struct ComputeKernelDispatch<'kernel> {
    kernel: &'kernel VulkanComputeKernel,
    staged: PendingState,
}

impl<'kernel> ComputeKernelDispatch<'kernel> {
    pub(super) fn of(kernel: &'kernel VulkanComputeKernel) -> Self {
        Self {
            kernel,
            staged: PendingState::default(),
        }
    }

    /// Bind a storage buffer: a [`crate::core::rhi::Buffer`] created for
    /// storage, or a [`crate::core::rhi::PixelBuffer`].
    pub fn set_storage_buffer(
        &mut self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.inner()
            .stage_storage_buffer_from_byte_offset(&mut self.staged, binding, buffer, 0)
    }

    /// Bind a uniform buffer: a [`crate::core::rhi::Buffer`] created for
    /// uniforms.
    pub fn set_uniform_buffer(
        &mut self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.inner()
            .stage_uniform_buffer(&mut self.staged, binding, buffer)
    }

    pub fn set_sampled_texture(&mut self, binding: u32, texture: &Texture) -> Result<()> {
        self.inner()
            .stage_sampled_texture(&mut self.staged, binding, texture)
    }

    pub fn set_storage_image(&mut self, binding: u32, texture: &Texture) -> Result<()> {
        self.inner()
            .stage_storage_image(&mut self.staged, binding, texture)
    }

    /// Bind mip level `mip_level` of `texture` as the storage image at
    /// `binding`, so the dispatch writes that level.
    pub fn set_storage_image_of_level(
        &mut self,
        binding: u32,
        texture: &Texture,
        mip_level: u32,
    ) -> Result<()> {
        self.inner()
            .stage_storage_image_of_level(&mut self.staged, binding, texture, mip_level)
    }

    /// Bind a raw `vk::ImageView` to a sampled-image slot, in `layout` at
    /// dispatch time.
    pub fn set_sampled_image_view(
        &mut self,
        binding: u32,
        view: vk::ImageView,
        layout: SampledImageReadLayout,
    ) -> Result<()> {
        self.inner()
            .stage_sampled_image_view(&mut self.staged, binding, view, layout)
    }

    /// Bind a raw `vk::ImageView` to a storage-image slot, in `GENERAL` at
    /// dispatch time.
    pub fn set_storage_image_view(&mut self, binding: u32, view: vk::ImageView) -> Result<()> {
        self.inner()
            .stage_storage_image_view(&mut self.staged, binding, view)
    }

    /// Bind a top-level acceleration structure for the shader to trace rays
    /// through. The caller keeps it alive until the dispatch has completed.
    pub fn set_acceleration_structure(
        &mut self,
        binding: u32,
        top_level: &VulkanAccelerationStructure,
    ) -> Result<()> {
        self.inner()
            .stage_acceleration_structure(&mut self.staged, binding, top_level)
    }

    pub fn set_push_constants(&mut self, bytes: &[u8]) -> Result<()> {
        self.inner().stage_push_constants(&mut self.staged, bytes)
    }

    pub fn set_push_constants_value<T: Copy>(&mut self, value: &T) -> Result<()> {
        self.inner()
            .stage_push_constants_value(&mut self.staged, value)
    }

    /// Run the dispatch on a free slot and wait for it.
    pub fn dispatch(
        self,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        self.inner()
            .dispatch_staged(self.staged, group_count_x, group_count_y, group_count_z)
    }

    /// The kernel this dispatch runs.
    pub(crate) fn kernel(&self) -> &'kernel VulkanComputeKernel {
        self.kernel
    }

    fn inner(&self) -> &'kernel VulkanComputeKernelInner {
        self.kernel.host_inner()
    }

    /// Record the dispatch into `command_buffer` through the kernel's batch
    /// descriptor set `batch_descriptor_set`, without submitting.
    ///
    /// The caller keeps that set to this recording until its submission has
    /// retired: Vulkan disallows rewriting a descriptor set still in use.
    pub(crate) fn record_into_batch_descriptor_set(
        self,
        command_buffer: vk::CommandBuffer,
        batch_descriptor_set: usize,
        counting_its_rays: Option<PassCountingInItsShader>,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        self.inner().record_staged_into_batch_descriptor_set(
            command_buffer,
            batch_descriptor_set,
            &self.staged,
            counting_its_rays,
            group_count_x,
            group_count_y,
            group_count_z,
        )
    }
}
