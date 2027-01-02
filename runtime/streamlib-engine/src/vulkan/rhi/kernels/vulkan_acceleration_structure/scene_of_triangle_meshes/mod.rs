// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A top-level acceleration structure over every mesh of one vertex buffer,
//! built in one submission nothing waits for, and rebuilt in place as its
//! meshes move.

use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrAccelerationStructureExtensionDeviceCommands as _;

use super::meshes_built_again::{MeshThatMayBeBuiltAgain, WhatBuildingMeshesAgainTakes};
use super::what_rays_are_tested_against::OverlapOfPlacedBoxes;
use super::{
    AccelerationStructureKind, AsBuffer, BoxOfAMesh, HeldByAStructure, INSTANCE_BYTES,
    InstanceToSerialize, StructureTracedThrough, VulkanAccelerationStructureInner, instance_bytes,
};
use crate::core::rhi::{Buffer, BufferUsages};
use crate::core::{Error, Result};
use crate::vulkan::rhi::command_recording_and_sync::vulkan_command_recorder::AccelerationStructureBuildToRecord;
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot, HostVulkanQueueSubmissionsUsingAResource,
    RhiCommandRecorder, VulkanBufferLike as _,
};

/// The byte alignment Vulkan asks of a structure's place in its storage.
const STRUCTURE_ALIGNMENT: u64 = 256;

/// The scratch the bottom-level builds share, unless one alone takes more:
/// builds past it run after those before them.
const SCRATCH_BYTES_OF_BUILDS_RUN_TOGETHER: u64 = 64 << 20;

/// One mesh of a scene: a run of corners in its vertex buffer, three to a
/// triangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TriangleMeshOfAScene {
    pub(crate) first_vertex: u32,
    pub(crate) vertex_count: u32,
    /// Whether [`super::MeshesBuiltAgain`] may build it again over other
    /// corners, as many as these.
    pub(crate) is_built_again: bool,
    /// The box its corners lie in, where whoever wrote them says: a recording tells by it how far
    /// the meshes placed overlap, and nothing else reads it.
    pub(crate) lies_in: Option<BoxOfAMesh>,
}

/// One mesh placed in a scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeshPlacedInAScene {
    /// Row-major 3×4 affine transform placing the mesh.
    pub(crate) transform: [[f32; 4]; 3],
    /// Which of the scene's meshes it places.
    pub(crate) mesh: u32,
    /// The rays that may hit it: those whose cull mask shares a bit with it.
    pub(crate) mask: u8,
}

