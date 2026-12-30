// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Resource kind for a compute binding slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateComputeBindingKind {
    #[serde(rename = "acceleration_structure")]
    AccelerationStructure,

    #[serde(rename = "sampled_image")]
    SampledImage,

    #[serde(rename = "sampled_texture")]
    SampledTexture,

    #[serde(rename = "storage_buffer")]
    StorageBuffer,

    #[serde(rename = "storage_image")]
    StorageImage,

    #[serde(rename = "uniform_buffer")]
    UniformBuffer,
}

impl EscalateComputeBindingKind {
    /// This kind's spelling on the wire — what a register response hands back
    /// and the next dispatch echoes.
    pub(crate) const fn wire_name(self) -> &'static str {
        match self {
            Self::AccelerationStructure => "acceleration_structure",
            Self::SampledImage => "sampled_image",
            Self::SampledTexture => "sampled_texture",
            Self::StorageBuffer => "storage_buffer",
            Self::StorageImage => "storage_image",
            Self::UniformBuffer => "uniform_buffer",
        }
    }
}

/// One binding a compute kernel declares at registration, named as the shader
/// names it. The slot number is not on the wire — it comes from reflection,
/// and the name is what a dispatch resolves against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterComputeKernelBinding {
    /// Resource kind the caller expects at this name. Checked against
    /// reflection at registration; a mismatch is an `err` response.
    pub(crate) kind: EscalateComputeBindingKind,

    /// The shader's own name for the binding.
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterComputeKernel {
    /// Binding declarations, by name. Validated against `rspirv-reflect` of
    /// the SPIR-V: a name the shader does not declare, a declared name the
    /// array omits, or a kind that disagrees with reflection each return an
    /// `err` response. Empty array means the caller declares nothing and the
    /// reflected shape stands on its own.
    pub(crate) bindings: Vec<EscalateRequestRegisterComputeKernelBinding>,

    /// Push-constant range size in bytes. 0 if the shader uses no push
    /// constants. The host validates this against the shader's reflected push-
    /// constant range and rejects mismatches with an `err` response.
    pub(crate) push_constant_size: u32,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The sampler each named sampled-texture binding reads through. A
    /// binding no entry names samples bilinearly from level 0, clamped to the
    /// edge; naming a binding the shader lacks, one that reads through no
    /// sampler, or one binding twice is an `err` response.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) samplers: Vec<super::EscalateRequestKernelSampler>,

    /// Slang source for the compute shader; the engine compiles it. Mutually
    /// exclusive with `spv_hex` — exactly one of the two, absent as `""`.
    #[serde(default)]
    pub(crate) source: String,

    /// Which stage `source` compiles for. Empty is normalized to `compute`,
    /// and anything else is refused: this op registers a compute kernel, and a
    /// stage that disagrees with the op is a caller mistake, not a variant.
    /// Carried because the stage is part of the compilation cache key.
    #[serde(default)]
    pub(crate) stage: String,

    /// Entry-point name. Empty string is normalized to `"main"` host-side. A
    /// GLSL `source` supports no other value — glslang will not rename an
    /// entry point — so a non-`main` name is meaningful only with `spv_hex`.
    #[serde(default)]
    pub(crate) entry_point: String,

    /// Pre-compiled SPIR-V bytecode for the compute shader, encoded as
    /// lowercase hex (no `0x` prefix, no whitespace). The escape hatch for a
    /// caller that already has a module; mutually exclusive with `source`.
    /// The host parses the bytes back,
    /// derives the binding shape from `rspirv-reflect`, and constructs a
    /// `VulkanComputeKernel` via `GpuContext::create_compute_kernel`.
    /// Re-registering an identical kernel is a host-side cache hit — no
    /// re-reflection, no fresh pipeline, and the same `kernel_id` back.
    /// The host's `VulkanComputeKernel` also persists driver- compiled pipeline
    /// state to `<XDG_CACHE_HOME>/streamlib/ pipeline-cache/<spirv_hash>.bin`,
    /// so first-inference latency after a host process restart is fast on user-
    /// registered ML kernels.
    ///
    /// The blob must retain its `OpName` decorations: bindings resolve by
    /// name, so a stripped blob is refused at registration. What the engine
    /// compiles from `source` keeps them by construction.
    #[serde(default)]
    pub(crate) spv_hex: String,
}
