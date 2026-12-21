// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pipeline a graphics or compute kernel records through, shared by every
//! kernel built over it, each with a descriptor ring of its own.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot};

use super::vulkan_kernel_samplers::VulkanKernelSamplers;

/// A pipeline, its layouts, the shader module a compute pipeline keeps and
/// the samplers its descriptor sets read through: what every kernel built over
/// it shares, destroyed once the last of them is. Each of those kernels waits
/// for the submissions that recorded it before it lets go of this, so nothing
/// still pending reads it then.
pub(in crate::vulkan::rhi::kernels) struct KernelPipelineSharedByItsDescriptorRings {
    /// The device every handle here belongs to, held until they are all
    /// destroyed: the last kernel over this pipeline may be the device's last
    /// owner, and its own fields let go of the device before this.
    pub(in crate::vulkan::rhi::kernels) device: Arc<HostVulkanDevice>,
    pub(in crate::vulkan::rhi::kernels) pipeline: vk::Pipeline,
    pub(in crate::vulkan::rhi::kernels) pipeline_layout: vk::PipelineLayout,
    pub(in crate::vulkan::rhi::kernels) descriptor_set_layout: vk::DescriptorSetLayout,
    /// The compute stage's module; a graphics kernel destroys its modules once
    /// its pipeline is built.
    pub(in crate::vulkan::rhi::kernels) shader_module: Option<vk::ShaderModule>,
    /// The samplers sampled-texture bindings read through, created when a
    /// binding is first set.
    pub(in crate::vulkan::rhi::kernels) samplers: VulkanKernelSamplers,
}

impl Drop for KernelPipelineSharedByItsDescriptorRings {
    fn drop(&mut self) {
        let device = self.device.device();
        unsafe {
            self.samplers.destroy();
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_pipeline_layout(self.pipeline_layout, None);
            device.destroy_descriptor_set_layout(self.descriptor_set_layout, None);
            if let Some(shader_module) = self.shader_module {
                device.destroy_shader_module(shader_module, None);
            }
        }
    }
}

const _: fn() = || {
    fn shared_across_threads<T: Send + Sync>() {}
    shared_across_threads::<KernelPipelineSharedByItsDescriptorRings>();
};

/// A kernel recording through a pipeline it may share with other kernels,
/// each over a descriptor ring of its own.
pub(crate) trait KernelOverASharedPipeline: Send + Sync + Sized + 'static {
    /// A kernel recording through this one's pipeline with a descriptor ring
    /// of its own, so a batch records as many of its passes as of this one's.
    fn sharing_the_pipeline_with_a_descriptor_ring_of_its_own(&self) -> Result<Self>;

    /// Every submission that has recorded this kernel so far.
    fn every_submission_using_it(&self) -> HostVulkanQueueSubmissionsSnapshot;
}
