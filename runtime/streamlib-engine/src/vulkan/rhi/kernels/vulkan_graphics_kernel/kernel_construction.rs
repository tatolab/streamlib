// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;

use crate::core::rhi::{GraphicsBindingKind, GraphicsKernelDescriptor, GraphicsShaderStage};
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::kernels::vulkan_kernel_samplers::{
    SamplerOfABinding, VulkanKernelSamplers, refuse_samplers_the_kernel_cannot_take,
};

use super::VulkanGraphicsKernelInner;
use super::descriptor_ring_of_its_own::GraphicsKernelDescriptorRing;
use crate::vulkan::rhi::kernels::kernel_pipeline_shared_by_its_descriptor_rings::KernelPipelineSharedByItsDescriptorRings;

use super::pipeline_adding_up_what_it_tells::{
    PipelineAddingUpWhatItTellsOnceBuilt, StagePrintingNothing,
};
use super::pipeline_creation::{
    create_descriptor_set_layout, create_graphics_pipeline_with_cache, create_pipeline_layout,
    create_shader_modules, destroy_shader_modules,
};
use super::pipeline_state_conversions::shader_stage_flags_to_vk;
use super::spirv_validation::{
    refuse_texture_arrays_the_device_cannot_serve, validate_against_spirv,
};

impl VulkanGraphicsKernelInner {
    /// Create a new graphics kernel from a multi-stage SPIR-V set + binding
    /// declaration + pipeline state.
    ///
    /// Reflects every stage's SPIR-V via `rspirv-reflect`, validates that the
    /// declared `bindings` match the merged shader declaration, and rejects
    /// any mismatch before allocating Vulkan objects.
    pub(crate) fn new(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &GraphicsKernelDescriptor<'_>,
    ) -> Result<Self> {
        Self::new_caching_its_pipeline_in(vulkan_device, descriptor, None)
    }

