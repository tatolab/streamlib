// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a lowered pass touches: the kernel ring it records through and the
//! buffers it binds.

use super::*;

use super::super::render_graph_compile::GraphPassKind;

impl LoweredPass {
    /// What this pass is to the render graph.
    pub(crate) fn kind_to_the_graph(&self) -> GraphPassKind {
        match self {
            Self::Raster(raster) => GraphPassKind::Raster {
                extent: raster.extent,
            },
            Self::Compute(_) => GraphPassKind::Compute,
            Self::Copy(_) => GraphPassKind::Copy,
            Self::MipChainFill(_) => GraphPassKind::MipChainFill,
            Self::Clear(_) => GraphPassKind::Clear,
        }
    }

    /// Whether the recording marks this pass's GPU time as its own: every
    /// pass but a clear, which the engine records ahead of the passes a list
    /// declares, its time counted in the pass after it.
    pub(crate) fn is_timed_on_its_own(&self) -> bool {
        !matches!(self, Self::Clear(_))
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
            Self::Copy(_) | Self::MipChainFill(_) | Self::Clear(_) => None,
        }
    }

    /// Whether this pass pulls vertices or indices from a geometry buffer.
    pub(crate) fn reads_geometry_buffers(&self) -> bool {
        matches!(self, Self::Raster(raster) if !raster.geometry_buffers.is_empty())
    }

    /// Whether this pass may write a storage buffer it binds.
    pub(crate) fn writes_a_storage_buffer(&self) -> bool {
        match self {
            Self::Raster(raster) => raster
                .bound_storage_buffers
                .iter()
                .any(|bound| bound.written),
            Self::Compute(compute) => compute.bindings.iter().any(|bound| {
                bound.written
                    && matches!(
                        bound.dispatch_binding.surface_bound_resource,
                        SurfaceBoundKernelBindingResource::StorageBuffer(_)
                    )
            }),
            Self::Copy(_) | Self::MipChainFill(_) | Self::Clear(_) => false,
        }
    }

    /// Whether this pass's shader traces rays through an acceleration
    /// structure.
    pub(crate) fn traces_rays(&self) -> bool {
        matches!(self, Self::Compute(compute) if compute.bindings.iter().any(|bound| matches!(
            bound.dispatch_binding.surface_bound_resource,
            SurfaceBoundKernelBindingResource::AccelerationStructure(_)
        )))
    }

    /// Every storage buffer this pass binds.
    pub(crate) fn storage_buffers_bound(&self) -> impl Iterator<Item = &crate::core::rhi::Buffer> {
        let (raster_bound, compute_bound): (
            &[LoweredBoundStorageBuffer],
            &[LoweredComputeBinding],
        ) = match self {
            Self::Raster(raster) => (&raster.bound_storage_buffers, &[]),
            Self::Compute(compute) => (&[], &compute.bindings),
            Self::Copy(_) | Self::MipChainFill(_) | Self::Clear(_) => (&[], &[]),
        };
        raster_bound
            .iter()
            .map(|bound| &bound.buffer)
            .chain(compute_bound.iter().filter_map(|bound| {
                match &bound.dispatch_binding.surface_bound_resource {
                    SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => Some(buffer),
                    SurfaceBoundKernelBindingResource::StorageImage(_)
                    | SurfaceBoundKernelBindingResource::SampledTexture(_)
                    | SurfaceBoundKernelBindingResource::AccelerationStructure(_) => None,
                }
            }))
    }
}
