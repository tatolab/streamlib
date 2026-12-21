// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a lowered pass touches: the textures it names, the kernel ring it
//! records through and the buffers it binds.

use super::*;

impl LoweredPass {
    /// Whether the recording marks this pass's GPU time as its own: every
    /// pass but a clear, which the engine records ahead of the passes a list
    /// declares, its time counted in the pass after it, and the closing
    /// barrier of a list's exports, counted in the time of the whole list.
    pub(crate) fn is_timed_on_its_own(&self) -> bool {
        !matches!(self, Self::Clear(_) | Self::ExportsLeftForTheirReaders(_))
    }

    /// Every texture this pass names, bound, drawn into or copied, each of
    /// which learns the layout its image ends the recording in.
    pub(crate) fn texture_registrations(&self) -> Vec<&TextureRegistration> {
        match self {
            Self::Raster(raster) => raster
                .bound_textures
                .iter()
                .map(|bound| &bound.registration)
                .chain(
                    raster
                        .color_targets
                        .iter()
                        .map(|target| &target.registration),
                )
                .chain(
                    raster
                        .depth_target
                        .iter()
                        .map(|target| &target.registration),
                )
                .collect(),
            Self::Compute(compute) => compute
                .bindings
                .iter()
                .filter_map(|bound| {
                    bound
                        .dispatch_binding
                        .surface_bound_resource
                        .texture_and_required_layout()
                        .map(|(registration, _)| registration)
                })
                .collect(),
            Self::Copy(copy) => copy
                .source_texture()
                .into_iter()
                .chain(copy.destination_texture())
                .map(|(_, registration)| registration)
                .collect(),
            Self::MipChainFill(fill) => vec![&fill.registration],
            Self::Clear(clear) => vec![&clear.registration],
            Self::ExportsLeftForTheirReaders(exports) => exports.registrations.iter().collect(),
        }
    }

    /// The key of the kernel this pass runs and how many slots of its
    /// descriptor ring a batch may record it through; `None` for a copy.
    pub(crate) fn kernel_and_its_ring(&self) -> Option<(usize, u32)> {
        match self {
            Self::Raster(raster) => {
                let kernel = raster.draw_bindings.kernel();
                Some((kernel.handle as usize, kernel.descriptor_sets_in_flight()))
            }
            Self::Compute(compute) => {
                const _: () = assert!(
                    crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS > 0
                        && crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS <= u32::MAX as usize
                );
                Some((
                    compute.kernel.handle as usize,
                    crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS as u32,
                ))
            }
            Self::Copy(_)
            | Self::MipChainFill(_)
            | Self::Clear(_)
            | Self::ExportsLeftForTheirReaders(_) => None,
        }
    }

    /// Whether this pass pulls vertices or indices from a geometry buffer.
    pub(crate) fn reads_geometry_buffers(&self) -> bool {
        matches!(self, Self::Raster(raster) if !raster.geometry_buffers.is_empty())
    }

    /// Every storage buffer this pass binds.
    pub(crate) fn storage_buffers_bound(&self) -> impl Iterator<Item = &crate::core::rhi::Buffer> {
        let (raster_bound, compute_bound): (
            &[LoweredBoundStorageBuffer],
            &[LoweredComputeBinding],
        ) = match self {
            Self::Raster(raster) => (&raster.bound_storage_buffers, &[]),
            Self::Compute(compute) => (&[], &compute.bindings),
            Self::Copy(_)
            | Self::MipChainFill(_)
            | Self::Clear(_)
            | Self::ExportsLeftForTheirReaders(_) => (&[], &[]),
        };
        raster_bound
            .iter()
            .map(|bound| &bound.buffer)
            .chain(compute_bound.iter().filter_map(|bound| {
                match &bound.dispatch_binding.surface_bound_resource {
                    SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => Some(buffer),
                    SurfaceBoundKernelBindingResource::StorageImage(_)
                    | SurfaceBoundKernelBindingResource::SampledTexture(_) => None,
                }
            }))
    }

    /// Whether this pass binds a storage buffer another process may import.
    pub(crate) fn binds_a_storage_buffer_that_may_cross_a_process(&self) -> bool {
        self.storage_buffers_bound()
            .any(crate::core::rhi::Buffer::may_cross_a_process)
    }
}
