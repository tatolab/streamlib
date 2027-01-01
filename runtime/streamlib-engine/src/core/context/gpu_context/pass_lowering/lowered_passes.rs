// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a pass lowers to: everything a recording needs of it, with nothing
//! else to look up.

use super::*;

/// One attachment of a lowered raster pass: one mip level of one array layer.
pub(crate) struct LoweredTarget<V> {
    pub(crate) registration: TextureRegistration,
    pub(crate) mip_level: u32,
    pub(crate) array_layer: u32,
    /// What it is cleared to where its graph clears it: the value its pass
    /// names, or for one that names none, that of a target nothing has
    /// written.
    pub(crate) cleared_to: V,
}

/// A storage buffer a lowered raster pass binds.
pub(crate) struct LoweredBoundStorageBuffer {
    pub(crate) buffer: crate::core::rhi::Buffer,
    /// Whether the pass may write it: whether its shaders do not declare it
    /// never written.
    pub(crate) written: bool,
}

impl LoweredBoundStorageBuffer {
    /// `buffer` as a raster pass binds it under `usage`: written where the
    /// usage writes it.
    pub(crate) fn of_the_access(buffer: &crate::core::rhi::Buffer, usage: AccessUsage) -> Self {
        Self {
            buffer: buffer.clone(),
            written: usage.writes(),
        }
    }
}

/// A raster pass lowered: its draw's bindings staged on a value of their own,
/// everything it barriers, and its attachments.
pub(crate) struct LoweredRasterPass {
    pub(crate) draw_bindings: StagedGraphicsDrawBindings,
    /// The textures it writes through a storage image.
    pub(crate) storage_images_written: Vec<TextureRegistration>,
    pub(crate) bound_storage_buffers: Vec<LoweredBoundStorageBuffer>,
    /// The buffers its vertex input pulls vertices or indices from.
    pub(crate) geometry_buffers: Vec<crate::core::rhi::Buffer>,
    pub(crate) color_targets: Vec<LoweredTarget<[f32; 4]>>,
    pub(crate) depth_target: Option<LoweredTarget<f32>>,
    pub(crate) extent: (u32, u32),
    pub(crate) draw: OffscreenDraw,
}

/// One pass lowered, recorded by [`super::pass_list_planned::PlannedPassList`].
pub(crate) enum LoweredPass {
    Raster(Box<LoweredRasterPass>),
    Compute(Box<LoweredComputePass>),
    Copy(ResolvedSurfaceCopy),
    MipChainFill(LoweredMipChainFill),
    Clear(LoweredClear),
    MeshesBuiltAgain(Box<crate::vulkan::rhi::MeshesBuiltAgain>),
}

/// One binding of a lowered compute pass, and whether the pass writes it.
pub(crate) struct LoweredComputeBinding {
    pub(crate) dispatch_binding: BatchedComputeKernelDispatchBinding,
    pub(crate) written: bool,
}

/// A compute pass lowered: its kernel, every binding it stages as it
/// records, its push constants and its workgroup counts.
pub(crate) struct LoweredComputePass {
    pub(crate) kernel: Arc<crate::vulkan::rhi::VulkanComputeKernel>,
    pub(crate) bindings: Vec<LoweredComputeBinding>,
    pub(crate) push_constants: Vec<u8>,
    pub(crate) group_count: [u32; 3],
}

impl LoweredComputePass {
    /// The structures bound to it, which are all it can trace rays through.
    pub(crate) fn structures_it_may_trace_through(
        &self,
    ) -> impl Iterator<Item = &crate::vulkan::rhi::VulkanAccelerationStructure> {
        self.bindings.iter().filter_map(|bound| {
            match &bound.dispatch_binding.surface_bound_resource {
                SurfaceBoundKernelBindingResource::AccelerationStructure(structure) => {
                    Some(structure)
                }
                _ => None,
            }
        })
    }
}

/// A lowered pass with the name its declaration gave it, which a refusal
/// while it records says.
pub(crate) struct LoweredPassNamed {
    pub(crate) name: String,
    /// What it draws, as its declaration states it.
    pub(crate) draws: Option<Arc<str>>,
    pub(crate) pass: LoweredPass,
    /// Every access the pass makes, which its barriers are planned from: a
    /// raster pass's targets last, the color ones in the order it draws them.
    pub(crate) accesses: Vec<LoweredAccess>,
}

impl LoweredPassNamed {
    /// `refusal`, prefixed by this pass's name where it has one.
    pub(crate) fn refusal_in_this_pass(&self, refusal: Error) -> Error {
        refused_in_the_pass_named(&self.name, refusal)
    }
}

/// `refusal`, prefixed by `name` where it is not empty.
pub(super) fn refused_in_the_pass_named(name: &str, refusal: Error) -> Error {
    if name.is_empty() {
        refusal
    } else {
        Error::GpuError(format!("{name}: {refusal}"))
    }
}
