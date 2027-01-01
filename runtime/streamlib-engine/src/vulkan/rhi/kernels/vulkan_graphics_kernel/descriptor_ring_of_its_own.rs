// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The descriptor ring a graphics kernel draws through, its own over a
//! pipeline it may share with other kernels.

use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::GraphicsBindingSpec;
use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::KernelDescriptorPoolKind;
use crate::vulkan::rhi::{HostVulkanQueueSubmissionsSnapshot, KernelOverASharedPipeline};

use super::pipeline_creation::{allocate_descriptor_sets, create_descriptor_pool};
use super::{VulkanGraphicsKernel, VulkanGraphicsKernelInner};

/// The descriptor sets one graphics kernel draws through, one per slot of its
/// ring, and the pool they are allocated from.
pub(super) struct GraphicsKernelDescriptorRing {
    pub(super) descriptor_pool: vk::DescriptorPool,
    pub(super) descriptor_sets: Vec<vk::DescriptorSet>,
}

impl GraphicsKernelDescriptorRing {
    /// A pool of `pool_kind` for `bindings` with `descriptor_sets_in_flight`
    /// sets of `descriptor_set_layout`, made for that kind, allocated from it;
    /// on failure the pool is destroyed.
    pub(super) fn allocate(
        device: &vulkanalia::Device,
        bindings: &[GraphicsBindingSpec],
        descriptor_set_layout: vk::DescriptorSetLayout,
        pool_kind: KernelDescriptorPoolKind,
        descriptor_sets_in_flight: u32,
    ) -> Result<Self> {
        let descriptor_pool =
            create_descriptor_pool(device, bindings, pool_kind, descriptor_sets_in_flight)?;
        let descriptor_sets = allocate_descriptor_sets(
            device,
            descriptor_pool,
            descriptor_set_layout,
            descriptor_sets_in_flight,
        )
        .inspect_err(|_| unsafe { device.destroy_descriptor_pool(descriptor_pool, None) })?;
        Ok(Self {
            descriptor_pool,
            descriptor_sets,
        })
    }
}

impl VulkanGraphicsKernelInner {
    /// A kernel drawing through this one's pipeline, with a descriptor ring of
    /// its own as deep as this one's: its own sets, the uniform buffers it
    /// fills for each, and the submissions that recorded it.
    fn sharing_the_pipeline_with_a_descriptor_ring_of_its_own(&self) -> Result<Self> {
        let GraphicsKernelDescriptorRing {
            descriptor_pool,
            descriptor_sets,
        } = GraphicsKernelDescriptorRing::allocate(
            &self.device,
            &self.bindings,
            self.shared_pipeline.descriptor_set_layout,
            self.descriptor_pool_kind,
            self.descriptor_sets_in_flight,
        )?;
        Ok(Self {
            label: self.label.clone(),
            vulkan_device: Arc::clone(&self.vulkan_device),
            device: self.device.clone(),
            bindings: self.bindings.clone(),
            push_constant_size: self.push_constant_size,
            push_constant_stages: self.push_constant_stages,
            pipeline_state: self.pipeline_state.clone(),
            descriptor_pool_kind: self.descriptor_pool_kind,
            descriptor_sets_in_flight: self.descriptor_sets_in_flight,
            shared_pipeline: Arc::clone(&self.shared_pipeline),
            adding_up_what_it_tells: self.adding_up_what_it_tells.clone(),
            descriptor_pool,
            descriptor_sets,
            uniform_block_sizes: self.uniform_block_sizes.clone(),
            uniform_buffers_filled: Mutex::new(Default::default()),
            submissions_using_it: Default::default(),
            #[cfg(test)]
            rendering_scopes_begun: Default::default(),
        })
    }
}

impl KernelOverASharedPipeline for VulkanGraphicsKernel {
    fn sharing_the_pipeline_with_a_descriptor_ring_of_its_own(&self) -> Result<Self> {
        let inner = self
            .host_inner()
            .sharing_the_pipeline_with_a_descriptor_ring_of_its_own()?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    fn every_submission_using_it(&self) -> HostVulkanQueueSubmissionsSnapshot {
        self.host_inner()
            .submissions_using_it()
            .every_submission_using_it()
    }
}
