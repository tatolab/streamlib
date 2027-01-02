// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Creating a DEVICE_LOCAL buffer no host mapping reaches, and the GPU
//! commands that zero it and copy bytes into it.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::rhi::BufferUsages;
use crate::core::{Error, Result};

use crate::vulkan::rhi::device::vulkan_device::VmaFrameAllocationSource;
use crate::vulkan::rhi::memory_and_buffers::vulkan_frame_allocation_device_memory_budget::DeviceMemoryBudgetAdmission;
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot, RhiCommandRecorder, VulkanAccess,
    VulkanBufferLike, VulkanStage,
};

use super::host_visible_buffer_creation_and_accessors::vk_buffer_usage_flags_of;
use super::{HostVisibleAllocationIntent, HostVulkanBuffer};

/// A copy of host bytes into a buffer, submitted and not waited for, with what
/// it runs from: let go of once `submission` has completed, as a drop before
/// that waits for it.
pub(crate) struct CopyIntoABufferInFlight {
    pub(crate) submission: HostVulkanQueueSubmissionsSnapshot,
    // Ahead of the staging, whose memory it reads until the drop has waited.
    _recorder: RhiCommandRecorder,
    _staging: HostVulkanBuffer,
}

impl HostVulkanBuffer {
    /// A buffer of `byte_size` bytes for `usages` that draws read geometry
    /// from, in DEVICE_LOCAL memory with no host mapping, never exported.
    ///
    /// Its contents are undefined until written; fill it with
    /// [`Self::zero_every_byte_on_the_gpu`] and
    /// [`Self::copy_in_from_buffer_on_the_gpu`] or
    /// [`Self::copy_in_from_host_bytes_on_the_gpu`].
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(byte_size))]
    pub fn new_geometry_for(
        vulkan_device: &Arc<HostVulkanDevice>,
        byte_size: u64,
        usages: BufferUsages,
    ) -> Result<Self> {
        const CONSTRUCTOR_LABEL: &str = "HostVulkanBuffer::new_geometry_for";
        if byte_size == 0 {
            return Err(Error::Configuration(format!(
                "{CONSTRUCTOR_LABEL}: byte_size must be > 0"
            )));
        }
        if usages.contains(BufferUsages::ACCELERATION_STRUCTURE_INPUT) {
            vulkan_device.refuse_without_the_ray_tracing_tier(
                "a buffer an acceleration-structure build reads",
            )?;
        }
        let usage = vk_buffer_usage_flags_of(usages);
        let buffer_info = vk::BufferCreateInfo::builder()
            .size(byte_size as vk::DeviceSize)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .build();
        let alloc_opts = vma::AllocationOptions {
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            memory_type_bits: device_local_memory_types_the_host_cannot_map(
                vulkan_device.allocator().get_memory_properties(),
            ),
            ..Default::default()
        };
        let (buffer, allocation) = vulkan_device
            .create_frame_buffer_within_the_device_memory_budget(
                DeviceMemoryBudgetAdmission::EngineAllocationTheDeviceMemoryBudgetNeverRefuses,
                VmaFrameAllocationSource::DefaultAllocator,
                &buffer_info,
                &alloc_opts,
                CONSTRUCTOR_LABEL,
                |e| Error::GpuError(format!("{CONSTRUCTOR_LABEL}: vmaCreateBuffer failed: {e}")),
            )?;

        Ok(Self::from_vma_allocation(
            vulkan_device,
            buffer,
            allocation,
            std::ptr::null_mut(),
            byte_size as vk::DeviceSize,
            usage,
        ))
    }

    /// Set every byte of this buffer to zero with GPU commands, and wait for
    /// them to finish.
    #[tracing::instrument(level = "debug", skip(self), fields(byte_size = self.size))]
    pub fn zero_every_byte_on_the_gpu(&self) -> Result<()> {
        // vkCmdFillBuffer writes whole 4-byte words, so a size that is not a
        // multiple of 4 leaves a tail it cannot reach; the tail is copied from
        // zeroed staging instead.
        let tail_byte_count = self.size % 4;
        let word_byte_count = self.size - tail_byte_count;
        let zeroed_tail_staging = match tail_byte_count {
            0 => None,
            _ => Some(Self::new_transient_upload_staging_holding(
                &self.vulkan_device,
                &[0; 3][..tail_byte_count as usize],
            )?),
        };
        self.write_on_the_gpu("zero_every_byte_on_the_gpu", |recorder| {
            recorder.record_zero_fill_of_buffer_words(self, 0, word_byte_count)?;
            match &zeroed_tail_staging {
                Some(zeroed_tail_staging) => recorder.record_copy_buffer_range_to_buffer(
                    zeroed_tail_staging,
                    0,
                    self,
                    word_byte_count,
                    tail_byte_count,
                ),
                None => Ok(()),
            }
        })
    }

    /// Copy `byte_count` bytes of `source` from `source_offset` into this
    /// buffer from `destination_offset` with a GPU copy, and wait for it to
    /// finish. `source` must be a buffer of this buffer's device created for
    /// copying from.
    #[tracing::instrument(level = "debug", skip(self, source), fields(byte_size = self.size))]
    pub fn copy_in_from_buffer_on_the_gpu(
        &self,
        destination_offset: u64,
        source: &(impl VulkanBufferLike + ?Sized),
        source_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        if !source.buffer_usages().contains(BufferUsages::COPY_SRC) {
            return Err(Error::Configuration(format!(
                "copy_in_from_buffer_on_the_gpu: the source buffer was created for {} only, not \
                 for copying from",
                source.buffer_usages()
            )));
        }
        self.write_on_the_gpu("copy_in_from_buffer_on_the_gpu", |recorder| {
            recorder.record_copy_buffer_range_to_buffer(
                source,
                source_offset,
                self,
                destination_offset,
                byte_count,
            )
        })
    }

    /// Copy `bytes` into this buffer from `destination_offset` through a
    /// transient host-visible staging buffer and a GPU copy, and wait for it
    /// to finish.
    #[tracing::instrument(level = "debug", skip(self, bytes), fields(byte_size = self.size, byte_count = bytes.len()))]
    pub fn copy_in_from_host_bytes_on_the_gpu(
        &self,
        destination_offset: u64,
        bytes: &[u8],
    ) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let staging = Self::new_transient_upload_staging_holding(&self.vulkan_device, bytes)?;
        self.copy_in_from_buffer_on_the_gpu(destination_offset, &staging, 0, bytes.len() as u64)
    }

    /// Submit a copy of `bytes` into this buffer from `destination_offset`
    /// through a transient host-visible staging buffer, without waiting for
    /// it: it runs after everything submitted to the graphics queue before it
    /// and ahead of everything after. The caller keeps this buffer and what is
    /// handed back until the copy has completed.
    #[tracing::instrument(level = "debug", skip(self, bytes), fields(byte_size = self.size, byte_count = bytes.len()))]
    pub(crate) fn submit_a_copy_in_of_host_bytes(
        &self,
        destination_offset: u64,
        bytes: &[u8],
    ) -> Result<CopyIntoABufferInFlight> {
        let trial = std::time::Instant::now();
        let staging = Self::new_transient_upload_staging_holding(&self.vulkan_device, bytes)?;
        crate::core::trial_times::since("refill, making the staging", trial);
        let trial = std::time::Instant::now();
        let mut recorder =
            self.record_a_write_on_the_gpu("submit_a_copy_in_of_host_bytes", |recorder| {
                recorder.record_copy_buffer_range_to_buffer(
                    &staging,
                    0,
                    self,
                    destination_offset,
                    bytes.len() as u64,
                )
            })?;
        crate::core::trial_times::since("refill, recording", trial);
        let trial = std::time::Instant::now();
        recorder.submit()?;
        crate::core::trial_times::since("refill, submitting", trial);
        self.fail_the_write_submitted_where_a_test_asked("submit_a_copy_in_of_host_bytes")?;
        Ok(CopyIntoABufferInFlight {
            submission: recorder.latest_submission(),
            _recorder: recorder,
            _staging: staging,
        })
    }

    /// The property flags of the memory type this buffer's allocation sits
    /// on. `None` for imported buffers, which have no VMA allocation here to
    /// read.
    #[cfg(test)]
    pub(crate) fn vma_allocation_memory_property_flags(&self) -> Option<vk::MemoryPropertyFlags> {
        let memory_type_index = self.vma_allocation_memory_type_index()?;
        let memory_properties = self.vulkan_device.allocator().get_memory_properties();
        (memory_type_index < memory_properties.memory_type_count)
            .then(|| memory_properties.memory_types[memory_type_index as usize].property_flags)
    }

    /// The `byte_count` bytes this buffer holds from `byte_offset`, read back
    /// through a GPU copy into a host-visible buffer, which reaches a buffer
    /// no host mapping does.
    #[cfg(test)]
    pub(crate) fn read_back_on_the_gpu(
        &self,
        byte_offset: u64,
        byte_count: u64,
    ) -> Result<Vec<u8>> {
        let readback =
            Self::new_host_visible_for(&self.vulkan_device, byte_count, BufferUsages::COPY_DST)?;
        let mut recorder = RhiCommandRecorder::new(&self.vulkan_device, "read_back_on_the_gpu")?;
        recorder.begin()?;
        recorder.record_buffer_barrier_before_a_transfer_read(self)?;
        recorder.record_copy_buffer_range_to_buffer(self, byte_offset, &readback, 0, byte_count)?;
        recorder.record_buffer_barrier_before_a_host_read(&readback)?;
        recorder.submit_and_wait()?;
        // SAFETY: the readback is persistently mapped and `byte_count` bytes
        // long, and the copy into it has finished.
        Ok(
            unsafe { std::slice::from_raw_parts(readback.mapped_ptr, byte_count as usize) }
                .to_vec(),
        )
    }

    /// Panic naming `what` unless this buffer sits on a DEVICE_LOCAL memory
    /// type, and one the host cannot map wherever its device has such a type:
    /// the host-visible window of a discrete GPU is DEVICE_LOCAL too.
    #[cfg(test)]
    pub(crate) fn assert_placed_where_only_the_gpu_reaches(&self, what: &str) {
        let property_flags = self
            .vma_allocation_memory_property_flags()
            .unwrap_or_else(|| panic!("{what} is a VMA allocation"));
        assert!(
            property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL),
            "{what} sits on a DEVICE_LOCAL memory type: {property_flags:?}"
        );
        let device_has_device_local_memory_the_host_cannot_map =
            device_local_memory_types_the_host_cannot_map(
                self.vulkan_device.allocator().get_memory_properties(),
            ) != 0;
        if device_has_device_local_memory_the_host_cannot_map {
            assert!(
                !property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE),
                "{what} sits outside the host-visible window: {property_flags:?}"
            );
        }
    }

    /// Record the transfer writes `record_the_writes` makes into this buffer,
    /// submit them, and wait for them to finish.
    fn write_on_the_gpu(
        &self,
        label: &str,
        record_the_writes: impl FnOnce(&mut RhiCommandRecorder) -> Result<()>,
    ) -> Result<()> {
        self.record_a_write_on_the_gpu(label, record_the_writes)?
            .submit_and_wait()?;
        self.fail_the_write_submitted_where_a_test_asked(label)
    }

    /// Record the transfer writes `record_the_writes` makes into this buffer
    /// between a barrier after every earlier access to it, a draw's vertex
    /// fetch included, and one publishing the writes to whoever reads next,
    /// for the caller to submit.
    fn record_a_write_on_the_gpu(
        &self,
        label: &str,
        record_the_writes: impl FnOnce(&mut RhiCommandRecorder) -> Result<()>,
    ) -> Result<RhiCommandRecorder> {
        let mut recorder = RhiCommandRecorder::new(&self.vulkan_device, label)?;
        recorder.begin()?;
        recorder.record_buffer_barrier(
            self,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_WRITE,
        )?;
        record_the_writes(&mut recorder)?;
        recorder.record_buffer_barrier_publishing_a_transfer_write(self)?;
        Ok(recorder)
    }

    /// Fail a write into this buffer whose commands `label` submitted, where a
    /// test asked for it by [`Self::fail_the_next_gpu_write_after_submission`].
    #[cfg_attr(
        not(test),
        allow(
            clippy::unused_self,
            reason = "only a test asks for the failure, by the buffer"
        )
    )]
    fn fail_the_write_submitted_where_a_test_asked(&self, label: &str) -> Result<()> {
        #[cfg(test)]
        if super::gpu_write_failing_after_submission::taken_for(self.buffer()) {
            return Err(Error::GpuError(format!(
                "{label}: the write was submitted and then failed, as a test asked"
            )));
        }
        #[cfg(not(test))]
        let _ = label;
        Ok(())
    }

    /// Make this buffer's next GPU write fail once its commands were submitted
    /// and waited on, so the bytes land while the write reports a failure.
    #[cfg(test)]
    pub(crate) fn fail_the_next_gpu_write_after_submission(&self) {
        super::gpu_write_failing_after_submission::arm_for(self.buffer());
    }

    /// A private host-visible buffer a GPU copy reads `bytes` from.
    fn new_transient_upload_staging_holding(
        vulkan_device: &Arc<HostVulkanDevice>,
        bytes: &[u8],
    ) -> Result<Self> {
        let staging = Self::new_host_visible_with_usage(
            vulkan_device,
            bytes.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            HostVisibleAllocationIntent::SequentialWritePrivate,
            DeviceMemoryBudgetAdmission::EngineAllocationTheDeviceMemoryBudgetNeverRefuses,
            "HostVulkanBuffer::new_transient_upload_staging_holding",
        )?;
        // SAFETY: the staging was just created `bytes.len()` bytes long and
        // persistently mapped (its constructor refuses a null mapping), and
        // `bytes` is a separate allocation.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), staging.mapped_ptr, bytes.len()) };
        Ok(staging)
    }
}

/// The memory types `vmaCreateBuffer` may choose among for a buffer only the
/// GPU touches: the DEVICE_LOCAL types the host cannot map, or every type on a
/// device with none, such as one whose memory the host and GPU share.
///
/// A discrete GPU without Resizable BAR exposes its host-visible
/// DEVICE_LOCAL memory as a small window of its own heap, which VMA would
/// otherwise be free to choose and fill.
pub(super) fn device_local_memory_types_the_host_cannot_map(
    memory_properties: &vk::PhysicalDeviceMemoryProperties,
) -> u32 {
    memory_properties.memory_types[..memory_properties.memory_type_count as usize]
        .iter()
        .enumerate()
        .filter(|(_, memory_type)| {
            memory_type
                .property_flags
                .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                && !memory_type
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
        })
        .fold(0, |memory_type_bits, (memory_type_index, _)| {
            memory_type_bits | (1 << memory_type_index)
        })
}
