// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use rspirv_reflect::DescriptorType as RDescriptorType;

use crate::core::rhi::{
    GraphicsBindingKind, GraphicsBindingSpec, GraphicsKernelDescriptor, GraphicsShaderStage,
    GraphicsShaderStageFlags, GraphicsStage, reflect_spirv_without_what_rspirv_refuses,
    refuse_a_binding_the_shader_left_unnamed, refuse_a_descriptor_set_other_than_set_0,
    refuse_one_binding_name_that_identifies_two_slots,
    refuse_one_binding_slot_two_stages_size_differently,
    refuse_one_binding_slot_two_stages_spell_differently, resource_count_of_binding,
    storage_buffers_declared_never_written_in_set_0,
};
use crate::core::{Error, Result};
use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::{
    DescriptorsOfEachKind, KernelDescriptorPoolKind, ResourcesOneStageReads,
    VulkanShaderCapabilitySupport, VulkanTextureArraySupport,
};

use super::pipeline_state_conversions::graphics_stage_to_vk;

// ---- Validation + creation helpers --------------------------------------------

/// One binding as the kernel's stages declare it, merged over every stage.
struct BindingTheStagesDeclare {
    descriptor_type: RDescriptorType,
    stages: GraphicsShaderStageFlags,
    name: String,
    count: u32,
    /// Whether a stage declares it without decorating it as never written.
    written_by_a_stage: bool,
}