/// The transform of a mesh that stays where its corners are.
const NOT_MOVED: [[f32; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

impl MeshPlacedInAScene {
    /// Whether its transform flattens the mesh, as one scaled to nothing does:
    /// Vulkan places none by such a transform, so no ray hits it.
    fn is_flattened(&self) -> bool {
        let [x, y, z] = self
            .transform
            .map(|row| [row[0], row[1], row[2]].map(f64::from));
        let determinant = x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
            + x[2] * (y[0] * z[1] - y[1] * z[0]);
        determinant == 0.0
    }
}

/// Where a scene's corners lie: the buffer, the bytes from one to the next, and
/// where in each its position, three `f32`s, starts.
pub(crate) struct CornersOfAScene<'a> {
    pub(crate) buffer: &'a Buffer,
    pub(crate) stride: u32,
    pub(crate) position_offset: u32,
}

/// What a build the GPU has yet to run reads and writes, kept until its
/// submission completes.
pub(crate) struct SceneBuildInFlight {
    pub(crate) submission: HostVulkanQueueSubmissionsSnapshot,
    _recorder: RhiCommandRecorder,
    _read_or_written: Vec<AsBuffer>,
    _instances: Arc<AsBuffer>,
    _corners: Option<Buffer>,
}

/// The instances of a scene's latest placing.
#[derive(Clone)]
pub(super) struct MeshesPlaced {
    pub(super) instances: Arc<AsBuffer>,
    pub(super) count: u32,
}

/// What a scene holds placed: each mesh, and the instances its latest placing
/// wrote of them, `None` before the first.
#[derive(Default)]
struct HeldPlaced {
    meshes: Vec<MeshPlacedInAScene>,
    latest: Option<MeshesPlaced>,
    /// What rays are tested against as they are placed, once a recording has asked.
    traced_through: Option<StructureTracedThrough>,
}

/// The bottom-level structures a scene of meshes instances, and what placing
/// its meshes again needs.
pub(super) struct MeshesOfAScene {
    pub(super) vulkan_device: Arc<HostVulkanDevice>,
    /// Each mesh's structure and its device address, which is 0 and hit by no
    /// ray where the mesh has no triangle.
    pub(super) structures: Vec<(vk::AccelerationStructureKHR, u64)>,
    meshes: Vec<TriangleMeshOfAScene>,
    _storage: AsBuffer,
    placing_scratch: AsBuffer,
    placing_scratch_address: u64,
    /// The most meshes the top-level structure was made to hold placed.
    most_placed: usize,
    /// What building the meshes again needs, where any may be.
    pub(super) built_again: Option<WhatBuildingMeshesAgainTakes>,
    /// What the scene holds placed, locked while a placing is recorded and
    /// submitted, so two never cross.
    placed: Mutex<HeldPlaced>,
}

impl Drop for MeshesOfAScene {
    fn drop(&mut self) {
        for (structure, _) in &self.structures {
            // SAFETY: the scene waited for every submission reading it before
            // it let go of this, and a null handle is ignored.
            unsafe {
                self.vulkan_device
                    .device()
                    .destroy_acceleration_structure_khr(*structure, None);
            }
        }
    }
}

/// A build of one mesh, its structure's size known and its place in the
/// storage and the scratch chosen.
struct MeshBuild {
    build: AccelerationStructureBuildToRecord,
    storage_offset: u64,
    storage_size: u64,
    scratch_offset: u64,
}

pub(super) fn aligned(offset: u64, alignment: u64) -> u64 {
    offset.next_multiple_of(alignment.max(1))
}

pub(super) fn refusal(label: &str, reason: impl std::fmt::Display) -> Error {
    Error::GpuError(format!("Acceleration structure '{label}': {reason}"))
}

/// The alignment this device asks of a build's scratch address.
fn scratch_alignment(vulkan_device: &HostVulkanDevice) -> u64 {
    let mut structures = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::builder().build();
    let mut properties = vk::PhysicalDeviceProperties2::builder()
        .push_next(&mut structures)
        .build();
    // SAFETY: the chain outlives the call.
    unsafe {
        vulkan_device
            .instance()
            .get_physical_device_properties2(vulkan_device.physical_device(), &mut properties);
    }
    u64::from(structures.min_acceleration_structure_scratch_offset_alignment)
}

fn build_info(
    level: vk::AccelerationStructureTypeKHR,
    is_built_again: bool,
) -> vk::AccelerationStructureBuildGeometryInfoKHR {
    vk::AccelerationStructureBuildGeometryInfoKHR::builder()
        .type_(level)
        .flags(if is_built_again {
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE
        } else {
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
        })
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .build()
}

fn build_sizes(
    vulkan_device: &HostVulkanDevice,
    mut info: vk::AccelerationStructureBuildGeometryInfoKHR,
    geometry: &vk::AccelerationStructureGeometryKHR,
    primitive_count: u32,
) -> vk::AccelerationStructureBuildSizesInfoKHR {
    info.geometry_count = 1;
    info.geometries = std::ptr::from_ref(geometry);
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::builder().build();
    // SAFETY: `info` and its one geometry outlive the call.
    unsafe {
        vulkan_device
            .device()
            .get_acceleration_structure_build_sizes_khr(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &info,
                &[primitive_count],
                &mut sizes,
            );
    }
    sizes
}

/// The build of a mesh a [`super::MeshesBuiltAgain`] builds again: its
/// `triangle_count` triangles start at `positions` itself, so each build of it
/// says the same of its geometry, as a refit has to.
pub(super) fn build_of_a_mesh_built_again(
    positions: u64,
    stride: u32,
    triangle_count: u32,
) -> AccelerationStructureBuildToRecord {
    AccelerationStructureBuildToRecord {
        geometry_info: build_info(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL, true),
        geometry: geometry_of_triangles(positions, stride, 3 * triangle_count - 1),
        primitive_count: triangle_count,
        first_vertex: 0,
    }
}

fn geometry_of_triangles(
    positions: u64,
    stride: u32,
    max_vertex: u32,
) -> vk::AccelerationStructureGeometryKHR {
    vk::AccelerationStructureGeometryKHR::builder()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR {
            triangles: vk::AccelerationStructureGeometryTrianglesDataKHR::builder()
                .vertex_format(vk::Format::R32G32B32_SFLOAT)
                .vertex_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: positions,
                })
                .vertex_stride(u64::from(stride))
                .max_vertex(max_vertex)
                .index_type(vk::IndexType::NONE_KHR)
                .build(),
        })
        .flags(vk::GeometryFlagsKHR::OPAQUE)
        .build()
}

