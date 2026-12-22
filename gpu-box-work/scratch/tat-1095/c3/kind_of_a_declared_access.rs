// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each pass, and each access a pass declares, is to the graph.

use super::super::pass_declaration::{
    AccessUsage, LoadOp, PassKind, PassStages, ResourceAccess, StorageAccess,
};
use super::{GraphAccessKind, GraphPassKind, TargetLoad};
use crate::vulkan::rhi::VulkanStage;

impl GraphPassKind {
    /// The kind of pass a declared pass of `kind` is to the graph.
    pub(crate) fn of_the_declared(kind: &PassKind) -> Self {
        match kind {
            PassKind::Raster(_) => Self::Raster,
            PassKind::Compute(_) => Self::Compute,
            PassKind::Copy => Self::Copy,
            PassKind::MipChainFill => Self::MipChainFill,
            PassKind::Clear(_) => Self::Clear,
        }
    }
}

/// The kind of access `access`, made by a pass of `pass_kind`, is to the
/// graph. A clear and a mip-chain fill write every texel of what they name,
/// so their destinations keep nothing; a copy's keeps what it does not
/// reach.
pub(crate) fn kind_of_the_access(access: &ResourceAccess, pass_kind: GraphPassKind) -> GraphAccessKind {
    let storage = |storage_access: StorageAccess| {
        (
            matches!(
                storage_access,
                StorageAccess::Read | StorageAccess::ReadWrite
            ),
            matches!(
                storage_access,
                StorageAccess::Write | StorageAccess::ReadWrite
            ),
        )
    };
    let load = match access.load {
        Some(LoadOp::Clear(_)) => TargetLoad::Clear,
        Some(LoadOp::Load) => TargetLoad::Keep,
        Some(LoadOp::DontCare) | None => TargetLoad::DontCare,
    };
    match access.usage {
        AccessUsage::SampledRead { .. } => GraphAccessKind::SampledRead,
        AccessUsage::StorageImage { access, .. } => {
            let (reads, writes) = storage(access);
            GraphAccessKind::StorageImage { reads, writes }
        }
        AccessUsage::StorageBuffer { access, .. } => {
            let (reads, writes) = storage(access);
            GraphAccessKind::StorageBuffer { reads, writes }
        }
        AccessUsage::VertexBuffer { .. } => GraphAccessKind::VertexBuffer,
        AccessUsage::IndexBuffer { .. } => GraphAccessKind::IndexBuffer,
        AccessUsage::ColorTarget { .. } => GraphAccessKind::ColorTarget { load },
        AccessUsage::DepthTarget => GraphAccessKind::DepthTarget { load },
        AccessUsage::TransferSource => GraphAccessKind::TransferSource,
        AccessUsage::TransferDestination => GraphAccessKind::TransferDestination {
            discards: matches!(
                pass_kind,
                GraphPassKind::Clear | GraphPassKind::MipChainFill
            ),
        },
    }
}

/// The shader stages among `stages`, as the stages a binding's barrier names.
pub(crate) fn shader_stages_of(stages: PassStages) -> VulkanStage {
    [
        (PassStages::VERTEX_SHADER, VulkanStage::VERTEX_SHADER),
        (PassStages::FRAGMENT_SHADER, VulkanStage::FRAGMENT_SHADER),
        (PassStages::COMPUTE_SHADER, VulkanStage::COMPUTE_SHADER),
    ]
    .into_iter()
    .filter(|(declared, _)| stages.contains(*declared))
    .fold(VulkanStage::NONE, |all, (_, stage)| all | stage)
}
