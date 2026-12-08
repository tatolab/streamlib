// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// The sampler one sampled-texture binding of a compute or graphics kernel
/// reads through, chosen by the binding's name. A binding no entry names
/// samples bilinearly from level 0, clamped to the edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestKernelSampler {
    /// Addressing along u, v and w.
    pub(crate) address: EscalateRequestKernelSamplerAddress,

    /// The most samples an anisotropic filter takes along a footprint: 1
    /// turns it off, or 2, 4, 8 or 16.
    pub(crate) anisotropy: u32,

    /// How texels within one level blend, magnifying and minifying.
    pub(crate) filter: EscalateRequestKernelSamplerFilter,

    /// How the levels of a mip chain blend.
    pub(crate) mipmap: EscalateRequestKernelSamplerMipmap,

    /// The binding's name as the shaders name it.
    pub(crate) name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestKernelSamplerAddress {
    #[serde(rename = "clamp_to_edge")]
    ClampToEdge,

    #[serde(rename = "mirrored_repeat")]
    MirroredRepeat,

    #[serde(rename = "repeat")]
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestKernelSamplerFilter {
    #[serde(rename = "linear")]
    Linear,

    #[serde(rename = "nearest")]
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestKernelSamplerMipmap {
    /// Level 0 only.
    #[serde(rename = "base_level_only")]
    BaseLevelOnly,

    /// A blend of the two levels nearest the sample's footprint.
    #[serde(rename = "linear")]
    Linear,

    /// The level nearest the sample's footprint.
    #[serde(rename = "nearest")]
    Nearest,
}