fn geometry_of_instances(device_address: u64) -> vk::AccelerationStructureGeometryKHR {
    vk::AccelerationStructureGeometryKHR::builder()
        .geometry_type(vk::GeometryTypeKHR::INSTANCES)
        .geometry(vk::AccelerationStructureGeometryDataKHR {
            instances: vk::AccelerationStructureGeometryInstancesDataKHR::builder()
                .array_of_pointers(false)
                .data(vk::DeviceOrHostAddressConstKHR { device_address })
                .build(),
        })
        .flags(vk::GeometryFlagsKHR::OPAQUE)
        .build()
}

/// The build of `top_level` over the `count` instances at `instances`, in
/// `scratch`.
fn build_of_the_placing(
    top_level: vk::AccelerationStructureKHR,
    scratch: u64,
    instances: u64,
    count: u32,
) -> AccelerationStructureBuildToRecord {
    let mut geometry_info = build_info(vk::AccelerationStructureTypeKHR::TOP_LEVEL, false);
    geometry_info.dst_acceleration_structure = top_level;
    geometry_info.scratch_data = vk::DeviceOrHostAddressKHR {
        device_address: scratch,
    };
    AccelerationStructureBuildToRecord {
        geometry_info,
        geometry: geometry_of_instances(instances),
        primitive_count: count,
        first_vertex: 0,
    }
}

/// The address the corners' positions start at, refused for a buffer a build
/// may not read and for a mesh reaching past its end.
pub(super) fn address_of_the_positions(
    vulkan_device: &HostVulkanDevice,
    label: &str,
    corners: &CornersOfAScene<'_>,
    meshes: &[TriangleMeshOfAScene],
) -> Result<u64> {
    if !corners
        .buffer
        .usages()
        .contains(BufferUsages::ACCELERATION_STRUCTURE_INPUT)
    {
        return Err(refusal(
            label,
            format_args!(
                "its vertex buffer was created for {}; create it with \
                 `acceleration_structure_input` among its usages",
                corners.buffer.usages()
            ),
        ));
    }
    let (stride, position_offset) = (
        u64::from(corners.stride),
        u64::from(corners.position_offset),
    );
    if stride == 0 || stride % 4 != 0 || position_offset % 4 != 0 || position_offset + 12 > stride {
        return Err(refusal(
            label,
            format_args!(
                "a corner of {stride} byte(s) with its position at byte {position_offset} is not \
                 one: both are multiples of 4, and the position's 12 bytes lie within the corner"
            ),
        ));
    }
    let held = corners.buffer.byte_size() / stride;
    for (place, mesh) in meshes.iter().enumerate() {
        let end = u64::from(mesh.first_vertex) + u64::from(mesh.vertex_count);
        if end > held {
            return Err(refusal(
                label,
                format_args!(
                    "mesh {place} takes corners {}..{end}, and its vertex buffer holds {held}",
                    mesh.first_vertex
                ),
            ));
        }
        if !mesh.vertex_count.is_multiple_of(3) {
            return Err(refusal(
                label,
                format_args!(
                    "mesh {place} has {} corners, which is not three to a triangle",
                    mesh.vertex_count
                ),
            ));
        }
    }
    let info = vk::BufferDeviceAddressInfo::builder().buffer(corners.buffer.vk_buffer());
    // SAFETY: the usage checked above is created with a device address.
    let start = unsafe { vulkan_device.device().get_buffer_device_address(&info) };
    Ok(start + position_offset)
}

