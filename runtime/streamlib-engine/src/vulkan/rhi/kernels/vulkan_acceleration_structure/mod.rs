// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan acceleration-structure RHI primitive: building a bottom-level (BLAS)
//! or top-level (TLAS) `VkAccelerationStructureKHR` once, and destroying it.

use std::mem;
use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrAccelerationStructureExtensionDeviceCommands as _;
use vulkanalia_vma as vma;

use crate::core::{Error, Result};
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot, HostVulkanQueueSubmissionsUsingAResource,
    WorkKnownWhileRecording,
};

mod acceleration_structure_buffer;
mod meshes_built_again;
mod scene_of_triangle_meshes;
mod vulkan_acceleration_structure_handle;
mod what_rays_are_tested_against;

use acceleration_structure_buffer::AsBuffer;
pub(crate) use meshes_built_again::{MeshBuiltAgain, MeshesBuiltAgain};
use scene_of_triangle_meshes::MeshesOfAScene;
pub(crate) use scene_of_triangle_meshes::{
    CornersOfAScene, MeshPlacedInAScene, SceneBuildInFlight, TriangleMeshOfAScene,
};
pub use vulkan_acceleration_structure_handle::VulkanAccelerationStructure;
use what_rays_are_tested_against::HeldByAStructure;
pub(crate) use what_rays_are_tested_against::{BoxOfAMesh, StructureTracedThrough};

/// Whether an acceleration structure stores geometry directly (BLAS) or
/// references other acceleration structures (TLAS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccelerationStructureKind {
    BottomLevel,
    TopLevel,
}

/// Description of one TLAS instance: a transform, a 24-bit custom index
/// the hit shader can read via `gl_InstanceCustomIndexEXT`, a visibility
/// mask, an SBT record offset, and the BLAS this instance points to.
///
/// The BLAS reference is by `VulkanAccelerationStructure` handle so the
/// lifetime contract is "the TLAS holds a strong reference to every
/// referenced BLAS for as long as the TLAS lives."
#[derive(Clone)]
pub struct TlasInstanceDesc {
    /// Row-major 3×4 affine transform applied to the BLAS geometry in
    /// world space. Matches `VkTransformMatrixKHR` exactly.
    pub transform: [[f32; 4]; 3],
    /// 24-bit user data exposed to hit shaders as `gl_InstanceCustomIndexEXT`.
    pub custom_index: u32,
    /// 8-bit visibility mask. Rays specify a `cullMask`; the instance
    /// is hit only when `(mask & cullMask) != 0`.
    pub mask: u8,
    /// Offset added to the SBT hit-group index (kernel ABI: usually 0
    /// for single-hit-group pipelines).
    pub sbt_record_offset: u32,
    /// Vulkan instance flags (face culling, opacity overrides, etc.).
    /// Default: opaque + counterclockwise front face.
    pub flags: vk::GeometryInstanceFlagsKHR,
    /// BLAS this instance references. Kept alive by the TLAS via a clone.
    pub blas: VulkanAccelerationStructure,
}

impl TlasInstanceDesc {
    /// Identity transform, opaque + counterclockwise front face. The
    /// most common TLAS-instance shape.
    pub fn identity(blas: VulkanAccelerationStructure) -> Self {
        Self {
            transform: IDENTITY_TRANSFORM,
            custom_index: 0,
            mask: 0xff,
            sbt_record_offset: 0,
            flags: vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE
                | vk::GeometryInstanceFlagsKHR::FORCE_OPAQUE,
            blas,
        }
    }
}

/// The `VkGeometryInstanceFlagsKHR` a raw bitmask names.
///
/// Exists for callers that receive the mask as an integer — an IPC payload has
/// no way to name the typed constants — and keeps them out of `vulkanalia`.
/// A bit no flag owns is refused rather than masked off: the caller meant a
/// behavior by it, and dropping it silently would build a different instance
/// than the one asked for.
pub(crate) fn geometry_instance_flags_from_raw_bitmask(
    raw_bitmask: u32,
) -> Result<vk::GeometryInstanceFlagsKHR> {
    vk::GeometryInstanceFlagsKHR::from_bits(raw_bitmask).ok_or_else(|| {
        Error::GpuError(format!(
            "geometry instance flags {raw_bitmask:#x} set a bit no VkGeometryInstanceFlagsKHR \
             value owns; the defined bits are {:#x}",
            vk::GeometryInstanceFlagsKHR::all().bits()
        ))
    })
}

