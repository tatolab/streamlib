// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Meshes of a scene built again inside a recording, over corners a pass
//! before it wrote, so the rays traced after it find them bent as they are
//! drawn.

use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::vk;

use super::scene_of_triangle_meshes::{
    MeshesOfAScene, MeshesPlaced, address_of_the_positions, aligned, build_of_a_mesh_built_again,
    refusal,
};
use super::{
    AsBuffer, CornersOfAScene, TriangleMeshOfAScene, VulkanAccelerationStructure,
    VulkanAccelerationStructureInner,
};
use crate::core::Result;
use crate::core::rhi::Buffer;
use crate::vulkan::rhi::command_recording_and_sync::vulkan_command_recorder::AccelerationStructureBuildToRecord;
use crate::vulkan::rhi::{HostVulkanDevice, RhiCommandRecorder};

/// The most scratch the builds that run together share, unless one alone takes
/// more.
const SCRATCH_BYTES_OF_MESHES_BUILT_TOGETHER: u64 = 32 << 20;

/// How often a mesh is refitted before it is built from nothing again: a
/// refit keeps the tree its triangles were sorted into, which fits them less
/// the further they have moved since.
const REFITS_BEFORE_A_MESH_IS_BUILT_FROM_NOTHING: u32 = 1 << 20;

/// What building one mesh of a scene again takes.
#[derive(Debug, Clone, Copy)]
pub(super) struct MeshThatMayBeBuiltAgain {
    pub(super) triangle_count: u32,
    pub(super) scratch_of_a_build: u64,
    pub(super) scratch_of_a_refit: u64,
}

/// What building the meshes of a scene again takes, kept beside the scene.
pub(super) struct WhatBuildingMeshesAgainTakes {
    /// By the mesh's place among the scene's; `None` for one never built again.
    of_each_mesh: Vec<Option<MeshThatMayBeBuiltAgain>>,
    scratch: AsBuffer,
    scratch_address: u64,
    /// How many bytes from `scratch_address` the builds may work in.
    scratch_held: u64,
    /// How often each mesh was refitted since it was built from nothing;
    /// `None` for one still as the scene was built with it. Only how good the
    /// trees are hangs on it, so a recording never submitted needs no undoing.
    refits_of_each_mesh: Mutex<Vec<Option<u32>>>,
}

impl WhatBuildingMeshesAgainTakes {
    /// What building again those `of_each_mesh` holds takes; `None` where it
    /// holds none.
    pub(super) fn for_the_meshes(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        of_each_mesh: Vec<Option<MeshThatMayBeBuiltAgain>>,
        scratch_alignment: u64,
    ) -> Result<Option<Self>> {
        let of_a_build = || {
            of_each_mesh
                .iter()
                .flatten()
                .map(MeshThatMayBeBuiltAgain::most)
        };
        let Some(most_of_one) = of_a_build().max() else {
            return Ok(None);
        };
        let scratch_held = of_a_build()
            .sum::<u64>()
            .min(SCRATCH_BYTES_OF_MESHES_BUILT_TOGETHER)
            .max(most_of_one);
        let scratch = AsBuffer::new_scratch(
            vulkan_device,
            scratch_held + scratch_alignment,
            &format!("{label}/scratch of the meshes built again"),
        )?;
        Ok(Some(Self {
            scratch_address: aligned(scratch.device_address, scratch_alignment),
            scratch,
            scratch_held,
            refits_of_each_mesh: Mutex::new(vec![None; of_each_mesh.len()]),
            of_each_mesh,
        }))
    }

    pub(super) fn scratch_bytes(&self) -> u64 {
        self.scratch.size
    }
}

impl MeshThatMayBeBuiltAgain {
    /// The scratch the larger of its two builds takes.
    fn most(&self) -> u64 {
        self.scratch_of_a_build.max(self.scratch_of_a_refit)
    }
}

/// One mesh of a scene to build again: its place among the scene's, and where
/// its corners, as many as the scene was built with, now start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeshBuiltAgain {
    pub(crate) mesh: u32,
    pub(crate) first_vertex: u32,
}

/// Meshes of a scene to build again over the corners a buffer holds once the
/// passes recorded before it have run, with the scene's placing over them,
/// each checked and ready to record. It holds what its commands read.
pub(crate) struct MeshesBuiltAgain {
    scene: VulkanAccelerationStructure,
    /// Held for the builds' reads.
    _corners: Buffer,
    stride: u32,
    /// Each mesh's place among the scene's, and the address its positions
    /// start at.
    meshes: Vec<(usize, u64)>,
    placed: MeshesPlaced,
}

impl VulkanAccelerationStructureInner {
    /// The meshes this was built over and what building them again takes,
    /// refused for a structure holding none that may be.
    fn meshes_that_may_be_built_again(
        &self,
    ) -> Result<(&MeshesOfAScene, &WhatBuildingMeshesAgainTakes)> {
        self.meshes_of_a_scene
            .as_ref()
            .and_then(|meshes| Some((meshes, meshes.built_again.as_ref()?)))
            .ok_or_else(|| {
                refusal(
                    &self.label,
                    "it was built with no mesh that may be built again; name those that may when \
                     building the scene",
                )
            })
    }
}

