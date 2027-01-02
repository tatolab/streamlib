// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The second pipeline of a kernel whose shader counts as it runs, in a storage buffer bound beside
//! the kernel's own descriptor set.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{BINDING_OF_THE_COUNTS, DESCRIPTOR_SET_OF_THE_COUNTS};
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanDevice;

/// The layout of the descriptor set a pipeline counts through: the numbers of one pass, at the
/// offset the set is bound with.
pub(crate) fn create_the_set_layout_of_the_counts(
    device: &vulkanalia::Device,
) -> Result<vk::DescriptorSetLayout> {
    let binding = vk::DescriptorSetLayoutBinding::builder()
        .binding(BINDING_OF_THE_COUNTS)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER_DYNAMIC)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::COMPUTE | vk::ShaderStageFlags::FRAGMENT);
    let bindings = [binding];
    let info = vk::DescriptorSetLayoutCreateInfo::builder().bindings(&bindings);
    unsafe { device.create_descriptor_set_layout(&info, None) }.map_err(|e| {
        Error::GpuError(format!(
            "failed to create the set layout of a shader's counts: {e}"
        ))
    })
}

/// A pipeline a kernel is recorded through, and its layout.
#[derive(Clone, Copy)]
pub(in crate::vulkan::rhi::kernels) struct PipelineRecordedThrough {
    pub(in crate::vulkan::rhi::kernels) pipeline: vk::Pipeline,
    pub(in crate::vulkan::rhi::kernels) pipeline_layout: vk::PipelineLayout,
}

/// A pass recorded through the pipeline that counts, and where it counts.
#[derive(Clone, Copy)]
pub(crate) struct PassCountingInItsShader {
    pub(in crate::vulkan::rhi::kernels) through: PipelineRecordedThrough,
    descriptor_set: vk::DescriptorSet,
    byte_offset_of_its_counts: u32,
}

impl PassCountingInItsShader {
    /// Bind where it counts to `command_buffer`, which its pipeline is bound to.
    pub(in crate::vulkan::rhi::kernels) fn bind_its_counts(
        &self,
        device: &vulkanalia::Device,
        command_buffer: vk::CommandBuffer,
        bind_point: vk::PipelineBindPoint,
    ) {
        unsafe {
            device.cmd_bind_descriptor_sets(
                command_buffer,
                bind_point,
                self.through.pipeline_layout,
                DESCRIPTOR_SET_OF_THE_COUNTS,
                &[self.descriptor_set],
                &[self.byte_offset_of_its_counts],
            );
        }
    }
}

/// The pipeline that counts, its layout, and the set layout that layout holds beside the kernel's
/// own, which has to outlive every pipeline built from it.
pub(in crate::vulkan::rhi::kernels) struct PipelineCountingInItsShader {
    device: Arc<HostVulkanDevice>,
    through: PipelineRecordedThrough,
    set_layout_of_the_counts: vk::DescriptorSetLayout,
}

impl PipelineCountingInItsShader {
    /// The pipeline `create_pipeline` makes over the layout `create_pipeline_layout` makes of the
    /// kernel's set layout and that of the counts.
    pub(in crate::vulkan::rhi::kernels) fn build(
        device: &Arc<HostVulkanDevice>,
        set_layout_of_the_kernel: vk::DescriptorSetLayout,
        create_pipeline_layout: impl FnOnce(&[vk::DescriptorSetLayout]) -> Result<vk::PipelineLayout>,
        create_pipeline: impl FnOnce(vk::PipelineLayout) -> Result<vk::Pipeline>,
    ) -> Result<Self> {
        // Destroyed as far as it got by an error; destroying a null handle does nothing.
        let mut built = Self {
            device: Arc::clone(device),
            through: PipelineRecordedThrough {
                pipeline: vk::Pipeline::null(),
                pipeline_layout: vk::PipelineLayout::null(),
            },
            set_layout_of_the_counts: create_the_set_layout_of_the_counts(device.device())?,
        };
        built.through.pipeline_layout =
            create_pipeline_layout(&[set_layout_of_the_kernel, built.set_layout_of_the_counts])?;
        built.through.pipeline = create_pipeline(built.through.pipeline_layout)?;
        Ok(built)
    }

    /// A pass recorded through it, counting from `byte_offset_of_its_counts` into the buffer of
    /// `descriptor_set`.
    pub(in crate::vulkan::rhi::kernels) fn counting_in(
        &self,
        descriptor_set: vk::DescriptorSet,
        byte_offset_of_its_counts: u32,
    ) -> PassCountingInItsShader {
        PassCountingInItsShader {
            through: self.through,
            descriptor_set,
            byte_offset_of_its_counts,
        }
    }
}

impl Drop for PipelineCountingInItsShader {
    fn drop(&mut self) {
        let device = self.device.device();
        unsafe {
            device.destroy_pipeline(self.through.pipeline, None);
            device.destroy_pipeline_layout(self.through.pipeline_layout, None);
            device.destroy_descriptor_set_layout(self.set_layout_of_the_counts, None);
        }
    }
}
