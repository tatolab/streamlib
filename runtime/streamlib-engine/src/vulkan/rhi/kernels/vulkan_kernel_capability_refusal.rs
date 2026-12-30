// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The refusals a kernel constructor raises for a capability the device's
//! driver does not serve — the ray-tracing tier, subgroup operations, 8-bit,
//! 16-bit and 64-bit numbers, and arrays of textures.

use rspirv_reflect::rspirv;
use rspirv_reflect::rspirv::dr::Operand;
use rspirv_reflect::spirv::{Capability, Op};
use vulkanalia::vk;
use vulkanalia::vk::HasBuilder;

use crate::core::{Error, Result};

/// The 8-bit, 16-bit and 64-bit numbers a device's shaders may use, each enabled
/// where the driver serves it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ShaderNumberWidthSupport {
    pub(crate) float16: bool,
    pub(crate) int16: bool,
    pub(crate) float64: bool,
    pub(crate) int64: bool,
    pub(crate) int8: bool,
}

impl ShaderNumberWidthSupport {
    pub(crate) fn of_the_physical_device(
        instance: &vulkanalia::Instance,
        physical_device: vk::PhysicalDevice,
    ) -> Self {
        use vulkanalia::prelude::v1_4::InstanceV1_1;
        let mut float16_int8 = vk::PhysicalDeviceShaderFloat16Int8Features::builder().build();
        let mut features2 = vk::PhysicalDeviceFeatures2::builder()
            .push_next(&mut float16_int8)
            .build();
        unsafe { instance.get_physical_device_features2(physical_device, &mut features2) };
        Self {
            float16: float16_int8.shader_float16 == vk::TRUE,
            int16: features2.features.shader_int16 == vk::TRUE,
            float64: features2.features.shader_float64 == vk::TRUE,
            int64: features2.features.shader_int64 == vk::TRUE,
            int8: float16_int8.shader_int8 == vk::TRUE,
        }
    }

    /// The numbers `shader_module` declares and this device does not serve,
    /// each as its SPIR-V capability and what it stands for.
    fn unserved_numbers_a_spirv_module_declares(
        self,
        shader_module: &rspirv::dr::Module,
    ) -> Vec<&'static str> {
        [
            (self.float16, Capability::Float16, "16-bit floats (Float16)"),
            (self.int16, Capability::Int16, "16-bit integers (Int16)"),
            (self.float64, Capability::Float64, "64-bit floats (Float64)"),
            (self.int64, Capability::Int64, "64-bit integers (Int64)"),
            (self.int8, Capability::Int8, "8-bit integers (Int8)"),
        ]
        .into_iter()
        .filter(|&(served, capability, _)| {
            !served && a_spirv_module_declares(shader_module, capability)
        })
        .map(|(_, _, described)| described)
        .collect()
    }
}

/// What one device's driver serves of the capabilities a shader of any kernel
/// may declare, read once at device construction.
#[derive(Debug, Clone)]
pub(crate) struct VulkanShaderCapabilitySupport {
    pub(crate) driver_name: String,
    pub(crate) subgroup_operation_stages: vk::ShaderStageFlags,
    pub(crate) subgroup_operations: vk::SubgroupFeatureFlags,
    pub(crate) number_widths: ShaderNumberWidthSupport,
    /// Whether a shader of any stage may trace rays inline (`RayQueryKHR`).
    pub(crate) ray_queries: bool,
}

impl VulkanShaderCapabilitySupport {
    /// Refuse a shader stage that declares numbers or subgroup operations this
    /// driver does not serve, or subgroup operations in a stage it serves none
    /// in, naming the driver and what is missing.
    pub(crate) fn refuse_a_shader_the_driver_cannot_serve(
        &self,
        kernel_kind_label: &str,
        stage: vk::ShaderStageFlags,
        shader_module: &rspirv::dr::Module,
    ) -> Result<()> {
        let unserved_numbers = self
            .number_widths
            .unserved_numbers_a_spirv_module_declares(shader_module);
        if !unserved_numbers.is_empty() {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage uses {}, which the {} driver does not \
                 serve on this device",
                unserved_numbers.join(" and "),
                self.driver_name
            )));
        }
        if !self.ray_queries && a_spirv_module_declares(shader_module, Capability::RayQueryKHR) {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage traces rays inline (RayQueryKHR), which \
                 the {} driver does not serve on this device",
                self.driver_name
            )));
        }
        let required = subgroup_operations_a_spirv_module_declares(shader_module);
        if required.is_empty() {
            return Ok(());
        }
        if !self.subgroup_operation_stages.contains(stage) {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage uses subgroup operations ({required:?}), \
                 and the {} driver serves subgroup operations only in {:?} stages",
                self.driver_name, self.subgroup_operation_stages
            )));
        }
        let unserved = required.difference(self.subgroup_operations);
        if !unserved.is_empty() {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage uses subgroup operations ({unserved:?}) \
                 the {} driver does not serve on this device",
                self.driver_name
            )));
        }
        Ok(())
    }

    /// A driver serving every number and subgroup operation in every stage, for
    /// tests that validate a kernel without a device.
    #[cfg(test)]
    pub(crate) fn serving_every_capability_in_every_stage() -> Self {
        Self {
            driver_name: "every-capability test driver".to_string(),
            subgroup_operation_stages: vk::ShaderStageFlags::ALL,
            subgroup_operations: vk::SubgroupFeatureFlags::all(),
            number_widths: ShaderNumberWidthSupport {
                float16: true,
                int16: true,
                float64: true,
                int64: true,
                int8: true,
            },
            ray_queries: true,
        }
    }
}