/// Refuse an index that names a vertex the caller did not supply.
///
/// A triangle-geometry build reads `vertexData` through a buffer device address
/// bounded only by `maxVertex`
/// (VUID-VkAccelerationStructureBuildRangeInfoKHR-vertexData-10418), and an
/// acceleration-structure build's input reads have no `robustBufferAccess`
/// escape hatch the way an indexed draw's do. An index past the last vertex is
/// therefore an out-of-bounds device read — garbage geometry or a device fault,
/// reported by nothing, not even the validation layers, which cannot see index
/// values that live in device memory.
fn refuse_an_index_past_the_last_vertex(
    acceleration_structure_label: &str,
    vertex_count: u32,
    indices: &[u32],
) -> Result<()> {
    let Some(&index_past_the_last_vertex) = indices.iter().find(|&&index| index >= vertex_count)
    else {
        return Ok(());
    };
    Err(Error::GpuError(format!(
        "Acceleration structure '{acceleration_structure_label}': index \
         {index_past_the_last_vertex} names a vertex outside the {vertex_count} supplied; every \
         index must be less than {vertex_count}, and the build would otherwise read past the \
         vertex buffer"
    )))
}

/// Row-major 3×4 identity transform.
pub const IDENTITY_TRANSFORM: [[f32; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// Rich data backing a [`VulkanAccelerationStructure`], reached through
/// the structure's opaque handle.
pub(crate) struct VulkanAccelerationStructureInner {
    label: String,
    kind: AccelerationStructureKind,
    vulkan_device: Arc<HostVulkanDevice>,
    handle: vk::AccelerationStructureKHR,
    /// Device address of the AS, queried via
    /// `vkGetAccelerationStructureDeviceAddressKHR`. Used as
    /// `accelerationStructureReference` when this AS appears as a BLAS in
    /// a TLAS instance.
    device_address: u64,
    storage_buffer: vk::Buffer,
    storage_allocation: Option<vma::Allocation>,
    storage_size: vk::DeviceSize,
    /// BLAS references this TLAS keeps alive. Empty for BLAS.
    referenced_blases: Vec<VulkanAccelerationStructure>,
    /// The meshes a scene built over a vertex buffer places, which are the
    /// scene's own. `None` for a structure built any other way.
    meshes_of_a_scene: Option<MeshesOfAScene>,
    /// What it holds, for one that is no scene of meshes.
    held: HeldByAStructure,
    /// Every submission that read this structure: each trace that bound it,
    /// or bound a TLAS instancing it. Its drop waits for these alone.
    submissions_reading_it: HostVulkanQueueSubmissionsUsingAResource,
}

impl VulkanAccelerationStructureInner {
    /// Build a triangle-geometry bottom-level acceleration structure from
    /// CPU-side vertex + index data. Vertices are interleaved
    /// `[x, y, z, x, y, z, ...]` (R32G32B32_SFLOAT, stride 12 bytes);
    /// indices are 32-bit unsigned, three per triangle.
    ///
    /// Uploads the data via a transient HOST_VISIBLE staging buffer +
    /// `vkCmdCopyBuffer`, then submits a `vkCmdBuildAccelerationStructuresKHR`
    /// build and waits before returning. The staging + scratch buffers
    /// are freed on success.
    pub(crate) fn build_triangles_blas(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        vertices: &[f32],
        indices: &[u32],
    ) -> Result<Arc<Self>> {
        vulkan_device
            .refuse_without_the_ray_tracing_tier(&format!("Acceleration structure '{label}'"))?;
        if vertices.is_empty() || indices.is_empty() {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': empty geometry (vertices={}, indices={})",
                vertices.len(),
                indices.len()
            )));
        }
        if !vertices.len().is_multiple_of(3) {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': vertex slice length {} is not a multiple of 3 (must be flat [x,y,z,...] layout)",
                vertices.len()
            )));
        }
        if !indices.len().is_multiple_of(3) {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': index slice length {} is not a multiple of 3 (must be three indices per triangle)",
                indices.len()
            )));
        }

        let device = vulkan_device.device();
        let triangle_count = (indices.len() / 3) as u32;
        let vertex_count = (vertices.len() / 3) as u32;
        refuse_an_index_past_the_last_vertex(label, vertex_count, indices)?;
        let vertex_bytes = mem::size_of_val(vertices) as vk::DeviceSize;
        let index_bytes = mem::size_of_val(indices) as vk::DeviceSize;

        // Vertex buffer — HOST_VISIBLE so we memcpy + skip the staging
        // copy submission. Removes the cross-submit memory-visibility
        // class of bug that bites silently (every ray missed in the
        // initial implementation because the AS build read pre-copy
        // garbage from the DEVICE_LOCAL inputs).
        let vertex_buffer = AsBuffer::new_host_visible(
            vulkan_device,
            vertex_bytes,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            &format!("{label}/vertex"),
        )?;
        let vptr = vertex_buffer.mapped_ptr();
        if vptr.is_null() {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': vertex buffer mapping returned null"
            )));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                vertices.as_ptr() as *const u8,
                vptr,
                vertex_bytes as usize,
            );
        }

        // Index buffer — same shape.
        let index_buffer = AsBuffer::new_host_visible(
            vulkan_device,
            index_bytes,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            &format!("{label}/index"),
        )?;
        let iptr = index_buffer.mapped_ptr();
        if iptr.is_null() {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': index buffer mapping returned null"
            )));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                indices.as_ptr() as *const u8,
                iptr,
                index_bytes as usize,
            );
        }

        // Geometry descriptor.
        let mut triangles_data = vk::AccelerationStructureGeometryTrianglesDataKHR::builder()
            .vertex_format(vk::Format::R32G32B32_SFLOAT)
            .vertex_data(vk::DeviceOrHostAddressConstKHR {
                device_address: vertex_buffer.device_address,
            })
            .vertex_stride(12)
            .max_vertex(vertex_count.saturating_sub(1))
            .index_type(vk::IndexType::UINT32)
            .index_data(vk::DeviceOrHostAddressConstKHR {
                device_address: index_buffer.device_address,
            })
            .transform_data(vk::DeviceOrHostAddressConstKHR { device_address: 0 })
            .build();

        let geometry = vk::AccelerationStructureGeometryKHR::builder()
            .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
            .geometry(vk::AccelerationStructureGeometryDataKHR {
                triangles: triangles_data,
            })
            .flags(vk::GeometryFlagsKHR::OPAQUE)
            .build();
        // Suppress the unused-but-needed-for-lifetime warning on the
        // triangles builder — its data lives via the geometry union above.
        let _ = &mut triangles_data;

        let geometries = [geometry];
        let build_geometry_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geometries)
            .build();

        let max_primitive_counts = [triangle_count];
        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::builder().build();
        unsafe {
            device.get_acceleration_structure_build_sizes_khr(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &build_geometry_info,
                &max_primitive_counts,
                &mut size_info,
            );
        }

        Self::finish_build(
            vulkan_device,
            label,
            AccelerationStructureKind::BottomLevel,
            size_info,
            build_geometry_info,
            geometries,
            vk::AccelerationStructureBuildRangeInfoKHR::builder()
                .primitive_count(triangle_count)
                .primitive_offset(0)
                .first_vertex(0)
                .transform_offset(0)
                .build(),
            Vec::new(),
            HeldByAStructure {
                triangles: triangle_count.into(),
                lies_in: BoxOfAMesh::around(vertices),
                ..HeldByAStructure::default()
            },
            // Drop these only after the build submit waits.
            vec![vertex_buffer, index_buffer],
        )
    }

    /// Build a top-level acceleration structure from a list of TLAS
    /// instances. Each instance references a `VulkanAccelerationStructure`
    /// of [`AccelerationStructureKind::BottomLevel`]; the TLAS keeps a
    /// strong reference to every BLAS for its lifetime.
    pub(crate) fn build_tlas(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        instances: &[TlasInstanceDesc],
    ) -> Result<Arc<Self>> {
        vulkan_device
            .refuse_without_the_ray_tracing_tier(&format!("Acceleration structure '{label}'"))?;
        if instances.is_empty() {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': TLAS must have at least one instance"
            )));
        }
        for (i, inst) in instances.iter().enumerate() {
            if inst.blas.kind() != AccelerationStructureKind::BottomLevel {
                return Err(Error::GpuError(format!(
                    "Acceleration structure '{label}': instance {i} references a TLAS as its BLAS"
                )));
            }
        }

        let device = vulkan_device.device();
        let referenced_blases: Vec<VulkanAccelerationStructure> =
            instances.iter().map(|i| i.blas.clone()).collect();

        // Serialize each instance to its spec-defined 64-byte layout.
        // See `instance_bytes` doc comment for why we don't use
        // `vk::AccelerationStructureInstanceKHR` directly.
        let mut instance_blob = Vec::with_capacity(instances.len() * INSTANCE_BYTES);
        for inst in instances {
            instance_blob.extend_from_slice(&instance_bytes(&InstanceToSerialize::of(inst)));
        }
        let instance_total_bytes = instance_blob.len() as vk::DeviceSize;

        let instance_buffer = AsBuffer::new_host_visible(
            vulkan_device,
            instance_total_bytes,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            &format!("{label}/instances"),
        )?;
        let inst_ptr = instance_buffer.mapped_ptr();
        if inst_ptr.is_null() {
            return Err(Error::GpuError(format!(
                "Acceleration structure '{label}': instance buffer mapping returned null"
            )));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(instance_blob.as_ptr(), inst_ptr, instance_blob.len());
        }

        let instances_data = vk::AccelerationStructureGeometryInstancesDataKHR::builder()
            .array_of_pointers(false)
            .data(vk::DeviceOrHostAddressConstKHR {
                device_address: instance_buffer.device_address,
            })
            .build();

        let geometry = vk::AccelerationStructureGeometryKHR::builder()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR {
                instances: instances_data,
            })
            .flags(vk::GeometryFlagsKHR::OPAQUE)
            .build();

        let geometries = [geometry];
        let build_geometry_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geometries)
            .build();

        let max_primitive_counts = [instances.len() as u32];
        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::builder().build();
        unsafe {
            device.get_acceleration_structure_build_sizes_khr(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &build_geometry_info,
                &max_primitive_counts,
                &mut size_info,
            );
        }

        Self::finish_build(
            vulkan_device,
            label,
            AccelerationStructureKind::TopLevel,
            size_info,
            build_geometry_info,
            geometries,
            vk::AccelerationStructureBuildRangeInfoKHR::builder()
                .primitive_count(instances.len() as u32)
                .primitive_offset(0)
                .first_vertex(0)
                .transform_offset(0)
                .build(),
            referenced_blases,
            HeldByAStructure::of_instances(instances),
            vec![instance_buffer],
        )
    }

    fn finish_build(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        kind: AccelerationStructureKind,
        size_info: vk::AccelerationStructureBuildSizesInfoKHR,
        mut build_geometry_info: vk::AccelerationStructureBuildGeometryInfoKHR,
        geometries: [vk::AccelerationStructureGeometryKHR; 1],
        range_info: vk::AccelerationStructureBuildRangeInfoKHR,
        referenced_blases: Vec<VulkanAccelerationStructure>,
        held: HeldByAStructure,
        transient_inputs: Vec<AsBuffer>,
    ) -> Result<Arc<Self>> {
        let device = vulkan_device.device();

        // 1. AS storage buffer.
        let storage_size = size_info.acceleration_structure_size;
        let storage = AsBuffer::new(
            vulkan_device,
            storage_size,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            &format!("{label}/storage"),
        )?;

        // 2. Create the VkAccelerationStructureKHR on top of the storage.
        let as_type = match kind {
            AccelerationStructureKind::BottomLevel => {
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL
            }
            AccelerationStructureKind::TopLevel => vk::AccelerationStructureTypeKHR::TOP_LEVEL,
        };
        let as_create_info = vk::AccelerationStructureCreateInfoKHR::builder()
            .buffer(storage.buffer)
            .offset(0)
            .size(storage_size)
            .type_(as_type)
            .build();
        let handle = unsafe { device.create_acceleration_structure_khr(&as_create_info, None) }
            .map_err(|e| {
                Error::GpuError(format!(
                    "Acceleration structure '{label}': vkCreateAccelerationStructureKHR failed: {e}"
                ))
            })?;

        // Plug the AS handle into the build info.
        build_geometry_info.dst_acceleration_structure = handle;
        build_geometry_info.geometry_count = geometries.len() as u32;
        build_geometry_info.geometries = geometries.as_ptr();

        // The remaining steps (scratch alloc + record + submit + wait)
        // each need to destroy `handle` if they fail — otherwise the
        // VkAccelerationStructureKHR leaks. Wrap them in an inner
        // closure that returns Result and apply the destroy on Err
        // exactly once at the call site, instead of duplicating the
        // cleanup at every `?` site.
        let build_result: Result<()> = (|| {
            // 3. Scratch buffer (the build needs this; freed once the build completes).
            let scratch = AsBuffer::new(
                vulkan_device,
                size_info.build_scratch_size,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                &format!("{label}/scratch"),
            )?;
            build_geometry_info.scratch_data = vk::DeviceOrHostAddressKHR {
                device_address: scratch.device_address,
            };

            // 4. Record + submit the build.
            let queue = vulkan_device.queue();
            let queue_family = vulkan_device.queue_family_index();
            let command_pool = create_one_shot_pool(device, queue_family, label)?;

            let cmd = match allocate_one_shot_cmd(device, command_pool) {
                Ok(c) => c,
                Err(e) => {
                    unsafe { device.destroy_command_pool(command_pool, None) };
                    drop(scratch);
                    return Err(e);
                }
            };

            let begin_info = vk::CommandBufferBeginInfo::builder()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)
                .build();
            if let Err(e) = unsafe { device.begin_command_buffer(cmd, &begin_info) } {
                unsafe { device.destroy_command_pool(command_pool, None) };
                drop(scratch);
                return Err(Error::GpuError(format!(
                    "Acceleration structure '{label}': begin_command_buffer failed: {e}"
                )));
            }

            // vulkanalia's `cmd_build_acceleration_structures_khr` wrapper has
            // a Rust→C ABI mismatch: it accepts `&[&[T]]` (slice of two-word
            // slice-reference slots, 16 bytes each on 64-bit) where the C signature is
            // `*const *const T` (array of thin pointers, 8 bytes each), and
            // casts the Rust slice pointer directly without rebuilding the
            // thin-pointer array. Workaround: build the thin-pointer array by
            // hand and call the function pointer directly.
            let range_infos = [range_info];
            let range_ptrs: [*const vk::AccelerationStructureBuildRangeInfoKHR; 1] =
                [range_infos.as_ptr()];
            let infos = [build_geometry_info];
            unsafe {
                (device.commands().cmd_build_acceleration_structures_khr)(
                    cmd,
                    infos.len() as u32,
                    infos.as_ptr(),
                    range_ptrs.as_ptr(),
                );
                // Every later submission sees the structure as it was built: a
                // top-level build instancing it, a trace, and a shader's
                // inline ray query.
                let built_before_it_is_read = [vk::MemoryBarrier2::builder()
                    .src_stage_mask(vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR)
                    .src_access_mask(vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_access_mask(vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR)
                    .build()];
                let dependency = vk::DependencyInfo::builder()
                    .memory_barriers(&built_before_it_is_read)
                    .build();
                device.cmd_pipeline_barrier2(cmd, &dependency);
            }

            if let Err(e) = unsafe { device.end_command_buffer(cmd) } {
                unsafe { device.destroy_command_pool(command_pool, None) };
                drop(scratch);
                return Err(Error::GpuError(format!(
                    "Acceleration structure '{label}': end_command_buffer failed: {e}"
                )));
            }

            let fence_info = vk::FenceCreateInfo::builder().build();
            let fence = match unsafe { device.create_fence(&fence_info, None) } {
                Ok(f) => f,
                Err(e) => {
                    unsafe { device.destroy_command_pool(command_pool, None) };
                    drop(scratch);
                    return Err(Error::GpuError(format!(
                        "Acceleration structure '{label}': fence creation failed: {e}"
                    )));
                }
            };

            let cmd_info = vk::CommandBufferSubmitInfo::builder()
                .command_buffer(cmd)
                .build();
            let cmd_infos = [cmd_info];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&cmd_infos)
                .build();

            let submit_then_wait: Result<()> = unsafe {
                HostVulkanDevice::submit_known_work_to_queue_as(
                    vulkan_device,
                    label,
                    WorkKnownWhileRecording::acceleration_structure_build_of(
                        &build_geometry_info,
                        range_info.primitive_count,
                    ),
                    queue,
                    &[submit],
                    fence,
                )
            }
            .and_then(|_| {
                unsafe { device.wait_for_every_fence_timed(&[fence], u64::MAX) }
                    .map(|_| ())
                    .map_err(|e| {
                        Error::GpuError(format!(
                            "Acceleration structure '{label}': wait_for_fences failed: {e}"
                        ))
                    })
            });

            unsafe {
                device.destroy_fence(fence, None);
                device.destroy_command_pool(command_pool, None);
            }
            drop(scratch);
            submit_then_wait
        })();

        if let Err(e) = build_result {
            unsafe { device.destroy_acceleration_structure_khr(handle, None) };
            drop(storage);
            drop(transient_inputs);
            return Err(e);
        }

        // 5. Query the AS device address (used as `accelerationStructureReference`
        // when this AS is referenced from a TLAS instance).
        let address_info = vk::AccelerationStructureDeviceAddressInfoKHR::builder()
            .acceleration_structure(handle)
            .build();
        let device_address =
            unsafe { device.get_acceleration_structure_device_address_khr(&address_info) };

        // Drop transient inputs now — the AS is built; scratch was freed
        // inside the build closure above.
        drop(transient_inputs);

        let (storage_buffer, storage_allocation, _storage_address) = storage.into_parts();

        Ok(Arc::new(Self {
            label: label.to_string(),
            kind,
            vulkan_device: Arc::clone(vulkan_device),
            handle,
            device_address,
            storage_buffer,
            storage_allocation: Some(storage_allocation),
            storage_size,
            referenced_blases,
            meshes_of_a_scene: None,
            held,
            submissions_reading_it: HostVulkanQueueSubmissionsUsingAResource::default(),
        }))
    }

    /// `VkAccelerationStructureKHR` handle. Used for descriptor writes and
    /// for queries; never destroy this directly. Engine-internal: returns
    /// a raw `vulkanalia` handle cdylibs cannot import.
    pub(crate) fn vk_handle(&self) -> vk::AccelerationStructureKHR {
        self.handle
    }

    /// The buffer the structure lies in, by which a barrier names it.
    pub(crate) fn storage_buffer(&self) -> vk::Buffer {
        self.storage_buffer
    }

    /// Device address of the AS. For a BLAS, this is the value placed in
    /// `VkAccelerationStructureInstanceKHR::accelerationStructureReference`
    /// when wiring it into a TLAS.
    pub(crate) fn device_address(&self) -> u64 {
        self.device_address
    }

    /// `BottomLevel` or `TopLevel`.
    pub(crate) fn kind(&self) -> AccelerationStructureKind {
        self.kind
    }

    /// Human-readable label used in diagnostics.
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    /// Every submission that read this structure so far.
    pub(crate) fn every_submission_reading_it(&self) -> HostVulkanQueueSubmissionsSnapshot {
        self.submissions_reading_it.every_submission_using_it()
    }

    /// Note `submission` as one reading this structure, and each BLAS this
    /// TLAS instances, which the trace reads through it.
    pub(crate) fn note_a_submission_reading_it(
        &self,
        submission: &HostVulkanQueueSubmissionsSnapshot,
    ) {
        self.submissions_reading_it
            .note_a_submission_using_it(submission);
        for blas in &self.referenced_blases {
            blas.host_inner().note_a_submission_reading_it(submission);
        }
    }

    /// Storage size in bytes (the size returned by
    /// `vkGetAccelerationStructureBuildSizesKHR` at build time).
    pub(crate) fn storage_size(&self) -> vk::DeviceSize {
        self.storage_size
    }
}

