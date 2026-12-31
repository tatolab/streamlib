// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The descriptor sets a compute kernel dispatches through, its own over a
//! pipeline it may share with other kernels.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::ComputeBindingSpec;
use crate::vulkan::rhi::{HostVulkanQueueSubmissionsSnapshot, KernelOverASharedPipeline};

use super::pipeline_creation::{
    allocate_descriptor_sets, create_descriptor_pool, create_dispatch_slots,
};
use super::{
    COMPUTE_BATCH_DESCRIPTOR_SETS, ComputeDispatchSlot, PendingState, RECORDING_DESCRIPTOR_SETS,
    VulkanComputeKernel, VulkanComputeKernelInner,
};

/// The descriptor sets one compute kernel records and dispatches through, and
/// the pool they are allocated from.
pub(super) struct ComputeKernelDescriptorSets {
    pub(super) descriptor_pool: vk::DescriptorPool,
    pub(super) record_descriptor_set: vk::DescriptorSet,
    pub(super) batch_descriptor_sets: [vk::DescriptorSet; COMPUTE_BATCH_DESCRIPTOR_SETS],
    pub(super) dispatch_slots: Vec<ComputeDispatchSlot>,
}

impl ComputeKernelDescriptorSets {
    /// A pool for `bindings` with the set `record` writes, the batch
    /// descriptor sets and every dispatch slot allocated from it; on failure
    /// whatever was made is destroyed.
    pub(super) fn allocate(
        device: &vulkanalia::Device,
        bindings: &[ComputeBindingSpec],
        descriptor_set_layout: vk::DescriptorSetLayout,
        queue_family_index: u32,
    ) -> Result<Self> {
        let descriptor_pool = create_descriptor_pool(device, bindings)?;
        let destroy_the_pool = || unsafe { device.destroy_descriptor_pool(descriptor_pool, None) };
        // One set for `record`, then one per batched recording in flight.
        let [record_descriptor_set, batch_descriptor_sets @ ..] =
            allocate_descriptor_sets::<RECORDING_DESCRIPTOR_SETS>(
                device,
                descriptor_pool,
                descriptor_set_layout,
            )
            .inspect_err(|_| destroy_the_pool())?;
        let dispatch_slots = create_dispatch_slots(
            device,
            descriptor_pool,
            descriptor_set_layout,
            queue_family_index,
        )
        .inspect_err(|_| destroy_the_pool())?;
        Ok(Self {
            descriptor_pool,
            record_descriptor_set,
            batch_descriptor_sets,
            dispatch_slots,
        })
    }
}

impl VulkanComputeKernelInner {
    /// A kernel dispatching through this one's pipeline, with descriptor sets
    /// and dispatch slots of its own: its own batch descriptor sets, and the
    /// submissions that recorded it.
    fn sharing_the_pipeline_with_a_descriptor_ring_of_its_own(&self) -> Result<Self> {
        let ComputeKernelDescriptorSets {
            descriptor_pool,
            record_descriptor_set,
            batch_descriptor_sets,
            dispatch_slots,
        } = ComputeKernelDescriptorSets::allocate(
            &self.device,
            &self.bindings,
            self.shared_pipeline.descriptor_set_layout,
            self.vulkan_device.queue_family_index(),
        )?;
        Ok(Self {
            label: self.label.clone(),
            vulkan_device: Arc::clone(&self.vulkan_device),
            device: self.device.clone(),
            queue: self.queue,
            bindings: self.bindings.clone(),
            push_constant_size: self.push_constant_size,
            shared_pipeline: Arc::clone(&self.shared_pipeline),
            counting_rays: self.counting_rays.clone(),
            descriptor_pool,
            record_descriptor_set,
            batch_descriptor_sets,
            dispatch_slots: dispatch_slots.into_iter().map(Mutex::new).collect(),
            next_dispatch_slot: AtomicUsize::new(0),
            immutable_sampler_bindings: self.immutable_sampler_bindings.clone(),
            pending: Mutex::new(PendingState::default()),
            submissions_using_it: Default::default(),
        })
    }
}

impl KernelOverASharedPipeline for VulkanComputeKernel {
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