/// What one device serves of arrays of sampled textures, read once at device
/// construction: whether a shader may index one with a value that differs
/// between the invocations of one draw, and how many sampled textures one
/// stage and one pipeline layout may hold.
#[derive(Debug, Clone)]
pub(crate) struct VulkanTextureArraySupport {
    pub(crate) driver_name: String,
    /// `shaderSampledImageArrayNonUniformIndexing`, enabled where served.
    pub(crate) non_uniform_indexing: bool,
    /// `shaderSampledImageArrayDynamicIndexing`, enabled where served.
    pub(crate) dynamic_indexing: bool,
    /// What a kernel's descriptor sets hold from an ordinary pool.
    pub(crate) in_an_ordinary_pool: VulkanDescriptorLimits,
    /// What they hold from an update-after-bind pool: as many or more. A
    /// driver may put such sets elsewhere, as MoltenVK's argument buffers hold
    /// a thousand samplers where an ordinary set holds eighty.
    pub(crate) in_an_update_after_bind_pool: VulkanDescriptorLimits,
}

/// Descriptors of each kind a graphics kernel binds, each element of an array
/// counted: what a stage or a layout holds, or the most it may.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DescriptorsOfEachKind {
    /// As a limit, the lower of the sampled images and the samplers: a combined
    /// image sampler counts against both.
    pub(crate) sampled_textures: u32,
    pub(crate) storage_buffers: u32,
    pub(crate) uniform_buffers: u32,
    pub(crate) storage_images: u32,
}

impl DescriptorsOfEachKind {
    /// The first kind these hold more of than `most`, with how many they hold
    /// and the most of it.
    fn first_kind_past(&self, most: &Self) -> Option<(&'static str, u32, u32)> {
        [
            (
                "sampled textures",
                self.sampled_textures,
                most.sampled_textures,
            ),
            (
                "storage buffers",
                self.storage_buffers,
                most.storage_buffers,
            ),
            (
                "uniform buffers",
                self.uniform_buffers,
                most.uniform_buffers,
            ),
            ("storage images", self.storage_images, most.storage_images),
        ]
        .into_iter()
        .find(|&(_, held, most)| held > most)
    }
}

/// The descriptors one kernel may hold, in sets from one kind of pool.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VulkanDescriptorLimits {
    pub(crate) most_per_stage: DescriptorsOfEachKind,
    pub(crate) most_per_layout: DescriptorsOfEachKind,
    /// Every descriptor one stage reads, and the color attachments of a
    /// fragment stage.
    pub(crate) most_resources_per_stage: u32,
}

/// The kind of pool a kernel's descriptor sets come from, which its set layout
/// names too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KernelDescriptorPoolKind {
    Ordinary,
    /// `UPDATE_AFTER_BIND_POOL`, for its higher limits alone: no binding is
    /// written while a submission reads it.
    UpdateAfterBind,
}

impl KernelDescriptorPoolKind {
    pub(crate) fn set_layout_flags(self) -> vk::DescriptorSetLayoutCreateFlags {
        match self {
            Self::Ordinary => vk::DescriptorSetLayoutCreateFlags::empty(),
            Self::UpdateAfterBind => vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL,
        }
    }

    pub(crate) fn pool_flags(self) -> vk::DescriptorPoolCreateFlags {
        match self {
            Self::Ordinary => vk::DescriptorPoolCreateFlags::empty(),
            Self::UpdateAfterBind => vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND,
        }
    }
}

