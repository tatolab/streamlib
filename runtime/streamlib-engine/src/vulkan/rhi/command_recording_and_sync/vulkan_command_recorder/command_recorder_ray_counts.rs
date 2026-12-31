// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers the passes of a recorder's recordings count their rays in, on the card, and the
//! copies of them the processor reads.

use super::*;
use crate::core::rhi::{BINDING_OF_THE_RAY_COUNT, BufferUsages};
use crate::vulkan::rhi::{HostVulkanBuffer, create_the_set_layout_of_a_ray_count};

/// How many bytes one number is.
const BYTES_OF_A_COUNT: u64 = std::mem::size_of::<u32>() as u64;

pub(super) struct RayCountsOfARecorder {
    device: vulkanalia::Device,
    /// A number for each pass, as close to one another as a descriptor's offsets may be.
    on_the_card: HostVulkanBuffer,
    /// Those of the latest submission, one after another.
    read_by_the_processor: HostVulkanBuffer,
    bytes_between_counts: u64,
    through: DescriptorSetOverTheCounts,
}

/// A descriptor set over one number, at the offset it is bound with, and what it is made from.
struct DescriptorSetOverTheCounts {
    set_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
}

impl RayCountsOfARecorder {
    pub(super) fn for_passes(
        vulkan_device: &Arc<HostVulkanDevice>,
        most_passes: u32,
    ) -> Result<Self> {
        let device = vulkan_device.device().clone();
        let bytes_between_counts = vulkan_device
            .min_storage_buffer_offset_alignment()
            .max(BYTES_OF_A_COUNT);
        let on_the_card = HostVulkanBuffer::new_geometry_for(
            vulkan_device,
            bytes_between_counts * u64::from(most_passes),
            BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        )?;
        let read_by_the_processor = HostVulkanBuffer::new_storage_buffer_host_cached_for_cpu_reads(
            vulkan_device,
            BYTES_OF_A_COUNT * u64::from(most_passes),
        )?;
        let through = DescriptorSetOverTheCounts::made_for(&device, &on_the_card)?;
        Ok(Self {
            device,
            on_the_card,
            read_by_the_processor,
            bytes_between_counts,
            through,
        })
    }

    /// Start every number from zero in the recording opened on `command_buffer`.
    pub(super) fn start_from_zero(&self, command_buffer: vk::CommandBuffer) {
        unsafe {
            self.device.cmd_fill_buffer(
                command_buffer,
                self.on_the_card.buffer(),
                0,
                vk::WHOLE_SIZE,
                0,
            );
        }
        self.record_a_barrier(
            command_buffer,
            // Drivers and validation differ in whether a fill is a clear or a copy; this is both.
            (
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE,
            ),
            (
                vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::SHADER_STORAGE_WRITE,
            ),
        );
    }

    /// Copy the numbers of `passes` to where the processor reads them, once those have run.
    pub(super) fn copy_to_where_the_processor_reads(
        &self,
        command_buffer: vk::CommandBuffer,
        passes: impl Iterator<Item = u32>,
    ) {
        let regions: Vec<_> = passes
            .map(|pass| vk::BufferCopy {
                src_offset: u64::from(pass) * self.bytes_between_counts,
                dst_offset: u64::from(pass) * BYTES_OF_A_COUNT,
                size: BYTES_OF_A_COUNT,
            })
            .collect();
        if regions.is_empty() {
            return;
        }
        self.record_a_barrier(
            command_buffer,
            (
                vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::SHADER_STORAGE_WRITE,
            ),
            (
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            ),
        );
        unsafe {
            self.device.cmd_copy_buffer(
                command_buffer,
                self.on_the_card.buffer(),
                self.read_by_the_processor.buffer(),
                &regions,
            );
        }
        self.record_a_barrier(
            command_buffer,
            (
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_WRITE,
            ),
            (vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ),
        );
    }