/// Validate the declaration against the shaders and return the specs with the
/// shader's own binding names adopted onto them, and whether any stage may
/// write each binding: a binding every stage that declares it decorates as
/// never written is not written by the shaders.
pub(super) fn validate_against_spirv(
    descriptor: &GraphicsKernelDescriptor<'_>,
    shader_capability_support: &VulkanShaderCapabilitySupport,
) -> Result<Vec<GraphicsBindingSpec>> {
    use std::collections::BTreeMap;

    let kernel_kind_label = format!("Graphics kernel '{}'", descriptor.label);
    let mut merged: BTreeMap<u32, BindingTheStagesDeclare> = BTreeMap::new();
    let mut spirv_push_size: u32 = 0;
    let mut spirv_push_stages = GraphicsShaderStageFlags::NONE;

    for stage in descriptor.stages {
        let stage_flag = stage_to_flag(stage.stage);
        let reflection = reflect_spirv_without_what_rspirv_refuses(stage.spv).map_err(|e| {
            Error::GpuError(format!(
                "Graphics kernel '{}': failed to reflect SPIR-V for {:?} stage: {e:?}",
                descriptor.label, stage.stage
            ))
        })?;
        shader_capability_support.refuse_a_shader_the_driver_cannot_serve(
            &kernel_kind_label,
            graphics_stage_to_vk(stage.stage),
            &reflection.0,
        )?;
        let sets = reflection.get_descriptor_sets().map_err(|e| {
            Error::GpuError(format!(
                "Graphics kernel '{}': failed to extract descriptor sets for {:?} stage: {e:?}",
                descriptor.label, stage.stage
            ))
        })?;
        refuse_a_descriptor_set_other_than_set_0(
            &kernel_kind_label,
            Some(stage.stage),
            sets.keys().copied(),
        )?;
        let never_written_by_this_stage =
            storage_buffers_declared_never_written_in_set_0(&reflection.0);
        if let Some(set0) = sets.get(&0) {
            for (&binding, info) in set0 {
                refuse_a_binding_the_shader_left_unnamed(
                    &kernel_kind_label,
                    stage.stage,
                    binding,
                    info.ty,
                    &info.name,
                )?;
                let count =
                    resource_count_of_binding(&kernel_kind_label, stage.stage, binding, info)?;
                let entry = merged.entry(binding).or_insert(BindingTheStagesDeclare {
                    descriptor_type: info.ty,
                    stages: GraphicsShaderStageFlags::NONE,
                    name: info.name.clone(),
                    count,
                    written_by_a_stage: false,
                });
                if entry.descriptor_type != info.ty {
                    return Err(Error::GpuError(format!(
                        "Graphics kernel '{}': binding {binding} type conflict — {:?} vs {:?} (in {:?})",
                        descriptor.label, entry.descriptor_type, info.ty, stage.stage
                    )));
                }
                refuse_one_binding_slot_two_stages_size_differently(
                    &kernel_kind_label,
                    stage.stage,
                    binding,
                    &entry.name,
                    entry.count,
                    count,
                )?;
                refuse_one_binding_slot_two_stages_spell_differently(
                    &kernel_kind_label,
                    stage.stage,
                    binding,
                    &entry.name,
                    &info.name,
                )?;
                entry.stages |= stage_flag;
                entry.written_by_a_stage |= !never_written_by_this_stage.contains(&binding);
            }
        }
        if let Some(info) = reflection.get_push_constant_range().map_err(|e| {
            Error::GpuError(format!(
                "Graphics kernel '{}': failed to read push-constant range for {:?} stage: {e:?}",
                descriptor.label, stage.stage
            ))
        })? {
            spirv_push_size = spirv_push_size.max(info.size);
            spirv_push_stages |= stage_flag;
        }
    }

    refuse_one_binding_name_that_identifies_two_slots(
        &kernel_kind_label,
        merged
            .iter()
            .map(|(&binding, declared)| (binding, declared.name.as_str())),
    )?;

    // Each declared binding must agree with merged shader declaration. The
    // shader's own name for the binding is adopted onto the returned spec —
    // that is what a by-name draw resolves against, and the shader is its
    // source of truth.
    let mut reconciled: Vec<GraphicsBindingSpec> = Vec::with_capacity(descriptor.bindings.len());
    for spec in descriptor.bindings {
        let merged_entry = merged.get(&spec.binding).ok_or_else(|| {
            Error::GpuError(format!(
                "Graphics kernel '{}': binding {} declared but missing in SPIR-V",
                descriptor.label, spec.binding
            ))
        })?;
        let expected = expected_spirv_type(spec.kind);
        if merged_entry.descriptor_type != expected {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {} declared {:?} ({:?}), but SPIR-V has {:?}",
                descriptor.label, spec.binding, spec.kind, expected, merged_entry.descriptor_type
            )));
        }
        if spec.count != merged_entry.count {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {} declared {} resources, but SPIR-V declares `{}` \
                 as {}",
                descriptor.label, spec.binding, spec.count, merged_entry.name, merged_entry.count
            )));
        }
        spec.refuse_an_array_of_a_kind_that_cannot_be_one(&kernel_kind_label)?;
        if let Some(declared_name) = spec.name.as_deref()
            && declared_name != merged_entry.name
        {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {} declared name `{}`, but SPIR-V names it `{}`",
                descriptor.label, spec.binding, declared_name, merged_entry.name
            )));
        }
        // Declared visibility must cover at least the SPIR-V's stages —
        // i.e., declared stages ⊇ shader stages. A binding consumed in
        // fragment but declared visible only to vertex would be a Vulkan
        // validation error at draw time; reject up front.
        if (merged_entry.stages.bits() & !spec.stages.bits()) != 0 {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {} stage visibility mismatch — declared {:?}, SPIR-V uses bits {:#b}",
                descriptor.label,
                spec.binding,
                spec.stages.bits(),
                merged_entry.stages.bits()
            )));
        }
        let mut adopted = spec.clone();
        adopted.name = Some(std::borrow::Cow::Owned(merged_entry.name.clone()));
        adopted.written_by_the_shaders = merged_entry.written_by_a_stage;
        reconciled.push(adopted);
    }

    // Conversely, every SPIR-V binding must be declared.
    for (&binding, declared) in &merged {
        if !descriptor.bindings.iter().any(|s| s.binding == binding) {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': SPIR-V declares binding {} ({:?}, name `{}`, stages {:#b}) but it is missing from the descriptor",
                descriptor.label,
                binding,
                declared.descriptor_type,
                declared.name,
                declared.stages.bits()
            )));
        }
    }

    // Push-constant size must match.
    if spirv_push_size != descriptor.push_constants.size {
        return Err(Error::GpuError(format!(
            "Graphics kernel '{}': push-constant size mismatch — SPIR-V has {} bytes (stages {:#b}), descriptor declares {} bytes",
            descriptor.label,
            spirv_push_size,
            spirv_push_stages.bits(),
            descriptor.push_constants.size
        )));
    }
    if spirv_push_size > 0
        && (spirv_push_stages.bits() & !descriptor.push_constants.stages.bits()) != 0
    {
        return Err(Error::GpuError(format!(
            "Graphics kernel '{}': push-constant stage visibility mismatch — declared {:#b}, SPIR-V uses {:#b}",
            descriptor.label,
            descriptor.push_constants.stages.bits(),
            spirv_push_stages.bits()
        )));
    }

    Ok(reconciled)
}