impl Drop for VulkanAccelerationStructureInner {
    fn drop(&mut self) {
        // A top-level structure's traces read the bottom-level ones it
        // instances, so those are let go of only after it is destroyed, and
        // never where the wait cannot tell that the GPU is done with them.
        let Ok(read_through_it) = self.submissions_reading_it.wait_before_it_is_destroyed(
            &self.vulkan_device,
            format_args!("Acceleration structure '{}'", self.label),
            (
                std::mem::take(&mut self.referenced_blases),
                self.meshes_of_a_scene.take(),
            ),
        ) else {
            return;
        };
        unsafe {
            let device = self.vulkan_device.device();
            device.destroy_acceleration_structure_khr(self.handle, None);
            if let Some(allocation) = self.storage_allocation.take() {
                self.vulkan_device
                    .allocator()
                    .destroy_buffer(self.storage_buffer, allocation);
            }
        }
        drop(read_through_it);
    }
}

impl std::fmt::Debug for VulkanAccelerationStructureInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanAccelerationStructureInner")
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field(
                "device_address",
                &format_args!("{:#x}", self.device_address),
            )
            .field("storage_size", &self.storage_size)
            .field("instances", &self.referenced_blases.len())
            .finish()
    }
}

fn create_one_shot_pool(
    device: &vulkanalia::Device,
    queue_family: u32,
    label: &str,
) -> Result<vk::CommandPool> {
    let info = vk::CommandPoolCreateInfo::builder()
        .queue_family_index(queue_family)
        .flags(vk::CommandPoolCreateFlags::TRANSIENT)
        .build();
    unsafe { device.create_command_pool(&info, None) }.map_err(|e| {
        Error::GpuError(format!(
            "AS one-shot pool '{label}': create_command_pool failed: {e}"
        ))
    })
}