/// The meshes' builds laid out over one storage buffer and a scratch, in
/// groups that run together, with the bytes each buffer takes.
struct MeshBuildsLaidOut {
    groups: Vec<Vec<(usize, MeshBuild)>>,
    storage_bytes: u64,
    scratch_bytes: u64,
    /// By the mesh's place; `None` for one never built again.
    built_again: Vec<Option<MeshThatMayBeBuiltAgain>>,
}

fn lay_out_the_mesh_builds(
    vulkan_device: &HostVulkanDevice,
    positions: u64,
    stride: u32,
    meshes: &[TriangleMeshOfAScene],
) -> MeshBuildsLaidOut {
    let alignment = scratch_alignment(vulkan_device);
    let mut laid_out = MeshBuildsLaidOut {
        groups: vec![Vec::new()],
        storage_bytes: 0,
        scratch_bytes: 0,
        built_again: vec![None; meshes.len()],
    };
    let mut scratch_taken = 0;
    for (place, mesh) in meshes.iter().enumerate() {
        let triangle_count = mesh.vertex_count / 3;
        if triangle_count == 0 {
            continue;
        }
        let to_record = if mesh.is_built_again {
            let first = u64::from(mesh.first_vertex) * u64::from(stride);
            build_of_a_mesh_built_again(positions + first, stride, triangle_count)
        } else {
            AccelerationStructureBuildToRecord {
                geometry_info: build_info(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL, false),
                geometry: geometry_of_triangles(
                    positions,
                    stride,
                    mesh.first_vertex + mesh.vertex_count - 1,
                ),
                primitive_count: triangle_count,
                first_vertex: mesh.first_vertex,
            }
        };
        let sizes = build_sizes(
            vulkan_device,
            to_record.geometry_info,
            &to_record.geometry,
            triangle_count,
        );
        let scratch_size = aligned(sizes.build_scratch_size, alignment);
        if scratch_taken > 0 && scratch_taken + scratch_size > SCRATCH_BYTES_OF_BUILDS_RUN_TOGETHER
        {
            laid_out.groups.push(Vec::new());
            scratch_taken = 0;
        }
        let storage_offset = aligned(laid_out.storage_bytes, STRUCTURE_ALIGNMENT);
        let build = MeshBuild {
            build: to_record,
            storage_offset,
            storage_size: sizes.acceleration_structure_size,
            scratch_offset: scratch_taken,
        };
        laid_out.storage_bytes = storage_offset + sizes.acceleration_structure_size;
        scratch_taken += scratch_size;
        laid_out.scratch_bytes = laid_out.scratch_bytes.max(scratch_taken);
        if mesh.is_built_again {
            laid_out.built_again[place] = Some(MeshThatMayBeBuiltAgain {
                triangle_count,
                scratch_of_a_build: scratch_size,
                scratch_of_a_refit: aligned(sizes.update_scratch_size, alignment),
            });
        }
        if let Some(group) = laid_out.groups.last_mut() {
            group.push((place, build));
        }
    }
    laid_out
}

impl MeshesOfAScene {
    fn instances_written(&self, label: &str, placed: &[MeshPlacedInAScene]) -> Result<AsBuffer> {
        if placed.is_empty() || placed.len() > self.most_placed {
            return Err(refusal(
                label,
                format_args!(
                    "{} mesh(es) placed, and it holds from 1 to {}",
                    placed.len(),
                    self.most_placed
                ),
            ));
        }
        let mut bytes = Vec::with_capacity(placed.len() * INSTANCE_BYTES);
        for (place, each) in placed.iter().enumerate() {
            let Some((_, address)) = self.structures.get(each.mesh as usize) else {
                return Err(refusal(
                    label,
                    format_args!(
                        "placing {place} names mesh {}, and the scene has {}",
                        each.mesh,
                        self.structures.len()
                    ),
                ));
            };
            if each
                .transform
                .iter()
                .flatten()
                .any(|number| !number.is_finite())
            {
                return Err(refusal(
                    label,
                    format_args!("placing {place} holds a transform that is not finite"),
                ));
            }
            let (transform, mask) = if each.is_flattened() {
                (NOT_MOVED, 0)
            } else {
                (each.transform, each.mask)
            };
            bytes.extend_from_slice(&instance_bytes(&InstanceToSerialize {
                transform,
                custom_index: place as u32,
                mask,
                sbt_record_offset: 0,
                flags: vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE
                    | vk::GeometryInstanceFlagsKHR::FORCE_OPAQUE,
                bottom_level_address: *address,
            }));
        }
        AsBuffer::new_build_input_holding(
            &self.vulkan_device,
            &bytes,
            &format!("{label}/instances"),
        )
    }