    /// [`Self::new`], keeping the pipeline's on-disk cache in the project's
    /// `pipeline_cache_directory_of_its_project` when one is given.
    pub(crate) fn new_caching_its_pipeline_in(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &GraphicsKernelDescriptor<'_>,
        pipeline_cache_directory_of_its_project: Option<&Path>,
    ) -> Result<Self> {
        if descriptor.descriptor_sets_in_flight == 0 {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': descriptor_sets_in_flight must be ≥ 1",
                descriptor.label
            )));
        }
        if descriptor.stages.is_empty() {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': no shader stages provided",
                descriptor.label
            )));
        }
        // Today only Vertex + Fragment are supported; reject any other stage
        // up front so the descriptor stays open-shape.
        for stage in descriptor.stages {
            match stage.stage {
                GraphicsShaderStage::Vertex | GraphicsShaderStage::Fragment => {}
            }
        }
        // Require exactly one Vertex stage.
        let vertex_count = descriptor
            .stages
            .iter()
            .filter(|s| s.stage == GraphicsShaderStage::Vertex)
            .count();
        if vertex_count != 1 {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': expected exactly 1 Vertex stage, got {vertex_count}",
                descriptor.label
            )));
        }
        // Fragment is optional in Vulkan but every consumer in tree uses one;
        // require it for the v1 surface to keep the contract simple.
        let fragment_count = descriptor
            .stages
            .iter()
            .filter(|s| s.stage == GraphicsShaderStage::Fragment)
            .count();
        if fragment_count != 1 {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': expected exactly 1 Fragment stage, got {fragment_count}",
                descriptor.label
            )));
        }

        let reconciled_bindings =
            validate_against_spirv(descriptor, vulkan_device.shader_capability_support())?;
        let descriptor_pool_kind = refuse_texture_arrays_the_device_cannot_serve(
            descriptor,
            &reconciled_bindings,
            vulkan_device.texture_array_support(),
        )?;
        refuse_samplers_the_kernel_cannot_take(
            &format!("Graphics kernel '{}'", descriptor.label),
            reconciled_bindings.iter().map(|spec| SamplerOfABinding {
                binding: spec.binding,
                samples_a_texture: spec.kind == GraphicsBindingKind::SampledTexture,
                sampler: spec.sampler,
            }),
            vulkan_device.sampler_anisotropy_limit(),
        )?;

        let device = vulkan_device.device();

        let printing_nothing: Vec<_> = descriptor
            .stages
            .iter()
            .map(StagePrintingNothing::of)
            .collect();
        let stages: Vec<_> = printing_nothing
            .iter()
            .map(StagePrintingNothing::as_a_stage)
            .collect();

        // ---- Vulkan objects -----------------------------------------------------
        // Strict creation order with staged cleanup on each error edge so we
        // never leak partial state.
        let shader_modules = create_shader_modules(device, &stages, descriptor.label)?;

        let descriptor_set_layout =
            match create_descriptor_set_layout(device, descriptor.bindings, descriptor_pool_kind) {
                Ok(l) => l,
                Err(e) => {
                    destroy_shader_modules(device, &shader_modules);
                    return Err(e);
                }
            };

        let pipeline_layout = match create_pipeline_layout(
            device,
            &[descriptor_set_layout],
            descriptor.push_constants,
        ) {
            Ok(l) => l,
            Err(e) => {
                unsafe { device.destroy_descriptor_set_layout(descriptor_set_layout, None) };
                destroy_shader_modules(device, &shader_modules);
                return Err(e);
            }
        };

        let pipeline = match create_graphics_pipeline_with_cache(
            device,
            &shader_modules,
            &stages,
            pipeline_layout,
            &descriptor.pipeline_state,
            descriptor.label,
            pipeline_cache_directory_of_its_project,
            vulkan_device.shades_tiles_at_rates_of_their_own(),
        ) {
            Ok(p) => p,
            Err(e) => {
                unsafe {
                    device.destroy_pipeline_layout(pipeline_layout, None);
                    device.destroy_descriptor_set_layout(descriptor_set_layout, None);
                }
                destroy_shader_modules(device, &shader_modules);
                return Err(e);
            }
        };

        // Shader modules are no longer needed after pipeline creation.
        destroy_shader_modules(device, &shader_modules);
        // From here every error drops the shared pipeline, which destroys it.
        let shared_pipeline = Arc::new(KernelPipelineSharedByItsDescriptorRings {
            device: Arc::clone(vulkan_device),
            pipeline,
            pipeline_layout,
            descriptor_set_layout,
            shader_module: None,
            samplers: VulkanKernelSamplers::new(
                device.clone(),
                format!("Graphics kernel '{}'", descriptor.label),
            ),
        });

        let mut uniform_block_sizes = BTreeMap::new();
        for stage in descriptor.stages {
            for (binding, size) in
                crate::core::rhi::uniform_block_sizes::uniform_block_sizes(stage.spv)?
            {
                let held = uniform_block_sizes.entry(binding).or_insert(0);
                *held = size.max(*held);
            }
        }
        let GraphicsKernelDescriptorRing {
            descriptor_pool,
            descriptor_sets,
        } = GraphicsKernelDescriptorRing::allocate(
            device,
            descriptor.bindings,
            descriptor_set_layout,
            descriptor_pool_kind,
            descriptor.descriptor_sets_in_flight,
        )?;

        Ok(Self {
            label: descriptor.label.to_string(),
            vulkan_device: Arc::clone(vulkan_device),
            device: device.clone(),
            bindings: reconciled_bindings,
            push_constant_size: descriptor.push_constants.size,
            push_constant_stages: shader_stage_flags_to_vk(descriptor.push_constants.stages),
            pipeline_state: descriptor.pipeline_state.clone(),
            descriptor_pool_kind,
            descriptor_sets_in_flight: descriptor.descriptor_sets_in_flight,
            adding_up_what_it_tells: PipelineAddingUpWhatItTellsOnceBuilt::of(
                vulkan_device,
                &shared_pipeline,
                descriptor,
                &printing_nothing,
                pipeline_cache_directory_of_its_project,
            ),
            shared_pipeline,
            descriptor_pool,
            descriptor_sets,
            uniform_block_sizes,
            uniform_buffers_filled: Mutex::new(HashMap::new()),
            submissions_using_it: Default::default(),
            #[cfg(test)]
            rendering_scopes_begun: Default::default(),
        })
    }
}