    /// `kernel` recorded so that it counts its rays as pass `pass` of the recording, where it
    /// traces any.
    pub(super) fn counting_the_rays_of(
        &self,
        kernel: &VulkanComputeKernel,
        pass: u32,
    ) -> Option<PassCountingItsRays> {
        kernel
            .host_inner()
            .counting_its_rays_in(self.through.set, pass * self.bytes_between_counts as u32)
    }

    /// The rays pass `pass` of the latest submission traced. Read once that submission has
    /// completed, for a pass whose number it copied.
    pub(super) fn traced_by(&self, pass: u32) -> u64 {
        let counts = self.read_by_the_processor.mapped_ptr().cast::<u32>();
        // SAFETY: the buffer is mapped as long as it lives and holds a number for each pass there
        // is room for, and the submission writing this one has completed.
        u64::from(unsafe { counts.add(pass as usize).read_volatile() })
    }

    fn record_a_barrier(
        &self,
        command_buffer: vk::CommandBuffer,
        (after_stage, after_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
        (before_stage, before_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
    ) {
        let barriers = [vk::MemoryBarrier2::builder()
            .src_stage_mask(after_stage)
            .src_access_mask(after_access)
            .dst_stage_mask(before_stage)
            .dst_access_mask(before_access)];
        let dependency = vk::DependencyInfo::builder().memory_barriers(&barriers);
        unsafe {
            self.device
                .cmd_pipeline_barrier2(command_buffer, &dependency);
        }
    }
}

impl Drop for RayCountsOfARecorder {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_descriptor_pool(self.through.pool, None);
            self.device
                .destroy_descriptor_set_layout(self.through.set_layout, None);
        }
    }
}

impl DescriptorSetOverTheCounts {
    fn made_for(device: &vulkanalia::Device, counts: &HostVulkanBuffer) -> Result<Self> {
        let set_layout = create_the_set_layout_of_a_ray_count(device)?;
        let (pool, set) = a_descriptor_set_of(device, set_layout).inspect_err(|_| unsafe {
            device.destroy_descriptor_set_layout(set_layout, None);
        })?;
        let one_count = [vk::DescriptorBufferInfo {
            buffer: counts.buffer(),
            offset: 0,
            range: BYTES_OF_A_COUNT,
        }];
        let write = vk::WriteDescriptorSet::builder()
            .dst_set(set)
            .dst_binding(BINDING_OF_THE_RAY_COUNT)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER_DYNAMIC)
            .buffer_info(&one_count);
        unsafe { device.update_descriptor_sets(&[write], &[] as &[vk::CopyDescriptorSet]) };
        Ok(Self {
            set_layout,
            pool,
            set,
        })
    }
}

/// The one descriptor set of a pool made for it.
fn a_descriptor_set_of(
    device: &vulkanalia::Device,
    set_layout: vk::DescriptorSetLayout,
) -> Result<(vk::DescriptorPool, vk::DescriptorSet)> {
    let refused = |what: &str, e: vk::ErrorCode| {
        Error::GpuError(format!("ray counts of passes: {what}: {e}"))
    };
    let pool_sizes = [vk::DescriptorPoolSize {
        type_: vk::DescriptorType::STORAGE_BUFFER_DYNAMIC,
        descriptor_count: 1,
    }];
    let pool_info = vk::DescriptorPoolCreateInfo::builder()
        .max_sets(1)
        .pool_sizes(&pool_sizes);
    let pool = unsafe { device.create_descriptor_pool(&pool_info, None) }
        .map_err(|e| refused("vkCreateDescriptorPool", e))?;
    let set_layouts = [set_layout];
    let info = vk::DescriptorSetAllocateInfo::builder()
        .descriptor_pool(pool)
        .set_layouts(&set_layouts);
    let sets = unsafe { device.allocate_descriptor_sets(&info) }
        .inspect_err(|_| unsafe { device.destroy_descriptor_pool(pool, None) })
        .map_err(|e| refused("vkAllocateDescriptorSets", e))?;
    Ok((pool, sets[0]))
}