    /// Record the top-level build over `placed` into `top_level`, and hand back
    /// the instances it reads.
    fn record_the_placing(
        &self,
        recorder: &mut RhiCommandRecorder,
        label: &str,
        top_level: vk::AccelerationStructureKHR,
        placed: &[MeshPlacedInAScene],
    ) -> Result<MeshesPlaced> {
        let placed = MeshesPlaced {
            instances: Arc::new(self.instances_written(label, placed)?),
            count: placed.len() as u32,
        };
        let recorder = recorder.host_inner_mut();
        recorder.record_acceleration_structure_builds(&[self.build_placing(top_level, &placed)])?;
        recorder.record_acceleration_structures_built_before_they_are_read()?;
        Ok(placed)
    }

    /// The build of `top_level` over `placed`.
    pub(super) fn build_placing(
        &self,
        top_level: vk::AccelerationStructureKHR,
        placed: &MeshesPlaced,
    ) -> AccelerationStructureBuildToRecord {
        build_of_the_placing(
            top_level,
            self.placing_scratch_address,
            placed.instances.device_address,
            placed.count,
        )
    }

    /// What a ray traced through the scene, its top-level structure of `bytes`, is tested against as
    /// its meshes were last placed.
    pub(super) fn as_traced_through(&self, bytes: u64) -> StructureTracedThrough {
        let mut held = self.placed.lock();
        if let Some(told) = held.traced_through {
            return told;
        }
        let triangles_of = |mesh: &TriangleMeshOfAScene| u64::from(mesh.vertex_count / 3);
        let may_be_hit: Vec<_> = held
            .meshes
            .iter()
            .filter(|placed| placed.mask != 0 && !placed.is_flattened())
            .filter_map(|placed| Some((self.meshes.get(placed.mesh as usize)?, &placed.transform)))
            .filter(|(mesh, _)| triangles_of(mesh) > 0)
            .collect();
        let told = StructureTracedThrough {
            triangles: self.meshes.iter().map(triangles_of).sum(),
            placed: may_be_hit.len() as u64,
            bytes: bytes + self._storage.size,
            overlap: OverlapOfPlacedBoxes::of(
                may_be_hit
                    .iter()
                    .map(|(mesh, transform)| (mesh.lies_in, *transform)),
            ),
        };
        held.traced_through = Some(told);
        told
    }

    /// The meshes as they were last placed; `None` before the first placing.
    pub(super) fn placed_last(&self) -> Option<MeshesPlaced> {
        self.placed.lock().latest.clone()
    }
}