impl MeshesBuiltAgain {
    /// `meshes` of `scene` built again over `corners`; refused for one the
    /// scene was not told may be, one named twice and one reaching past the
    /// buffer's end.
    pub(crate) fn of_the_scene(
        scene: &VulkanAccelerationStructure,
        corners: &CornersOfAScene<'_>,
        meshes: &[MeshBuiltAgain],
    ) -> Result<Self> {
        let inner = scene.host_inner();
        let label = inner.label.as_str();
        let (held, takes) = inner.meshes_that_may_be_built_again()?;
        if meshes.is_empty() {
            return Err(refusal(label, "no mesh is named to be built again"));
        }
        let mut runs = Vec::with_capacity(meshes.len());
        let mut is_named = vec![false; takes.of_each_mesh.len()];
        for &MeshBuiltAgain { mesh, first_vertex } in meshes {
            let Some(Some(may_be)) = takes.of_each_mesh.get(mesh as usize) else {
                return Err(refusal(
                    label,
                    format_args!(
                        "mesh {mesh} is none the scene was built to have built again, of its {} \
                         mesh(es)",
                        takes.of_each_mesh.len()
                    ),
                ));
            };
            if std::mem::replace(&mut is_named[mesh as usize], true) {
                return Err(refusal(
                    label,
                    format_args!("mesh {mesh} is named to be built again twice"),
                ));
            }
            runs.push(TriangleMeshOfAScene {
                first_vertex,
                vertex_count: 3 * may_be.triangle_count,
                is_built_again: true,
                lies_in: None,
            });
        }
        let positions = address_of_the_positions(&held.vulkan_device, label, corners, &runs)?;
        let placed = held
            .placed_last()
            .ok_or_else(|| refusal(label, "its meshes were never placed"))?;
        Ok(Self {
            scene: scene.clone(),
            _corners: corners.buffer.clone(),
            stride: corners.stride,
            meshes: meshes
                .iter()
                .map(|built| {
                    let first = u64::from(built.first_vertex) * u64::from(corners.stride);
                    (built.mesh as usize, positions + first)
                })
                .collect(),
            placed,
        })
    }

    /// Record each mesh's build and the scene's placing over them. The caller
    /// has made the corners visible to the builds and ordered the rays traced
    /// earlier ahead of them.
    ///
    /// A mesh is built from nothing the first time, and refitted after; of
    /// those refitted often enough, one a recording is built from nothing, so
    /// no recording carries many such builds.
    pub(crate) fn record(&self, recorder: &mut RhiCommandRecorder) -> Result<()> {
        let inner = self.scene.host_inner();
        let (held, takes) = inner.meshes_that_may_be_built_again()?;
        let mut refits = takes.refits_of_each_mesh.lock();
        let worn_most = self
            .meshes
            .iter()
            .map(|(mesh, _)| *mesh)
            .max_by_key(|mesh| refits[*mesh])
            .filter(|mesh| {
                refits[*mesh]
                    .is_some_and(|times| times >= REFITS_BEFORE_A_MESH_IS_BUILT_FROM_NOTHING)
            });
        let mut groups: Vec<Vec<AccelerationStructureBuildToRecord>> = vec![Vec::new()];
        let mut scratch_taken = 0;
        for &(mesh, positions) in &self.meshes {
            let Some(may_be) = takes.of_each_mesh[mesh] else {
                continue;
            };
            let refits_before = refits[mesh].filter(|_| worn_most != Some(mesh));
            refits[mesh] = Some(refits_before.map_or(0, |times| times.saturating_add(1)));
            let is_a_refit = refits_before.is_some();
            let scratch_size = if is_a_refit {
                may_be.scratch_of_a_refit
            } else {
                may_be.scratch_of_a_build
            };
            if scratch_taken > 0 && scratch_taken + scratch_size > takes.scratch_held {
                groups.push(Vec::new());
                scratch_taken = 0;
            }
            let (structure, _) = held.structures[mesh];
            let mut build =
                build_of_a_mesh_built_again(positions, self.stride, may_be.triangle_count);
            if is_a_refit {
                build.geometry_info.mode = vk::BuildAccelerationStructureModeKHR::UPDATE;
                build.geometry_info.src_acceleration_structure = structure;
            }
            build.geometry_info.dst_acceleration_structure = structure;
            build.geometry_info.scratch_data = vk::DeviceOrHostAddressKHR {
                device_address: takes.scratch_address + scratch_taken,
            };
            scratch_taken += scratch_size;
            if let Some(group) = groups.last_mut() {
                group.push(build);
            }
        }
        recorder
            .host_inner_mut()
            .record_meshes_built_again_and_placed(
                &groups,
                held.build_placing(inner.vk_handle(), &self.placed),
            )
    }
}
