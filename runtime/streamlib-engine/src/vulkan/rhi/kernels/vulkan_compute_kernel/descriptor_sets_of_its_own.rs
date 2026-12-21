// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The descriptor sets a compute kernel dispatches through, its own over a
//! pipeline it may share with other kernels.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::ComputeBindingSpec;

use super::pipeline_creation::{
    allocate_descriptor_sets, create_descriptor_pool, create_dispatch_slots,
};
use super::{COMPUTE_BATCH_DESCRIPTOR_SETS, ComputeDispatchSlot, RECORDING_DESCRIPTOR_SETS};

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