impl VulkanAccelerationStructureInner {
    /// Build a top-level structure placing `placed` of `meshes`, each a run of
    /// `corners`, in one submission nothing waits for: whatever is submitted to
    /// the graphics queue after it reads the scene built. The caller keeps what
    /// is handed back beside the scene until the submission completes.
    pub(crate) fn build_scene_of_triangle_meshes(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        corners: &CornersOfAScene<'_>,
        meshes: &[TriangleMeshOfAScene],
        placed: &[MeshPlacedInAScene],
    ) -> Result<(Arc<Self>, SceneBuildInFlight)> {
        vulkan_device
            .refuse_without_the_ray_tracing_tier(&format!("Acceleration structure '{label}'"))?;
        let positions = address_of_the_positions(vulkan_device, label, corners, meshes)?;
        let laid_out = lay_out_the_mesh_builds(vulkan_device, positions, corners.stride, meshes);
        let alignment = scratch_alignment(vulkan_device);
        let scratch = AsBuffer::new_scratch(
            vulkan_device,
            laid_out.scratch_bytes.max(1) + alignment,
            &format!("{label}/scratch"),
        )?;
        let scratch_address = aligned(scratch.device_address, alignment);
        let most_placed = placed.len().max(1);
        let sizes = build_sizes(
            vulkan_device,
            build_info(vk::AccelerationStructureTypeKHR::TOP_LEVEL, false),
            &geometry_of_instances(0),
            most_placed as u32,
        );
        let placing_scratch = AsBuffer::new_scratch(
            vulkan_device,
            sizes.build_scratch_size + alignment,
            &format!("{label}/placing scratch"),
        )?;
        let mut meshes_held = MeshesOfAScene {
            vulkan_device: Arc::clone(vulkan_device),
            structures: vec![(vk::AccelerationStructureKHR::null(), 0); meshes.len()],
            meshes: meshes.to_vec(),
            _storage: AsBuffer::new_structure_storage(
                vulkan_device,
                laid_out.storage_bytes.max(1),
                &format!("{label}/meshes"),
            )?,
            placing_scratch_address: aligned(placing_scratch.device_address, alignment),
            placing_scratch,
            most_placed,
            built_again: WhatBuildingMeshesAgainTakes::for_the_meshes(
                vulkan_device,
                label,
                laid_out.built_again,
                alignment,
            )?,
            placed: Mutex::new(HeldPlaced::default()),
        };

        let mut recorder = RhiCommandRecorder::new(vulkan_device, label)?;
        recorder.begin()?;
        for group in laid_out.groups {
            let mut builds = Vec::with_capacity(group.len());
            for (place, mesh) in group {
                let structure = create_structure(
                    vulkan_device,
                    label,
                    vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
                    meshes_held._storage.buffer,
                    mesh.storage_offset,
                    mesh.storage_size,
                )?;
                meshes_held.structures[place] =
                    (structure, structure_address(vulkan_device, structure));
                let mut build = mesh.build;
                build.geometry_info.dst_acceleration_structure = structure;
                build.geometry_info.scratch_data = vk::DeviceOrHostAddressKHR {
                    device_address: scratch_address + mesh.scratch_offset,
                };
                builds.push(build);
            }
            recorder
                .host_inner_mut()
                .record_acceleration_structure_builds(&builds)?;
        }

        let storage = AsBuffer::new_structure_storage(
            vulkan_device,
            sizes.acceleration_structure_size,
            &format!("{label}/storage"),
        )?;
        let handle = create_structure(
            vulkan_device,
            label,
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            storage.buffer,
            0,
            sizes.acceleration_structure_size,
        )?;
        let (storage_buffer, storage_allocation, _) = storage.into_parts();
        // From here on the scene destroys what it holds, however this ends.
        let scene = Arc::new(Self {
            label: label.to_string(),
            kind: AccelerationStructureKind::TopLevel,
            vulkan_device: Arc::clone(vulkan_device),
            handle,
            device_address: structure_address(vulkan_device, handle),
            storage_buffer,
            storage_allocation: Some(storage_allocation),
            storage_size: sizes.acceleration_structure_size,
            referenced_blases: Vec::new(),
            meshes_of_a_scene: Some(meshes_held),
            held: HeldByAStructure::default(),
            submissions_reading_it: HostVulkanQueueSubmissionsUsingAResource::default(),
        });
        let in_flight = scene.place_and_submit(
            recorder,
            placed,
            None,
            vec![scratch],
            Some(corners.buffer.clone()),
        )?;
        Ok((scene, in_flight))
    }

    /// Rebuild this scene of meshes in place over `placed`, no more of them
    /// than it was built over, in a submission nothing waits for: what was
    /// submitted to the graphics queue before it reads the meshes where they
    /// were, and what comes after where they are now. Where `replaced_runs`
    /// names runs of what it holds placed, each its first and how many,
    /// `placed` replaces those and the others stay.
    pub(crate) fn place_the_meshes_of_a_scene(
        &self,
        placed: &[MeshPlacedInAScene],
        replaced_runs: Option<&[[u32; 2]]>,
    ) -> Result<SceneBuildInFlight> {
        let trial = std::time::Instant::now();
        let mut recorder = RhiCommandRecorder::new(&self.vulkan_device, &self.label)?;
        recorder.begin()?;
        crate::core::trial_times::since("place, a recorder", trial);
        self.place_and_submit(recorder, placed, replaced_runs, Vec::new(), None)
    }