/// What one kernel stage reads, counted as the device's limits count it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResourcesOneStageReads {
    pub(crate) descriptors: DescriptorsOfEachKind,
    /// Every descriptor, each element counted, plus a fragment stage's color
    /// attachments.
    pub(crate) resources: u32,
}

impl VulkanTextureArraySupport {
    /// What `physical_device` serves of arrays of sampled textures: a graphics
    /// kernel may read one, each fragment picking its own element (a
    /// material's texture by its index), which takes
    /// `shaderSampledImageArrayNonUniformIndexing` (core 1.2). A device
    /// without it still runs every kernel that indexes no array per fragment.
    pub(crate) fn of_the_physical_device(
        instance: &vulkanalia::Instance,
        physical_device: vk::PhysicalDevice,
        limits: &vk::PhysicalDeviceLimits,
        driver_name: &str,
    ) -> Self {
        use vulkanalia::prelude::v1_4::InstanceV1_1;
        let mut after_bind = vk::PhysicalDeviceDescriptorIndexingProperties::builder().build();
        let mut properties2 = vk::PhysicalDeviceProperties2::builder()
            .push_next(&mut after_bind)
            .build();
        unsafe { instance.get_physical_device_properties2(physical_device, &mut properties2) };
        let mut served = vk::PhysicalDeviceDescriptorIndexingFeatures::builder().build();
        let mut features2 = vk::PhysicalDeviceFeatures2::builder()
            .push_next(&mut served)
            .build();
        unsafe { instance.get_physical_device_features2(physical_device, &mut features2) };
        Self {
            driver_name: driver_name.to_string(),
            non_uniform_indexing: served.shader_sampled_image_array_non_uniform_indexing
                == vk::TRUE,
            dynamic_indexing: features2
                .features
                .shader_sampled_image_array_dynamic_indexing
                == vk::TRUE,
            in_an_ordinary_pool: VulkanDescriptorLimits {
                most_per_stage: DescriptorsOfEachKind {
                    sampled_textures: limits
                        .max_per_stage_descriptor_sampled_images
                        .min(limits.max_per_stage_descriptor_samplers),
                    storage_buffers: limits.max_per_stage_descriptor_storage_buffers,
                    uniform_buffers: limits.max_per_stage_descriptor_uniform_buffers,
                    storage_images: limits.max_per_stage_descriptor_storage_images,
                },
                most_per_layout: DescriptorsOfEachKind {
                    sampled_textures: limits
                        .max_descriptor_set_sampled_images
                        .min(limits.max_descriptor_set_samplers),
                    storage_buffers: limits.max_descriptor_set_storage_buffers,
                    uniform_buffers: limits.max_descriptor_set_uniform_buffers,
                    storage_images: limits.max_descriptor_set_storage_images,
                },
                most_resources_per_stage: limits.max_per_stage_resources,
            },
            in_an_update_after_bind_pool: VulkanDescriptorLimits {
                most_per_stage: DescriptorsOfEachKind {
                    sampled_textures: after_bind
                        .max_per_stage_descriptor_update_after_bind_sampled_images
                        .min(after_bind.max_per_stage_descriptor_update_after_bind_samplers),
                    storage_buffers: after_bind
                        .max_per_stage_descriptor_update_after_bind_storage_buffers,
                    uniform_buffers: after_bind
                        .max_per_stage_descriptor_update_after_bind_uniform_buffers,
                    storage_images: after_bind
                        .max_per_stage_descriptor_update_after_bind_storage_images,
                },
                most_per_layout: DescriptorsOfEachKind {
                    sampled_textures: after_bind
                        .max_descriptor_set_update_after_bind_sampled_images
                        .min(after_bind.max_descriptor_set_update_after_bind_samplers),
                    storage_buffers: after_bind
                        .max_descriptor_set_update_after_bind_storage_buffers,
                    uniform_buffers: after_bind
                        .max_descriptor_set_update_after_bind_uniform_buffers,
                    storage_images: after_bind.max_descriptor_set_update_after_bind_storage_images,
                },
                most_resources_per_stage: after_bind.max_per_stage_update_after_bind_resources,
            },
        }
    }

