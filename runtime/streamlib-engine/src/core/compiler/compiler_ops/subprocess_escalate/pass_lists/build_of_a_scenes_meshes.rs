// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The build of a scene's meshes over corners the passes before it wrote: read
//! off the wire once, declared each tick.

use super::super::graphics::geometry_buffer_the_helper_holds;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::hex_encoded_wire_bytes::words_of_hex;
use super::super::surface_bound_kernel_binding::resolve_top_level_acceleration_structure;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestBuildMeshesAgainPass;
use crate::core::context::pass_declaration::{
    AccessUsage, MeshesToBuildAgain, PassDeclaration, PassKind, PassStages, ResourceAccess,
};
use crate::core::context::{BoundResource, GpuContext, PassListBoundForOneSubmission};
use crate::core::error::{Error, Result};
use crate::vulkan::rhi::MeshBuiltAgain;

/// A build of a scene's meshes, resolved once: the scene and the geometry
/// buffer of corners, each by its place in the list, and what is built.
pub(super) struct BuildOfAScenesMeshesResolvedOnce {
    scene: u32,
    corners: u32,
    to_build: MeshesToBuildAgain,
}

impl BuildOfAScenesMeshesResolvedOnce {
    pub(super) fn of_the_wire(wire: &EscalateRequestBuildMeshesAgainPass) -> Result<Self> {
        let words = words_of_hex("meshes_hex", &wire.meshes_hex)?;
        let (pairs, rest) = words.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(Error::Configuration(format!(
                "meshes_hex holds {} words, and a mesh built again is 2",
                words.len()
            )));
        }
        Ok(Self {
            scene: wire.scene,
            corners: wire.corners,
            to_build: MeshesToBuildAgain {
                meshes: pairs
                    .iter()
                    .map(|&[mesh, first_vertex]| MeshBuiltAgain { mesh, first_vertex })
                    .collect(),
                stride: wire.stride,
                position_offset: wire.position_offset,
            },
        })
    }

    /// Declare this as the pass `name` of `bound`'s list, over the scene and
    /// the geometry buffer `surface_id_of` names this tick.
    pub(super) fn declare_for_a_tick<'list>(
        &self,
        host_gpu_context: &GpuContext,
        registry: &EscalateHandleRegistry,
        surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
        name: &str,
        bound: &mut PassListBoundForOneSubmission,
    ) -> Result<PassDeclaration> {
        let scene = resolve_top_level_acceleration_structure(
            host_gpu_context,
            "scene",
            surface_id_of(self.scene)?,
        )?;
        let corners_id = surface_id_of(self.corners)?;
        let corners = geometry_buffer_the_helper_holds(registry, "the build", corners_id)?;
        let corners =
            bound.resource_of_the_surface(corners_id, BoundResource::GeometryBuffer(corners));
        let scene = bound.resource_of_the_acceleration_structure(scene);
        let of_the_build = |resource, usage| {
            ResourceAccess::of(resource, usage, PassStages::ACCELERATION_STRUCTURE_BUILD)
        };
        Ok(PassDeclaration {
            name: name.to_owned(),
            kind: PassKind::MeshesBuiltAgain(self.to_build.clone()),
            accesses: vec![
                of_the_build(corners, AccessUsage::AccelerationStructureBuildInput),
                of_the_build(scene, AccessUsage::AccelerationStructureBuilt),
            ],
        })
    }
}