fn allocate_one_shot_cmd(
    device: &vulkanalia::Device,
    pool: vk::CommandPool,
) -> Result<vk::CommandBuffer> {
    let info = vk::CommandBufferAllocateInfo::builder()
        .command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY)
        .command_buffer_count(1)
        .build();
    let buffers = unsafe { device.allocate_command_buffers(&info) }.map_err(|e| {
        Error::GpuError(format!(
            "AS one-shot cmd: allocate_command_buffers failed: {e}"
        ))
    })?;
    Ok(buffers[0])
}

/// Layout of `VkAccelerationStructureInstanceKHR` per the Vulkan spec
/// (`transform`, packed bitfields, `accelerationStructureReference`),
/// serialized into a flat `[u8; 64]`.
///
/// Working around a layout bug in `vulkanalia-sys` 0.35.0:
/// `vk::AccelerationStructureInstanceKHR` orders the fields
/// `transform`, `acceleration_structure_reference`, `bitfields0`,
/// `bitfields1` — putting `accel_ref` BEFORE the two bitfields. The
/// Vulkan C spec orders them the other way (transform, bitfields,
/// accel_ref). Because the struct is `#[repr(C)]` the GPU reads each
/// field at its spec-defined offset, so vulkanalia's struct writes
/// `accel_ref` at offset 48 and the bitfields at offsets 56/60 — but
/// the GPU reads bitfields at 48/52 and `accel_ref` at 56. The result
/// is a TLAS whose instances point at garbage BLAS addresses; every
/// ray misses, every frame is just the miss-shader output. Writing
/// the bytes manually in spec order sidesteps the bug entirely.
const INSTANCE_BYTES: usize = 64;