    /// The pool a kernel's descriptor sets come from: an ordinary one where it
    /// holds a layout of `descriptors` whose stages read `stages`, and one
    /// for updates after binding otherwise.
    pub(crate) fn pool_kind_holding(
        &self,
        descriptors: &DescriptorsOfEachKind,
        stages: &[ResourcesOneStageReads],
    ) -> KernelDescriptorPoolKind {
        let limits = &self.in_an_ordinary_pool;
        let held = descriptors
            .first_kind_past(&limits.most_per_layout)
            .is_none()
            && stages.iter().all(|reads| {
                reads
                    .descriptors
                    .first_kind_past(&limits.most_per_stage)
                    .is_none()
                    && reads.resources <= limits.most_resources_per_stage
            });
        if held {
            KernelDescriptorPoolKind::Ordinary
        } else {
            KernelDescriptorPoolKind::UpdateAfterBind
        }
    }

    fn limits_of(&self, pool_kind: KernelDescriptorPoolKind) -> &VulkanDescriptorLimits {
        match pool_kind {
            KernelDescriptorPoolKind::Ordinary => &self.in_an_ordinary_pool,
            KernelDescriptorPoolKind::UpdateAfterBind => &self.in_an_update_after_bind_pool,
        }
    }

    /// The descriptor-indexing features to enable at device creation: the
    /// non-uniform indexing this device serves, and nothing else.
    pub(crate) fn descriptor_indexing_features_to_enable(
        &self,
    ) -> vk::PhysicalDeviceDescriptorIndexingFeatures {
        vk::PhysicalDeviceDescriptorIndexingFeatures::builder()
            .shader_sampled_image_array_non_uniform_indexing(self.non_uniform_indexing)
            .build()
    }

    /// Refuse a kernel whose pipeline layout holds more descriptors of
    /// one kind, counting every element of an array, than the device lets one layout
    /// hold from a pool of `pool_kind`.
    pub(crate) fn refuse_a_layout_the_device_cannot_hold(
        &self,
        kernel_kind_label: &str,
        pool_kind: KernelDescriptorPoolKind,
        descriptors: &DescriptorsOfEachKind,
    ) -> Result<()> {
        let limits = self.limits_of(pool_kind);
        if let Some((kind, held, most)) = descriptors.first_kind_past(&limits.most_per_layout) {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its bindings hold {held} {kind}, \
                 counting each element of an array, and the {} driver lets one pipeline layout \
                 hold {most}",
                self.driver_name
            )));
        }
        Ok(())
    }

    /// Refuse a kernel stage that reads more descriptors of one kind, or more
    /// resources of every kind, than the device lets one stage read from sets
    /// of a pool of `pool_kind`, or that indexes an array of textures
    /// dynamically or non-uniformly on a device that does not serve it.
    pub(crate) fn refuse_a_stage_the_device_cannot_serve(
        &self,
        kernel_kind_label: &str,
        stage: vk::ShaderStageFlags,
        pool_kind: KernelDescriptorPoolKind,
        reads: ResourcesOneStageReads,
        shader_module: &rspirv::dr::Module,
    ) -> Result<()> {
        let ResourcesOneStageReads {
            descriptors,
            resources,
        } = reads;
        let limits = self.limits_of(pool_kind);
        if resources > limits.most_resources_per_stage {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage reads {resources} resources, counting \
                 each element of an array and each color attachment, and the {} driver lets one \
                 stage read {}",
                self.driver_name, limits.most_resources_per_stage
            )));
        }
        if !self.dynamic_indexing
            && a_spirv_module_declares(shader_module, Capability::SampledImageArrayDynamicIndexing)
        {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage indexes an array of textures with a \
                 value it computes, which the {} driver does not serve on this device",
                self.driver_name
            )));
        }
        if let Some((kind, read, most)) = descriptors.first_kind_past(&limits.most_per_stage) {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage reads {read} {kind}, counting each \
                 element of an array, and the {} driver lets one stage read {most}",
                self.driver_name
            )));
        }
        if !self.non_uniform_indexing
            && a_spirv_module_declares(
                shader_module,
                Capability::SampledImageArrayNonUniformIndexing,
            )
        {
            return Err(Error::GpuError(format!(
                "{kernel_kind_label}: its {stage:?} stage indexes an array of textures with a \
                 value that differs between invocations (NonUniformResourceIndex), which the {} \
                 driver does not serve on this device",
                self.driver_name
            )));
        }
        Ok(())
    }
}

/// Whether a module declares `capability`.
fn a_spirv_module_declares(shader_module: &rspirv::dr::Module, capability: Capability) -> bool {
    shader_module
        .capabilities
        .iter()
        .flat_map(|instruction| &instruction.operands)
        .any(|operand| *operand == Operand::Capability(capability))
}

