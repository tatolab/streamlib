// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The descriptor ring a graphics kernel draws through, its own over a
//! pipeline it may share with other kernels.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::GraphicsBindingSpec;

use super::PendingState;
use super::pipeline_creation::{allocate_descriptor_sets, create_descriptor_pool};

/// The descriptor sets one graphics kernel draws through, one per slot of its
/// ring, the pool they are allocated from and each slot's staged state.
pub(super) struct GraphicsKernelDescriptorRing {
    pub(super) descriptor_pool: vk::DescriptorPool,
    pub(super) descriptor_sets: Vec<vk::DescriptorSet>,
    pub(super) pending: Vec<PendingState>,
}

impl GraphicsKernelDescriptorRing {
    /// A pool for `bindings` with `descriptor_sets_in_flight` sets of
    /// `descriptor_set_layout` allocated from it; on failure the pool is
    /// destroyed.
    pub(super) fn allocate(
        device: &vulkanalia::Device,
        bindings: &[GraphicsBindingSpec],
        descriptor_set_layout: vk::DescriptorSetLayout,
        descriptor_sets_in_flight: u32,
    ) -> Result<Self> {
        let descriptor_pool = create_descriptor_pool(device, bindings, descriptor_sets_in_flight)?;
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
            pending: (0..descriptor_sets_in_flight)
                .map(|_| PendingState::new())
                .collect(),
        })
    }
}
