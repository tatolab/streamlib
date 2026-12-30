// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shape of a kernel's bindings a pass is checked against, as data.

use super::{PassStages, StorageAccess};
use crate::core::rhi::{
    ComputeBindingKind, ComputeBindingSpec, GraphicsBindingKind, GraphicsBindingSpec,
    GraphicsShaderStageFlags,
};

/// How a draw accesses the storage buffer it binds at the binding `declared`
/// specifies: read alone where the kernel's shaders never write it, read and
/// written otherwise, as where the kernel declares no spec for the binding.
pub(crate) fn storage_access_of_a_graphics_binding(
    declared: Option<&GraphicsBindingSpec>,
) -> StorageAccess {
    StorageAccess::read_unless_written(
        declared.is_none_or(GraphicsBindingSpec::written_by_the_shaders),
    )
}

/// The kind of resource a kernel declares at one binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KernelBindingKind {
    /// Read through a combined sampler.
    SampledTexture,
    /// Read with no sampler, by integer coordinates.
    SampledImage,
    StorageImage,
    StorageBuffer,
    /// Filled from a pass's own bytes, so no access names it.
    UniformBuffer,
    /// Built before the list is declared and written by no pass, so no
    /// access names it.
    AccelerationStructure,
}

impl KernelBindingKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::SampledTexture => "a sampled texture",
            Self::SampledImage => "a sampled image",
            Self::StorageImage => "a storage image",
            Self::StorageBuffer => "a storage buffer",
            Self::UniformBuffer => "a uniform buffer",
            Self::AccelerationStructure => "an acceleration structure",
        }
    }
}

impl std::fmt::Display for KernelBindingKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

/// One binding a kernel declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KernelBindingInterface {
    pub(crate) binding: u32,
    /// The shaders' own name for the binding, where reflection found one.
    pub(crate) name: Option<String>,
    pub(crate) kind: KernelBindingKind,
    /// Every shader stage that reads or writes the binding.
    pub(crate) stages: PassStages,
    /// How many resources the binding holds: an array's length, 1 for a
    /// binding of one.
    pub(crate) count: u32,
}

impl KernelBindingInterface {
    /// The binding named for a refusal to say.
    pub(crate) fn named(&self) -> String {
        match &self.name {
            Some(name) => format!("binding {} (`{name}`)", self.binding),
            None => format!("binding {}", self.binding),
        }
    }
}

/// Every binding a kernel declares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct KernelInterface {
    pub(crate) bindings: Vec<KernelBindingInterface>,
}

impl KernelInterface {
    /// The interface of a graphics kernel built with `bindings`.
    pub(crate) fn of_graphics_kernel_bindings(bindings: &[GraphicsBindingSpec]) -> Self {
        Self {
            bindings: bindings
                .iter()
                .map(|spec| KernelBindingInterface {
                    binding: spec.binding,
                    name: spec.name.as_deref().map(str::to_owned),
                    kind: match spec.kind {
                        GraphicsBindingKind::SampledTexture => KernelBindingKind::SampledTexture,
                        GraphicsBindingKind::StorageImage => KernelBindingKind::StorageImage,
                        GraphicsBindingKind::StorageBuffer => KernelBindingKind::StorageBuffer,
                        GraphicsBindingKind::UniformBuffer => KernelBindingKind::UniformBuffer,
                    },
                    stages: shader_stages_of_graphics_stage_flags(spec.stages),
                    count: spec.count,
                })
                .collect(),
        }
    }

    /// The interface of a compute kernel built with `bindings`, each read and
    /// written by its compute shader and each a binding of one resource.
    pub(crate) fn of_compute_kernel_bindings(bindings: &[ComputeBindingSpec]) -> Self {
        Self {
            bindings: bindings
                .iter()
                .map(|spec| KernelBindingInterface {
                    binding: spec.binding,
                    name: spec.name.as_deref().map(str::to_owned),
                    kind: match spec.kind {
                        ComputeBindingKind::SampledTexture => KernelBindingKind::SampledTexture,
                        ComputeBindingKind::SampledImage => KernelBindingKind::SampledImage,
                        ComputeBindingKind::StorageImage => KernelBindingKind::StorageImage,
                        ComputeBindingKind::StorageBuffer => KernelBindingKind::StorageBuffer,
                        ComputeBindingKind::UniformBuffer => KernelBindingKind::UniformBuffer,
                        ComputeBindingKind::AccelerationStructure => {
                            KernelBindingKind::AccelerationStructure
                        }
                    },
                    stages: PassStages::COMPUTE_SHADER,
                    count: 1,
                })
                .collect(),
        }
    }

    /// The binding the kernel declares at `binding`.
    pub(crate) fn binding(&self, binding: u32) -> Option<&KernelBindingInterface> {
        self.bindings
            .iter()
            .find(|declared| declared.binding == binding)
    }
}

/// The shader stages a graphics binding's stage flags name.
fn shader_stages_of_graphics_stage_flags(flags: GraphicsShaderStageFlags) -> PassStages {
    let mut stages = PassStages::NONE;
    if flags.contains(GraphicsShaderStageFlags::VERTEX) {
        stages = stages | PassStages::VERTEX_SHADER;
    }
    if flags.contains(GraphicsShaderStageFlags::FRAGMENT) {
        stages = stages | PassStages::FRAGMENT_SHADER;
    }
    stages
}
