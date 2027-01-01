// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The second pipeline of a compute kernel that traces rays inline, which counts them, built once
//! a recording that counts first records the kernel.

use std::ffi::CString;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::{
    ComputeBindingKind, ComputeKernelDescriptor, ShaderSpecializationConstant,
    spirv_counting_the_rays_it_traces,
};
use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::kernels::pipeline_counting_in_its_shader::{
    PassCountingInItsShader, PipelineCountingInItsShader,
};

use super::VulkanComputeKernelInner;
use super::pipeline_creation::{
    create_compute_pipeline_with_cache, create_pipeline_layout, create_shader_module,
};

/// What the pipeline counting a kernel's rays is built from, and that pipeline once it is. Shared
/// by every kernel over the kernel's own pipeline.
pub(super) struct PipelineCountingRaysOnceBuilt {
    device: Arc<HostVulkanDevice>,
    label: String,
    spirv: Vec<u32>,
    entry_point: CString,
    specialization_constants: Vec<ShaderSpecializationConstant>,
    push_constant_size: u32,
    pipeline_cache_directory_of_its_project: Option<PathBuf>,
    /// `None` within for a shader that can't be made to count.
    built: OnceLock<Option<PipelineCountingInItsShader>>,
}

impl PipelineCountingRaysOnceBuilt {
    /// What `descriptor`'s kernel counts its rays by, where it can trace any.
    pub(super) fn of(
        device: &Arc<HostVulkanDevice>,
        descriptor: &ComputeKernelDescriptor<'_>,
        spirv: Vec<u32>,
        entry_point: CString,
        pipeline_cache_directory_of_its_project: Option<PathBuf>,
    ) -> Option<Arc<Self>> {
        descriptor
            .bindings
            .iter()
            .any(|spec| spec.kind == ComputeBindingKind::AccelerationStructure)
            .then(|| {
                Arc::new(Self {
                    device: Arc::clone(device),
                    label: format!("{}, counting its rays", descriptor.label),
                    spirv,
                    entry_point,
                    specialization_constants: descriptor.specialization_constants.to_vec(),
                    push_constant_size: descriptor.push_constant_size,
                    pipeline_cache_directory_of_its_project,
                    built: OnceLock::new(),
                })
            })
    }

    fn build(
        &self,
        set_layout_of_the_kernel: vk::DescriptorSetLayout,
    ) -> Result<Option<PipelineCountingInItsShader>> {
        let Some(counting) = spirv_counting_the_rays_it_traces(&self.spirv) else {
            return Ok(None);
        };
        let device = self.device.device();
        PipelineCountingInItsShader::build(
            &self.device,
            set_layout_of_the_kernel,
            |set_layouts| create_pipeline_layout(device, set_layouts, self.push_constant_size),
            |pipeline_layout| {
                let shader_module = create_shader_module(device, &counting, &self.label)?;
                let bytes: Vec<u8> = counting
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect();
                let pipeline = create_compute_pipeline_with_cache(
                    device,
                    shader_module,
                    pipeline_layout,
                    &bytes,
                    &self.entry_point,
                    &self.specialization_constants,
                    &self.label,
                    self.pipeline_cache_directory_of_its_project.as_deref(),
                );
                unsafe { device.destroy_shader_module(shader_module, None) };
                pipeline
            },
        )
        .map(Some)
    }
}

impl VulkanComputeKernelInner {
    /// The kernel recorded so that it counts its rays in the number `byte_offset_of_the_count`
    /// bytes into the buffer of `descriptor_set`. `None` for a kernel that traces none, or whose
    /// shader can't be made to count. The first call builds the pipeline that counts.
    pub(crate) fn counting_its_rays_in(
        &self,
        descriptor_set: vk::DescriptorSet,
        byte_offset_of_the_count: u32,
    ) -> Option<PassCountingInItsShader> {
        let once_built = self.counting_rays.as_ref()?;
        let built = once_built.built.get_or_init(|| {
            once_built
                .build(self.shared_pipeline.descriptor_set_layout)
                .unwrap_or_else(|refusal| {
                    tracing::warn!(kernel = %self.label, %refusal, "a recording lacks the rays a kernel traces");
                    None
                })
        });
        Some(
            built
                .as_ref()?
                .counting_in(descriptor_set, byte_offset_of_the_count),
        )
    }
}
