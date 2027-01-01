// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A build of a scene's meshes over the corners a list wrote, lowered.

use super::super::pass_declaration::{AccessUsage, MeshesToBuildAgain, ResourceAccess};
use super::{BoundResource, PassListBoundForOneSubmission};
use crate::core::error::{Error, Result};
use crate::vulkan::rhi::{CornersOfAScene, MeshesBuiltAgain};

/// The build of `to_build` over what `accesses` name: one scene and one buffer
/// of corners.
pub(super) fn lower_meshes_built_again(
    bound: &PassListBoundForOneSubmission,
    to_build: &MeshesToBuildAgain,
    accesses: &[ResourceAccess],
) -> Result<MeshesBuiltAgain> {
    let named = |usage: AccessUsage| -> Result<&BoundResource> {
        let mut of_the_usage = accesses.iter().filter(|access| access.usage == usage);
        let (Some(access), None) = (of_the_usage.next(), of_the_usage.next()) else {
            return Err(Error::GpuError(format!(
                "the build of a scene's meshes names {usage} not exactly once"
            )));
        };
        Ok(&bound.bound_of_the_access(access)?.resource)
    };
    let (BoundResource::AccelerationStructure(scene), BoundResource::GeometryBuffer(corners)) = (
        named(AccessUsage::AccelerationStructureBuilt)?,
        named(AccessUsage::AccelerationStructureBuildInput)?,
    ) else {
        return Err(Error::GpuError(
            "the build of a scene's meshes takes a scene and a geometry buffer".into(),
        ));
    };
    MeshesBuiltAgain::of_the_scene(
        scene,
        &CornersOfAScene {
            buffer: corners,
            stride: to_build.stride,
            position_offset: to_build.position_offset,
        },
        &to_build.meshes,
    )
}