/// One instance, its bottom-level structure by address.
struct InstanceToSerialize {
    transform: [[f32; 4]; 3],
    custom_index: u32,
    mask: u8,
    sbt_record_offset: u32,
    flags: vk::GeometryInstanceFlagsKHR,
    bottom_level_address: u64,
}

impl InstanceToSerialize {
    fn of(described: &TlasInstanceDesc) -> Self {
        Self {
            transform: described.transform,
            custom_index: described.custom_index,
            mask: described.mask,
            sbt_record_offset: described.sbt_record_offset,
            flags: described.flags,
            bottom_level_address: described.blas.device_address(),
        }
    }
}

fn instance_bytes(desc: &InstanceToSerialize) -> [u8; INSTANCE_BYTES] {
    let mut out = [0u8; INSTANCE_BYTES];

    // bytes 0..48 — transform: row-major 3×4 floats.
    let mut off = 0;
    for row in 0..3 {
        for col in 0..4 {
            out[off..off + 4].copy_from_slice(&desc.transform[row][col].to_ne_bytes());
            off += 4;
        }
    }
    debug_assert_eq!(off, 48);

    // bytes 48..52 — instanceCustomIndex (24) + mask (8) packed u32.
    let custom_index = desc.custom_index & 0x00ff_ffff;
    let mask = (desc.mask as u32) << 24;
    out[48..52].copy_from_slice(&(custom_index | mask).to_ne_bytes());

    // bytes 52..56 — instanceShaderBindingTableRecordOffset (24) + flags (8) packed u32.
    let sbt = desc.sbt_record_offset & 0x00ff_ffff;
    let flags = (desc.flags.bits() & 0xff) << 24;
    out[52..56].copy_from_slice(&(sbt | flags).to_ne_bytes());

    // bytes 56..64 — accelerationStructureReference (BLAS device address).
    out[56..64].copy_from_slice(&desc.bottom_level_address.to_ne_bytes());

    out
}

#[cfg(test)]
mod tests;
