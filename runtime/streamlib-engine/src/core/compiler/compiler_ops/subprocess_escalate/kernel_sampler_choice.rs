// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The samplers a helper chooses for a kernel's sampled-texture bindings, read
//! off the registration's wire.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestKernelSampler, EscalateRequestKernelSamplerAddress,
    EscalateRequestKernelSamplerFilter, EscalateRequestKernelSamplerMipmap,
};
use crate::core::rhi::{
    KernelBindingSamplerChoice, SamplerAddressMode, SamplerAnisotropy, SamplerDescriptor,
    SamplerFilter, SamplerMipmapMode,
};

/// The sampler choice each wire entry names, refusing an anisotropy that is
/// not 1, 2, 4, 8 or 16. Whether each named binding exists and takes a
/// sampler is the kernel's own refusal, raised where it is built.
pub(super) fn kernel_sampler_choices_from_wire(
    wire: &[EscalateRequestKernelSampler],
) -> Result<Vec<KernelBindingSamplerChoice>, String> {
    wire.iter()
        .map(|entry| {
            let anisotropy = match entry.anisotropy {
                1 => SamplerAnisotropy::Off,
                2 => SamplerAnisotropy::X2,
                4 => SamplerAnisotropy::X4,
                8 => SamplerAnisotropy::X8,
                16 => SamplerAnisotropy::X16,
                other => {
                    return Err(format!(
                        "sampler for binding `{}` asks for anisotropy {other}; it takes 1 (off), \
                         2, 4, 8 or 16",
                        entry.name
                    ));
                }
            };
            let filter = match entry.filter {
                EscalateRequestKernelSamplerFilter::Linear => SamplerFilter::Linear,
                EscalateRequestKernelSamplerFilter::Nearest => SamplerFilter::Nearest,
            };
            let address = match entry.address {
                EscalateRequestKernelSamplerAddress::ClampToEdge => SamplerAddressMode::ClampToEdge,
                EscalateRequestKernelSamplerAddress::MirroredRepeat => {
                    SamplerAddressMode::MirroredRepeat
                }
                EscalateRequestKernelSamplerAddress::Repeat => SamplerAddressMode::Repeat,
            };
            let mipmap_mode = match entry.mipmap {
                EscalateRequestKernelSamplerMipmap::BaseLevelOnly => {
                    SamplerMipmapMode::BaseLevelOnly
                }
                EscalateRequestKernelSamplerMipmap::Linear => SamplerMipmapMode::Linear,
                EscalateRequestKernelSamplerMipmap::Nearest => SamplerMipmapMode::Nearest,
            };
            Ok(KernelBindingSamplerChoice {
                binding_name: entry.name.clone(),
                sampler: SamplerDescriptor {
                    magnification_filter: filter,
                    minification_filter: filter,
                    mipmap_mode,
                    address_modes: [address; 3],
                    anisotropy,
                    ..SamplerDescriptor::LINEAR_CLAMP
                },
            })
        })
        .collect()
}
