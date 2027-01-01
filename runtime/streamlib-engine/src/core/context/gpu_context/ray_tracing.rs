// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

impl GpuContext {
    /// Build a triangle-geometry bottom-level acceleration structure
    /// from CPU-side vertex + index data. Backs [`Self::create_ray_tracing_kernel`]
    /// — every TLAS instance references one of these BLAS handles.
    /// Returns a clean error when the device lacks RT support.
    pub fn build_triangles_blas(
        &self,
        label: &str,
        vertices: &[f32],
        indices: &[u32],
    ) -> Result<crate::vulkan::rhi::VulkanAccelerationStructure> {
        tracing::debug!(
            rhi_op = "build_triangles_blas",
            label,
            vertex_count = vertices.len() / 3,
            triangle_count = indices.len() / 3,
            "GpuContext::build_triangles_blas"
        );
        let vulkan_device = &self.device.inner;
        crate::vulkan::rhi::VulkanAccelerationStructure::build_triangles_blas(
            vulkan_device,
            label,
            vertices,
            indices,
        )
    }

    /// Build a top-level acceleration structure from a list of TLAS
    /// instances. Each instance references a BLAS the TLAS keeps alive
    /// for its lifetime. Returns a clean error when the device lacks
    /// RT support.
    pub fn build_tlas(
        &self,
        label: &str,
        instances: &[crate::vulkan::rhi::TlasInstanceDesc],
    ) -> Result<crate::vulkan::rhi::VulkanAccelerationStructure> {
        tracing::debug!(
            rhi_op = "build_tlas",
            label,
            instance_count = instances.len(),
            "GpuContext::build_tlas"
        );
        let vulkan_device = &self.device.inner;
        crate::vulkan::rhi::VulkanAccelerationStructure::build_tlas(vulkan_device, label, instances)
    }

    /// Build a top-level structure placing `placed` of `meshes`, each a run of
    /// `corners`, without waiting for the GPU: whatever is submitted to the
    /// graphics queue after this reads the scene built.
    /// [`Self::place_the_meshes_of_a_scene`] moves its meshes.
    pub(crate) fn build_scene_of_triangle_meshes(
        &self,
        label: &str,
        corners: &crate::vulkan::rhi::CornersOfAScene<'_>,
        meshes: &[crate::vulkan::rhi::TriangleMeshOfAScene],
        placed: &[crate::vulkan::rhi::MeshPlacedInAScene],
    ) -> Result<crate::vulkan::rhi::VulkanAccelerationStructure> {
        let (scene, in_flight) =
            crate::vulkan::rhi::VulkanAccelerationStructure::build_scene_of_triangle_meshes(
                &self.device.inner,
                label,
                corners,
                meshes,
                placed,
            )?;
        tracing::debug!(
            rhi_op = "build_scene_of_triangle_meshes",
            label,
            mesh_count = meshes.len(),
            placed_count = placed.len(),
            byte_size = scene.host_inner().storage_size_with_its_meshes(),
            "GpuContext::build_scene_of_triangle_meshes"
        );
        self.hold_until_the_submission_completes(
            GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(in_flight.submission),
            Box::new(in_flight),
        );
        Ok(scene)
    }

    /// Have `scene`, which [`Self::build_scene_of_triangle_meshes`] built, place
    /// `placed` instead, no more of them than it was built with, without waiting
    /// for the GPU: what was submitted before this reads the meshes where they
    /// were. Where `replaced_runs` names runs of what it holds placed, each its
    /// first and how many, `placed` replaces those and the others stay.
    pub(crate) fn place_the_meshes_of_a_scene(
        &self,
        scene: &crate::vulkan::rhi::VulkanAccelerationStructure,
        placed: &[crate::vulkan::rhi::MeshPlacedInAScene],
        replaced_runs: Option<&[[u32; 2]]>,
    ) -> Result<()> {
        let in_flight = scene
            .host_inner()
            .place_the_meshes_of_a_scene(placed, replaced_runs)?;
        self.hold_until_the_submission_completes(
            GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(in_flight.submission),
            Box::new(in_flight),
        );
        Ok(())
    }

    /// Whether the underlying GPU exposes the
    /// `VK_KHR_ray_tracing_pipeline` extension chain. RT-dependent
    /// consumers should check this before calling
    /// [`Self::create_ray_tracing_kernel`] /
    /// [`Self::build_triangles_blas`] / [`Self::build_tlas`].
    pub fn supports_ray_tracing_pipeline(&self) -> bool {
        self.device.inner.supports_ray_tracing_pipeline()
    }

    /// Take ownership of a freshly built acceleration structure and return the
    /// id a later trace names it by.
    ///
    /// Every call mints a fresh id: an acceleration structure holds device
    /// memory proportional to its mesh, so unlike a kernel it is registered
    /// rather than deduplicated by content.
    pub fn register_acceleration_structure(
        &self,
        acceleration_structure: crate::vulkan::rhi::VulkanAccelerationStructure,
    ) -> String {
        let acceleration_structure_id = uuid::Uuid::new_v4().to_string();
        self.acceleration_structure_registry.lock().insert(
            acceleration_structure_id.clone(),
            Arc::new(acceleration_structure),
        );
        acceleration_structure_id
    }

    /// Look up an acceleration structure a prior
    /// `register_acceleration_structure` returned the id of.
    pub fn acceleration_structure_by_id(
        &self,
        acceleration_structure_id: &str,
    ) -> Option<Arc<crate::vulkan::rhi::VulkanAccelerationStructure>> {
        self.acceleration_structure_registry
            .lock()
            .get(acceleration_structure_id)
            .map(Arc::clone)
    }

    /// Drop the registry's strong reference to an acceleration structure,
    /// answering whether an entry was there to drop.
    ///
    /// This is what a Rust caller's `VulkanAccelerationStructure` going out of
    /// scope does. The device memory returns once the last reference does — a
    /// TLAS holds its own reference to every BLAS it instances, so releasing a
    /// BLAS a scene still uses frees nothing until the scene goes too. A
    /// structure a trace may still read is kept until that trace completes.
    pub fn release_acceleration_structure(&self, acceleration_structure_id: &str) -> bool {
        let Some(released) = self
            .acceleration_structure_registry
            .lock()
            .remove(acceleration_structure_id)
        else {
            return false;
        };
        let submissions_reading_it = released.host_inner().every_submission_reading_it();
        self.let_go_once_the_submissions_using_it_complete(
            submissions_reading_it,
            Box::new(released),
        );
        true
    }
}