/// The refusal every ray-tracing constructor answers on a device without the
/// ray-tracing tier.
pub(crate) fn ray_tracing_tier_absent_refusal(
    constructor_description: &str,
    device_name: &str,
) -> Error {
    Error::GpuError(format!(
        "{constructor_description}: the ray-tracing tier is absent on this device ({device_name}) \
         — it exposes no VK_KHR_ray_tracing_pipeline / VK_KHR_acceleration_structure chain, so it \
         can build neither acceleration structures nor ray-tracing pipelines"
    ))
}

/// The subgroup operation categories a SPIR-V module declares through its
/// `OpCapability` instructions, plus `ROTATE_CLUSTERED` when a rotate carries
/// the optional `ClusterSize` operand — the capability alone does not say so.
fn subgroup_operations_a_spirv_module_declares(
    shader_module: &rspirv::dr::Module,
) -> vk::SubgroupFeatureFlags {
    let declared = shader_module
        .capabilities
        .iter()
        .flat_map(|instruction| &instruction.operands)
        .fold(
            vk::SubgroupFeatureFlags::empty(),
            |declared, operand| match operand {
                Operand::Capability(capability) => {
                    declared | subgroup_operation_of_a_spirv_capability(*capability)
                }
                _ => declared,
            },
        );
    if a_spirv_module_rotates_within_clusters(shader_module) {
        declared | vk::SubgroupFeatureFlags::ROTATE_CLUSTERED
    } else {
        declared
    }
}

/// Whether any `OpGroupNonUniformRotateKHR` carries its fourth operand,
/// `ClusterSize` (after `Execution`, `Value` and `Delta`).
fn a_spirv_module_rotates_within_clusters(shader_module: &rspirv::dr::Module) -> bool {
    const ROTATE_OPERAND_INDEX_OF_CLUSTER_SIZE: usize = 3;
    shader_module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            instruction.class.opcode == Op::GroupNonUniformRotateKHR
                && instruction.operands.len() > ROTATE_OPERAND_INDEX_OF_CLUSTER_SIZE
        })
}

