// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Acceleration-structure builds, and the barriers around them.

use super::*;

/// One build of one geometry into the structure its `geometry_info` names,
/// all but its geometry pointer filled in.
pub(crate) struct AccelerationStructureBuildToRecord {
    pub(crate) geometry_info: vk::AccelerationStructureBuildGeometryInfoKHR,
    pub(crate) geometry: vk::AccelerationStructureGeometryKHR,
    pub(crate) primitive_count: u32,
    pub(crate) first_vertex: u32,
}

impl RhiCommandRecorderInner {
    /// Record `builds`, which run in no order among themselves, behind a
    /// barrier after every earlier command: what they read is as it was last
    /// written, and what they write is read no more.
    pub(crate) fn record_acceleration_structure_builds(
        &mut self,
        builds: &[AccelerationStructureBuildToRecord],
    ) -> Result<()> {
        self.expect_recording("record_acceleration_structure_builds")?;
        self.record_a_memory_barrier(
            (
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE,
            ),
            (
                vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR
                    | vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR
                    | vk::AccessFlags2::SHADER_READ,
            ),
        );
        self.record_acceleration_structure_builds_behind_no_barrier(builds);
        Ok(())
    }

    /// Record `builds` as [`Self::record_acceleration_structure_builds`] does,
    /// behind only what the caller recorded. The command buffer is recording.
    fn record_acceleration_structure_builds_behind_no_barrier(
        &mut self,
        builds: &[AccelerationStructureBuildToRecord],
    ) {
        let geometry_infos: Vec<vk::AccelerationStructureBuildGeometryInfoKHR> = builds
            .iter()
            .map(|build| {
                let mut geometry_info = build.geometry_info;
                geometry_info.geometry_count = 1;
                geometry_info.geometries = &raw const build.geometry;
                geometry_info
            })
            .collect();
        let ranges: Vec<vk::AccelerationStructureBuildRangeInfoKHR> = builds
            .iter()
            .map(|build| vk::AccelerationStructureBuildRangeInfoKHR {
                primitive_count: build.primitive_count,
                primitive_offset: 0,
                first_vertex: build.first_vertex,
                transform_offset: 0,
            })
            .collect();
        // vulkanalia's wrapper hands the driver Rust's two-word slice
        // references where the C signature takes thin pointers, so the thin
        // pointers are laid out here and the function pointer called directly.
        let range_of_each: Vec<*const vk::AccelerationStructureBuildRangeInfoKHR> =
            ranges.iter().map(std::ptr::from_ref).collect();
        if !geometry_infos.is_empty() {
            // SAFETY: the command buffer is recording, and every array the call
            // reads outlives it.
            unsafe {
                (self.device.commands().cmd_build_acceleration_structures_khr)(
                    self.command_buffer,
                    geometry_infos.len() as u32,
                    geometry_infos.as_ptr(),
                    range_of_each.as_ptr(),
                );
            }
        }
        for build in builds {
            self.work_known
                .add(WorkKnownWhileRecording::acceleration_structure_build_of(
                    &build.geometry_info,
                    build.primitive_count,
                ));
        }
    }

    /// Record each of `groups`, whose builds run in no order among themselves,
    /// after the builds recorded before it, and then `top_level`, which
    /// instances what they built: what waits is the builds after them and the
    /// rays traced later, and nothing else. The caller has ordered what the
    /// builds read, and the rays traced earlier, ahead of them; `top_level`
    /// itself is made visible to nothing here.
    pub(crate) fn record_meshes_built_again_and_placed(
        &mut self,
        groups: &[Vec<AccelerationStructureBuildToRecord>],
        top_level: AccelerationStructureBuildToRecord,
    ) -> Result<()> {
        self.expect_recording("record_meshes_built_again_and_placed")?;
        let builds = vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR;
        let read = vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR;
        let written = vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR;
        for group in groups {
            // Each group works in the scratch the one before it did.
            self.record_a_memory_barrier((builds, read | written), (builds, read | written));
            self.record_acceleration_structure_builds_behind_no_barrier(group);
        }
        self.record_a_memory_barrier(
            (builds, read | written),
            (
                builds
                    | vk::PipelineStageFlags2::COMPUTE_SHADER
                    | vk::PipelineStageFlags2::RAY_TRACING_SHADER_KHR,
                read | written,
            ),
        );
        self.record_acceleration_structure_builds_behind_no_barrier(&[top_level]);
        Ok(())
    }

    /// Make every structure built so far visible to whatever reads one next: a
    /// build instancing it, a trace, and a shader's inline ray query.
    pub(crate) fn record_acceleration_structures_built_before_they_are_read(
        &mut self,
    ) -> Result<()> {
        self.expect_recording("record_acceleration_structures_built_before_they_are_read")?;
        self.record_a_memory_barrier(
            (
                vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR,
            ),
            (
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR
                    | vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR,
            ),
        );
        Ok(())
    }

    fn record_a_memory_barrier(
        &self,
        (from_stage, from_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
        (to_stage, to_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
    ) {
        let barriers = [vk::MemoryBarrier2::builder()
            .src_stage_mask(from_stage)
            .src_access_mask(from_access)
            .dst_stage_mask(to_stage)
            .dst_access_mask(to_access)
            .build()];
        let dependency = vk::DependencyInfo::builder().memory_barriers(&barriers);
        // SAFETY: the command buffer is recording, which each caller checked.
        unsafe {
            self.device
                .cmd_pipeline_barrier2(self.command_buffer, &dependency);
        }
    }
}