/// Refuse a kernel any of whose stages reads more descriptors of a kind than the
/// device lets one stage read, counting every element of an array, or indexes
/// an array of them non-uniformly on a device that does not serve it; and the
/// kind of pool that holds what the others read.
pub(super) fn refuse_texture_arrays_the_device_cannot_serve(
    descriptor: &GraphicsKernelDescriptor<'_>,
    bindings: &[GraphicsBindingSpec],
    support: &VulkanTextureArraySupport,
) -> Result<KernelDescriptorPoolKind> {
    let kernel_kind_label = format!("Graphics kernel '{}'", descriptor.label);
    let descriptors = descriptors_of_each_kind(bindings.iter());
    let what_a_stage_reads = |stage: &GraphicsStage<'_>| {
        let stage_flag = stage_to_flag(stage.stage);
        let read_by_the_stage = || {
            bindings
                .iter()
                .filter(|spec| spec.stages.contains(stage_flag))
        };
        let color_attachments = match stage.stage {
            GraphicsShaderStage::Fragment => {
                descriptor.pipeline_state.attachment_formats.color.len() as u32
            }
            GraphicsShaderStage::Vertex => 0,
        };
        // Saturating: a count past `u32::MAX` is refused as past every limit, never wrapped.
        ResourcesOneStageReads {
            descriptors: descriptors_of_each_kind(read_by_the_stage()),
            resources: read_by_the_stage()
                .map(|spec| spec.count)
                .fold(color_attachments, u32::saturating_add),
        }
    };
    let what_each_stage_reads: Vec<ResourcesOneStageReads> =
        descriptor.stages.iter().map(what_a_stage_reads).collect();
    let pool_kind = support.pool_kind_holding(&descriptors, &what_each_stage_reads);
    support.refuse_a_layout_the_device_cannot_hold(&kernel_kind_label, pool_kind, &descriptors)?;
    for (stage, reads) in descriptor.stages.iter().zip(what_each_stage_reads) {
        let reflection = reflect_spirv_without_what_rspirv_refuses(stage.spv).map_err(|e| {
            Error::GpuError(format!(
                "{kernel_kind_label}: failed to reflect SPIR-V for {:?} stage: {e:?}",
                stage.stage
            ))
        })?;
        support.refuse_a_stage_the_device_cannot_serve(
            &kernel_kind_label,
            graphics_stage_to_vk(stage.stage),
            pool_kind,
            reads,
            &reflection.0,
        )?;
    }
    Ok(pool_kind)
}

/// How many descriptors of each kind `bindings` hold.
fn descriptors_of_each_kind<'a>(
    bindings: impl Iterator<Item = &'a GraphicsBindingSpec>,
) -> DescriptorsOfEachKind {
    let mut held = DescriptorsOfEachKind::default();
    for spec in bindings {
        let of_its_kind = match spec.kind {
            GraphicsBindingKind::SampledTexture => &mut held.sampled_textures,
            GraphicsBindingKind::StorageBuffer => &mut held.storage_buffers,
            GraphicsBindingKind::UniformBuffer => &mut held.uniform_buffers,
            GraphicsBindingKind::StorageImage => &mut held.storage_images,
        };
        *of_its_kind = of_its_kind.saturating_add(spec.count);
    }
    held
}

fn stage_to_flag(stage: GraphicsShaderStage) -> GraphicsShaderStageFlags {
    match stage {
        GraphicsShaderStage::Vertex => GraphicsShaderStageFlags::VERTEX,
        GraphicsShaderStage::Fragment => GraphicsShaderStageFlags::FRAGMENT,
    }
}

fn expected_spirv_type(kind: GraphicsBindingKind) -> RDescriptorType {
    match kind {
        GraphicsBindingKind::StorageBuffer => RDescriptorType::STORAGE_BUFFER,
        GraphicsBindingKind::UniformBuffer => RDescriptorType::UNIFORM_BUFFER,
        GraphicsBindingKind::SampledTexture => RDescriptorType::COMBINED_IMAGE_SAMPLER,
        GraphicsBindingKind::StorageImage => RDescriptorType::STORAGE_IMAGE,
    }
}