/// The subgroup operation category a SPIR-V capability enables, empty for
/// every capability that is not a `GroupNonUniform*` one.
fn subgroup_operation_of_a_spirv_capability(capability: Capability) -> vk::SubgroupFeatureFlags {
    match capability {
        Capability::GroupNonUniform => vk::SubgroupFeatureFlags::BASIC,
        Capability::GroupNonUniformVote => vk::SubgroupFeatureFlags::VOTE,
        Capability::GroupNonUniformArithmetic => vk::SubgroupFeatureFlags::ARITHMETIC,
        Capability::GroupNonUniformBallot => vk::SubgroupFeatureFlags::BALLOT,
        Capability::GroupNonUniformShuffle => vk::SubgroupFeatureFlags::SHUFFLE,
        Capability::GroupNonUniformShuffleRelative => vk::SubgroupFeatureFlags::SHUFFLE_RELATIVE,
        Capability::GroupNonUniformClustered => vk::SubgroupFeatureFlags::CLUSTERED,
        Capability::GroupNonUniformQuad => vk::SubgroupFeatureFlags::QUAD,
        Capability::GroupNonUniformRotateKHR => vk::SubgroupFeatureFlags::ROTATE,
        Capability::GroupNonUniformPartitionedNV => vk::SubgroupFeatureFlags::PARTITIONED_EXT,
        _ => vk::SubgroupFeatureFlags::empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_module_declaring(capabilities: &[Capability]) -> rspirv::dr::Module {
        let mut builder = rspirv::dr::Builder::new();
        for &capability in capabilities {
            builder.capability(capability);
        }
        builder.module()
    }

    fn a_driver_serving(
        subgroup_operation_stages: vk::ShaderStageFlags,
        subgroup_operations: vk::SubgroupFeatureFlags,
    ) -> VulkanShaderCapabilitySupport {
        VulkanShaderCapabilitySupport {
            driver_name: "MoltenVK".to_string(),
            subgroup_operation_stages,
            subgroup_operations,
            number_widths: SERVING_ONLY_16_BIT_INTEGERS,
            ray_queries: false,
        }
    }

    const SERVING_ONLY_16_BIT_INTEGERS: ShaderNumberWidthSupport = ShaderNumberWidthSupport {
        float16: false,
        int16: true,
        float64: false,
        int64: false,
        int8: false,
    };

    #[test]
    fn numbers_the_driver_does_not_serve_are_refused_by_name() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::empty(),
            vk::SubgroupFeatureFlags::empty(),
        );
        let refusal = driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Compute kernel 'half-floats'",
                vk::ShaderStageFlags::COMPUTE,
                &a_module_declaring(&[
                    Capability::Shader,
                    Capability::Float16,
                    Capability::Int16,
                    Capability::Int64,
                ]),
            )
            .expect_err("a 16-bit float the driver does not serve must be refused")
            .to_string();
        assert!(
            refusal.contains("Compute kernel 'half-floats'")
                && refusal.contains("16-bit floats (Float16) and 64-bit integers (Int64)")
                && refusal.contains("MoltenVK"),
            "{refusal}"
        );
        assert!(!refusal.contains("Int16"), "{refusal}");
    }

    #[test]
    fn a_module_declares_only_the_subgroup_capabilities_it_names() {
        let declared = subgroup_operations_a_spirv_module_declares(&a_module_declaring(&[
            Capability::Shader,
            Capability::GroupNonUniform,
            Capability::GroupNonUniformClustered,
        ]));
        assert_eq!(
            declared,
            vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::CLUSTERED
        );
    }

    fn a_module_rotating(cluster_size: Option<rspirv::spirv::Word>) -> rspirv::dr::Module {
        let mut shader_module = a_module_declaring(&[Capability::GroupNonUniformRotateKHR]);
        let mut operands = vec![Operand::IdRef(10), Operand::IdRef(11), Operand::IdRef(12)];
        operands.extend(cluster_size.map(Operand::IdRef));
        let mut block = rspirv::dr::Block::new();
        block.instructions.push(rspirv::dr::Instruction::new(
            Op::GroupNonUniformRotateKHR,
            Some(1),
            Some(2),
            operands,
        ));
        let mut function = rspirv::dr::Function::new();
        function.blocks.push(block);
        shader_module.functions.push(function);
        shader_module
    }

    #[test]
    fn rotate_and_partitioned_capabilities_declare_their_operations() {
        assert_eq!(
            subgroup_operations_a_spirv_module_declares(&a_module_declaring(&[
                Capability::GroupNonUniformRotateKHR,
                Capability::GroupNonUniformPartitionedNV,
            ])),
            vk::SubgroupFeatureFlags::ROTATE | vk::SubgroupFeatureFlags::PARTITIONED_EXT
        );
    }

    #[test]
    fn a_rotate_within_clusters_declares_clustered_rotation_and_a_plain_one_does_not() {
        assert_eq!(
            subgroup_operations_a_spirv_module_declares(&a_module_rotating(None)),
            vk::SubgroupFeatureFlags::ROTATE
        );
        assert_eq!(
            subgroup_operations_a_spirv_module_declares(&a_module_rotating(Some(13))),
            vk::SubgroupFeatureFlags::ROTATE | vk::SubgroupFeatureFlags::ROTATE_CLUSTERED
        );
    }

    #[test]
    fn a_clustered_rotate_on_a_driver_serving_only_plain_rotation_is_refused() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::COMPUTE,
            vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::ROTATE,
        );
        let refusal = driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Compute kernel 'clustered-rotate'",
                vk::ShaderStageFlags::COMPUTE,
                &a_module_rotating(Some(13)),
            )
            .expect_err("clustered rotation the driver does not serve must be refused")
            .to_string();
        assert!(refusal.contains("ROTATE_CLUSTERED"), "{refusal}");
    }

    #[test]
    fn a_shader_with_no_subgroup_operations_passes_on_any_driver() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::empty(),
            vk::SubgroupFeatureFlags::empty(),
        );
        driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Compute kernel 'plain'",
                vk::ShaderStageFlags::COMPUTE,
                &a_module_declaring(&[Capability::Shader]),
            )
            .expect("a shader declaring no subgroup capability needs nothing from the driver");
    }

    #[test]
    fn a_served_subgroup_operation_passes() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::COMPUTE,
            vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::ARITHMETIC,
        );
        driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Compute kernel 'reduce'",
                vk::ShaderStageFlags::COMPUTE,
                &a_module_declaring(&[
                    Capability::GroupNonUniform,
                    Capability::GroupNonUniformArithmetic,
                ]),
            )
            .expect("every declared operation is served");
    }

    #[test]
    fn an_unserved_subgroup_operation_is_refused_naming_the_driver_and_the_operation() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::COMPUTE,
            vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::ARITHMETIC,
        );
        let refusal = driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Compute kernel 'clustered'",
                vk::ShaderStageFlags::COMPUTE,
                &a_module_declaring(&[
                    Capability::GroupNonUniform,
                    Capability::GroupNonUniformClustered,
                ]),
            )
            .expect_err("a clustered operation the driver does not serve must be refused")
            .to_string();
        assert!(refusal.contains("Compute kernel 'clustered'"), "{refusal}");
        assert!(refusal.contains("MoltenVK"), "{refusal}");
        assert!(refusal.contains("CLUSTERED"), "{refusal}");
        assert!(!refusal.contains("BASIC"), "{refusal}");
    }

    #[test]
    fn a_subgroup_operation_in_a_stage_the_driver_does_not_serve_is_refused() {
        let driver = a_driver_serving(
            vk::ShaderStageFlags::COMPUTE | vk::ShaderStageFlags::FRAGMENT,
            vk::SubgroupFeatureFlags::BASIC,
        );
        let refusal = driver
            .refuse_a_shader_the_driver_cannot_serve(
                "Graphics kernel 'vertex-ballot'",
                vk::ShaderStageFlags::VERTEX,
                &a_module_declaring(&[Capability::GroupNonUniform]),
            )
            .expect_err("a subgroup operation in an unserved stage must be refused")
            .to_string();
        assert!(refusal.contains("MoltenVK"), "{refusal}");
        assert!(refusal.contains("VERTEX"), "{refusal}");
    }

    #[test]
    fn the_ray_tracing_refusal_names_the_tier_and_the_extension() {
        let refusal = ray_tracing_tier_absent_refusal("Ray-tracing kernel 'scene'", "Apple M1 Max")
            .to_string();
        assert!(refusal.contains("Ray-tracing kernel 'scene'"), "{refusal}");
        assert!(refusal.contains("ray-tracing tier is absent"), "{refusal}");
        assert!(refusal.contains("VK_KHR_ray_tracing_pipeline"), "{refusal}");
        assert!(refusal.contains("Apple M1 Max"), "{refusal}");
    }

    fn a_device_serving(non_uniform_indexing: bool, most: u32) -> VulkanTextureArraySupport {
        VulkanTextureArraySupport {
            driver_name: "MoltenVK".to_string(),
            non_uniform_indexing,
            dynamic_indexing: non_uniform_indexing,
            in_an_ordinary_pool: limits_of(most),
            in_an_update_after_bind_pool: limits_of(most),
        }
    }

    /// `most` sampled textures and four of every other kind.
    fn sampled(most: u32) -> DescriptorsOfEachKind {
        DescriptorsOfEachKind {
            sampled_textures: most,
            storage_buffers: 4,
            uniform_buffers: 4,
            storage_images: 4,
        }
    }

    fn limits_of(most: u32) -> VulkanDescriptorLimits {
        VulkanDescriptorLimits {
            most_per_stage: sampled(most),
            most_per_layout: sampled(most),
            most_resources_per_stage: most + 8,
        }
    }

    fn textures(sampled_textures: u32) -> DescriptorsOfEachKind {
        DescriptorsOfEachKind {
            sampled_textures,
            ..Default::default()
        }
    }

    fn reading(sampled_textures: u32) -> ResourcesOneStageReads {
        ResourcesOneStageReads {
            descriptors: textures(sampled_textures),
            resources: sampled_textures,
        }
    }

    #[test]
    fn a_stage_reading_more_textures_than_the_device_lets_one_stage_read_is_refused() {
        let refusal = a_device_serving(true, 128)
            .refuse_a_stage_the_device_cannot_serve(
                "Graphics kernel 'scene'",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                reading(129),
                &a_module_declaring(&[Capability::Shader]),
            )
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("reads 129 sampled textures")
                && refusal.contains("lets one stage read 128"),
            "{refusal}"
        );
    }

    #[test]
    fn non_uniform_indexing_on_a_device_that_does_not_serve_it_is_refused_naming_the_driver() {
        let module = a_module_declaring(&[
            Capability::Shader,
            Capability::ShaderNonUniform,
            Capability::SampledImageArrayNonUniformIndexing,
        ]);
        let refusal = a_device_serving(false, 1024)
            .refuse_a_stage_the_device_cannot_serve(
                "Graphics kernel 'scene'",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                reading(3),
                &module,
            )
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("NonUniformResourceIndex") && refusal.contains("MoltenVK"),
            "{refusal}"
        );
        a_device_serving(true, 1024)
            .refuse_a_stage_the_device_cannot_serve(
                "k",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                reading(3),
                &module,
            )
            .expect("a device serving it takes the stage");
    }

    #[test]
    fn a_stage_indexing_no_array_passes_on_any_device() {
        a_device_serving(false, 16)
            .refuse_a_stage_the_device_cannot_serve(
                "k",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                reading(16),
                &a_module_declaring(&[Capability::Shader]),
            )
            .expect("sixteen textures, none indexed per invocation");
    }

    #[test]
    fn dynamic_indexing_on_a_device_that_does_not_serve_it_is_refused() {
        let module = a_module_declaring(&[
            Capability::Shader,
            Capability::SampledImageArrayDynamicIndexing,
        ]);
        let refusal = a_device_serving(false, 64)
            .refuse_a_stage_the_device_cannot_serve(
                "k",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                reading(4),
                &module,
            )
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("a value it computes"), "{refusal}");
    }

    #[test]
    fn a_stage_reading_more_resources_of_every_kind_than_the_device_allows_is_refused() {
        let refusal = a_device_serving(true, 64)
            .refuse_a_stage_the_device_cannot_serve(
                "k",
                vk::ShaderStageFlags::FRAGMENT,
                KernelDescriptorPoolKind::Ordinary,
                ResourcesOneStageReads {
                    descriptors: textures(64),
                    resources: 73,
                },
                &a_module_declaring(&[Capability::Shader]),
            )
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("reads 73 resources") && refusal.contains("read 72"),
            "{refusal}"
        );
    }

    #[test]
    fn a_layout_holding_more_sampled_textures_than_the_device_allows_is_refused() {
        let device = a_device_serving(true, 96);
        device
            .refuse_a_layout_the_device_cannot_hold(
                "k",
                KernelDescriptorPoolKind::Ordinary,
                &textures(96),
            )
            .expect("as many as it holds");
        let refusal = device
            .refuse_a_layout_the_device_cannot_hold(
                "k",
                KernelDescriptorPoolKind::Ordinary,
                &textures(128),
            )
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("hold 128 sampled textures") && refusal.contains("hold 96"),
            "{refusal}"
        );
    }

    #[test]
    fn a_kernel_past_what_an_ordinary_pool_holds_takes_its_sets_from_an_update_after_bind_pool() {
        let device = VulkanTextureArraySupport {
            in_an_update_after_bind_pool: limits_of(1024),
            ..a_device_serving(true, 80)
        };
        let pool_kind = |count| device.pool_kind_holding(&textures(count), &[reading(count)]);
        assert_eq!(pool_kind(80), KernelDescriptorPoolKind::Ordinary);
        assert_eq!(pool_kind(920), KernelDescriptorPoolKind::UpdateAfterBind);
        assert_eq!(
            device.pool_kind_holding(&textures(80), &[reading(3), reading(89)]),
            KernelDescriptorPoolKind::UpdateAfterBind,
            "one stage alone reads past an ordinary set"
        );
        device
            .refuse_a_layout_the_device_cannot_hold("k", pool_kind(920), &textures(920))
            .expect("an update-after-bind pool holds it");
        let refusal = device
            .refuse_a_layout_the_device_cannot_hold("k", pool_kind(1025), &textures(1025))
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("hold 1024"), "{refusal}");
    }

    #[test]
    fn a_kernel_past_the_buffers_even_an_update_after_bind_pool_holds_is_refused() {
        let buffers = |storage_buffers| DescriptorsOfEachKind {
            storage_buffers,
            ..Default::default()
        };
        let reads = |count| ResourcesOneStageReads {
            descriptors: buffers(count),
            resources: count,
        };
        let mut device = a_device_serving(true, 80);
        device.in_an_update_after_bind_pool = limits_of(1024);
        device
            .in_an_update_after_bind_pool
            .most_per_stage
            .storage_buffers = 32;
        device
            .in_an_update_after_bind_pool
            .most_per_layout
            .storage_buffers = 64;
        assert_eq!(
            device.pool_kind_holding(&buffers(4), &[reads(4)]),
            KernelDescriptorPoolKind::Ordinary
        );
        let pool_kind = device.pool_kind_holding(&buffers(33), &[reads(33)]);
        assert_eq!(pool_kind, KernelDescriptorPoolKind::UpdateAfterBind);
        device
            .refuse_a_layout_the_device_cannot_hold("k", pool_kind, &buffers(33))
            .expect("the layout holds sixty-four");
        let refusal = device
            .refuse_a_stage_the_device_cannot_serve(
                "k",
                vk::ShaderStageFlags::FRAGMENT,
                pool_kind,
                reads(33),
                &a_module_declaring(&[Capability::Shader]),
            )
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("reads 33 storage buffers") && refusal.contains("read 32"),
            "{refusal}"
        );
    }
}