    fn place_and_submit(
        &self,
        mut recorder: RhiCommandRecorder,
        placed: &[MeshPlacedInAScene],
        replaced_runs: Option<&[[u32; 2]]>,
        read_or_written: Vec<AsBuffer>,
        corners: Option<Buffer>,
    ) -> Result<SceneBuildInFlight> {
        let Some(meshes) = &self.meshes_of_a_scene else {
            return Err(refusal(
                &self.label,
                "it was not built as a scene of triangle meshes, so its instances stay where they \
                 were built",
            ));
        };
        let mut held = meshes.placed.lock();
        let meshes_placed = match replaced_runs {
            None => placed.to_vec(),
            Some(runs) => with_the_runs_replaced(&held.meshes, runs, placed)
                .map_err(|wrong| refusal(&self.label, wrong))?,
        };
        let trial = std::time::Instant::now();
        let placed =
            meshes.record_the_placing(&mut recorder, &self.label, self.handle, &meshes_placed)?;
        crate::core::trial_times::since("place, writing the instances and recording", trial);
        let trial = std::time::Instant::now();
        recorder.submit()?;
        crate::core::trial_times::since("place, submitting", trial);
        *held = HeldPlaced {
            meshes: meshes_placed,
            latest: Some(placed.clone()),
            traced_through: None,
        };
        let submission = recorder.latest_submission();
        self.note_a_submission_reading_it(&submission);
        Ok(SceneBuildInFlight {
            submission,
            _recorder: recorder,
            _read_or_written: read_or_written,
            _instances: placed.instances,
            _corners: corners,
        })
    }

    /// The bytes of GPU memory the scene's structures take, its scratch for
    /// placing its meshes and building them again included.
    pub(crate) fn storage_size_with_its_meshes(&self) -> u64 {
        self.storage_size
            + self.meshes_of_a_scene.as_ref().map_or(0, |meshes| {
                meshes._storage.size
                    + meshes.placing_scratch.size
                    + meshes
                        .built_again
                        .as_ref()
                        .map_or(0, WhatBuildingMeshesAgainTakes::scratch_bytes)
            })
    }
}

/// `held` with `placed` over the `runs` of it that replaces, each its first and
/// how many, in order. Says what is wrong where one is not among what is held
/// or they replace more or fewer than `placed` holds.
fn with_the_runs_replaced(
    held: &[MeshPlacedInAScene],
    runs: &[[u32; 2]],
    placed: &[MeshPlacedInAScene],
) -> std::result::Result<Vec<MeshPlacedInAScene>, String> {
    let mut replaced = 0;
    for &[first, count] in runs {
        let (first, count) = (first as usize, count as usize);
        if first + count > held.len() {
            return Err(format!(
                "{count} placing(s) from {first} are to be replaced, and it holds {}",
                held.len()
            ));
        }
        replaced += count;
    }
    if replaced != placed.len() {
        return Err(format!(
            "{} mesh(es) placed for {replaced} placing(s) to be replaced",
            placed.len()
        ));
    }
    let mut now = held.to_vec();
    let mut rest = placed;
    for &[first, count] in runs {
        let (run, after) = rest.split_at(count as usize);
        now[first as usize..][..run.len()].copy_from_slice(run);
        rest = after;
    }
    Ok(now)
}

fn create_structure(
    vulkan_device: &HostVulkanDevice,
    label: &str,
    level: vk::AccelerationStructureTypeKHR,
    storage: vk::Buffer,
    offset: u64,
    size: u64,
) -> Result<vk::AccelerationStructureKHR> {
    let info = vk::AccelerationStructureCreateInfoKHR::builder()
        .buffer(storage)
        .offset(offset)
        .size(size)
        .type_(level);
    // SAFETY: `storage` holds `size` bytes from `offset`, as laid out.
    unsafe {
        vulkan_device
            .device()
            .create_acceleration_structure_khr(&info, None)
    }
    .map_err(|e| {
        refusal(
            label,
            format_args!("vkCreateAccelerationStructureKHR failed: {e}"),
        )
    })
}

fn structure_address(
    vulkan_device: &HostVulkanDevice,
    structure: vk::AccelerationStructureKHR,
) -> u64 {
    let info =
        vk::AccelerationStructureDeviceAddressInfoKHR::builder().acceleration_structure(structure);
    // SAFETY: `structure` was just created on this device.
    unsafe {
        vulkan_device
            .device()
            .get_acceleration_structure_device_address_khr(&info)
    }
}

#[cfg(test)]
mod tests;
