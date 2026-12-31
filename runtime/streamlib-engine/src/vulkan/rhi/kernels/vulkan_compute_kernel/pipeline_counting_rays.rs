// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The second pipeline of a compute kernel that traces rays inline, which counts them, built once
//! a recording that counts first records the kernel.

use std::ffi::CString;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{
    BINDING_OF_THE_RAY_COUNT, ComputeBindingKind, ComputeKernelDescriptor,
    ShaderSpecializationConstant, spirv_counting_the_rays_it_traces,
};
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanDevice;

use super::VulkanComputeKernelInner;
use super::pipeline_creation::{
    create_compute_pipeline_with_cache, create_pipeline_layout, create_shader_module,
};

/// The layout of the descriptor set a pipeline counts its rays through: the number they are counted
/// in, at the offset the set is bound with.
pub(crate) fn create_the_set_layout_of_a_ray_count(
    device: &vulkanalia::Device,
) -> Result<vk::DescriptorSetLayout> {
    let binding = vk::DescriptorSetLayoutBinding::builder()
        .binding(BINDING_OF_THE_RAY_COUNT)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER_DYNAMIC)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::COMPUTE);
    let bindings = [binding];
    let info = vk::DescriptorSetLayoutCreateInfo::builder().bindings(&bindings);
    unsafe { device.create_descriptor_set_layout(&info, None) }.map_err(|e| {
        Error::GpuError(format!(
            "failed to create the set layout of a ray count: {e}"
        ))
    })
}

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
    built: OnceLock<Option<PipelineCountingRays>>,
}

/// The pipeline that counts, and the set layout its pipeline layout holds beside the kernel's own,
/// which has to outlive every pipeline built from that layout.
struct PipelineCountingRays {
    through: PipelineRecordedThrough,
    set_layout_of_the_count: vk::DescriptorSetLayout,
}

/// A pipeline a kernel is recorded through, and its layout.
#[derive(Clone, Copy)]
pub(super) struct PipelineRecordedThrough {
    pub(super) pipeline: vk::Pipeline,
    pub(super) pipeline_layout: vk::PipelineLayout,
}

/// A pass recorded through the pipeline counting its rays, and the number it counts them in.
#[derive(Clone, Copy)]
pub(crate) struct PassCountingItsRays {
    pub(super) through: PipelineRecordedThrough,
    pub(super) descriptor_set: vk::DescriptorSet,
    pub(super) byte_offset_of_the_count: u32,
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
    ) -> Result<Option<PipelineCountingRays>> {
        let Some(counting) = spirv_counting_the_rays_it_traces(&self.spirv) else {
            return Ok(None);
        };
        let device = self.device.device();
        let set_layout_of_the_count = create_the_set_layout_of_a_ray_count(device)?;
        match self.build_over(
            &counting,
            &[set_layout_of_the_kernel, set_layout_of_the_count],
        ) {
            Ok(through) => Ok(Some(PipelineCountingRays {
                through,
                set_layout_of_the_count,
            })),
            Err(refusal) => {
                unsafe { device.destroy_descriptor_set_layout(set_layout_of_the_count, None) };
                Err(refusal)
            }
        }
    }

    fn build_over(
        &self,
        counting: &[u32],
        set_layouts: &[vk::DescriptorSetLayout],
    ) -> Result<PipelineRecordedThrough> {
        let device = self.device.device();
        let pipeline_layout = create_pipeline_layout(device, set_layouts, self.push_constant_size)?;
        let pipeline =
            create_shader_module(device, counting, &self.label).and_then(|shader_module| {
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
            });
        match pipeline {
            Ok(pipeline) => Ok(PipelineRecordedThrough {
                pipeline,
                pipeline_layout,
            }),
            Err(refusal) => {
                unsafe { device.destroy_pipeline_layout(pipeline_layout, None) };
                Err(refusal)
            }
        }
    }
}

impl Drop for PipelineCountingRaysOnceBuilt {
    fn drop(&mut self) {
        if let Some(Some(built)) = self.built.get() {
            let device = self.device.device();
            unsafe {
                device.destroy_pipeline(built.through.pipeline, None);
                device.destroy_pipeline_layout(built.through.pipeline_layout, None);
                device.destroy_descriptor_set_layout(built.set_layout_of_the_count, None);
            }
        }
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
    ) -> Option<PassCountingItsRays> {
        let once_built = self.counting_rays.as_ref()?;
        let built = once_built.built.get_or_init(|| {
            once_built
                .build(self.shared_pipeline.descriptor_set_layout)
                .unwrap_or_else(|refusal| {
                    tracing::warn!(kernel = %self.label, %refusal, "a recording lacks the rays a kernel traces");
                    None
                })
        });
        Some(PassCountingItsRays {
            through: built.as_ref()?.through,
            descriptor_set,
            byte_offset_of_the_count,
        })
    }
}
