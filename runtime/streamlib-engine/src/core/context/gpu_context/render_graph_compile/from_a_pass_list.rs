// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list's declared passes as passes of the graph: each access's usage as
//! the kind of access the graph plans barriers for.

use super::super::pass_declaration::{
    AccessUsage, LoadOp, PassKind, PassList, PassStages, ResourceAccess, StorageAccess,
};
use super::{GraphAccess, GraphAccessKind, GraphPassKind, PassOfTheGraph, TargetLoad};
use crate::vulkan::rhi::VulkanStage;

/// Every pass of `list` as passes of the graph, each access naming the resource `resource_of` places it at among the graph's.
pub(crate) fn passes_of_a_list(
    list: &PassList,
    resource_of: impl Fn(&ResourceAccess) -> usize,
) -> Vec<PassOfTheGraph> {
    list.passes()
        .iter()
        .map(|pass| {
            let kind = match pass.kind {
                PassKind::Raster(_) => GraphPassKind::Raster,
                PassKind::Compute(_) => GraphPassKind::Compute,
                PassKind::Copy => GraphPassKind::Copy,
                PassKind::MipChainFill => GraphPassKind::MipChainFill,
                PassKind::Clear(_) => GraphPassKind::Clear,
            };
            PassOfTheGraph {
                name: pass.name.clone(),
                kind,
                accesses: pass
                    .accesses
                    .iter()
                    .map(|access| GraphAccess {
                        resource: resource_of(access),
                        kind: kind_of_the_access(access, kind),
                        shader_stages: shader_stages_of(access.stages),
                        levels: access.subresources.mip_levels.clone(),
                        layers: access.subresources.array_layers.clone(),
                    })
                    .collect(),
            }
        })
        .collect()
}

/// The kind of access `access`, made by a pass of `pass_kind`, is to the
/// graph. A clear and a mip-chain fill write every texel of what they name,
/// so their destinations keep nothing; a copy's keeps what it does not
/// reach.
fn kind_of_the_access(access: &ResourceAccess, pass_kind: GraphPassKind) -> GraphAccessKind {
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
pub(super) fn shader_stages_of(stages: PassStages) -> VulkanStage {
    [
        (PassStages::VERTEX_SHADER, VulkanStage::VERTEX_SHADER),
        (PassStages::FRAGMENT_SHADER, VulkanStage::FRAGMENT_SHADER),
        (PassStages::COMPUTE_SHADER, VulkanStage::COMPUTE_SHADER),
    ]
    .into_iter()
    .filter(|(declared, _)| stages.contains(*declared))
    .fold(VulkanStage::NONE, |all, (_, stage)| all | stage)
}
