// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Buffers that cross a process as opaque handles: their creation, export and import.

use std::sync::Arc;

use streamlib_consumer_rhi::opaque_handle::{
    OPAQUE_HANDLE_MEMORY_EXTENSION, OPAQUE_MEMORY_HANDLE_TYPE, OwnedOpaqueHandle,
    export_an_opaque_handle_to_memory,
};
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::rhi::RhiExternalHandle;
use crate::core::{Error, Result};

use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::device::vulkan_device::VmaFrameAllocationSource;
use crate::vulkan::rhi::device::vulkan_device::{
    MappedOpaqueHandleBufferHostAccessPattern, VmaExportPoolPinnedToOneMemoryType,
};
use crate::vulkan::rhi::memory_and_buffers::vulkan_frame_allocation_device_memory_budget::DeviceMemoryBudgetAdmission;

use super::imported_plane::create_bind_and_map_imported_plane;
use super::{
    BatchesAndRewritesOfABuffer, HostVulkanBuffer, HostVulkanBufferMemoryOrigin,
    TRANSFER_AND_STORAGE_BUFFER_USAGE,
};

impl HostVulkanBuffer {
    /// The `HostVulkanDevice` this buffer was allocated from — its owning
    /// device. Callers exporting an opaque handle bind the CUDA context to
    /// this device's `physical_device_uuid()`, never the UUID of some
    /// other (e.g. the current `GpuContext`'s) device.
    pub(crate) fn vulkan_device(&self) -> &Arc<HostVulkanDevice> {
        &self.vulkan_device
    }

    /// Create a new opaque-handle-exportable HOST_VISIBLE staging buffer via
    /// the device's dedicated [`HostVulkanDevice::opaque_handle_buffer_pool`].
    ///
    /// Companion to [`Self::new`]: same memory shape (HOST_VISIBLE +
    /// HOST_COHERENT, persistently mapped), but the export pool's
    /// chained `VkExportMemoryAllocateInfo::handleTypes` carries
    /// [`OPAQUE_MEMORY_HANDLE_TYPE`], the handle type CUDA / OpenCL interop
    /// expects for `cudaImportExternalMemory` (and analogous OpenCL APIs).
    ///
    /// Returns `Err` when the device's opaque-handle pool is unavailable
    /// (external memory unsupported, or pool construction failed at
    /// device init). Callers must NOT silently fall back to a
    /// non-exportable allocation — the resulting buffer would be
    /// unusable for CUDA / OpenCL interop and the failure would
    /// surface only at export time.
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(size))]
    pub fn new_exported_as_an_opaque_handle(
        vulkan_device: &Arc<HostVulkanDevice>,
        size: u64,
    ) -> Result<Self> {
        let opaque_handle_buffer_pool = vulkan_device
            .opaque_handle_buffer_pool_pinned_to_one_memory_type()
            .ok_or_else(|| {
                Error::GpuError(
                    "opaque-handle buffer pool unavailable — external memory unsupported \
                     or pool construction failed; CUDA / OpenCL interop requires this pool"
                        .into(),
                )
            })?;
        Self::new_exported_as_an_opaque_handle_from_pool(
            vulkan_device,
            size,
            opaque_handle_buffer_pool,
            MappedOpaqueHandleBufferHostAccessPattern::SequentialWrite,
            "HostVulkanBuffer::new_exported_as_an_opaque_handle",
        )
    }

    /// Create a new opaque-handle-exportable HOST_VISIBLE staging buffer on a
    /// HOST_CACHED memory type, for a consumer that *reads* the mapping.
    ///
    /// Same opaque-handle export semantics as [`Self::new_exported_as_an_opaque_handle`],
    /// so the check-out and import path is identical; only the memory
    /// properties differ, and with them how fast a CPU reader traverses
    /// the mapping.
    ///
    /// Falls back to [`Self::new_exported_as_an_opaque_handle`] on a device with no
    /// cached exportable memory type.
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(size))]
    pub fn new_exported_as_an_opaque_handle_host_cached(
        vulkan_device: &Arc<HostVulkanDevice>,
        size: u64,
    ) -> Result<Self> {
        match vulkan_device.opaque_handle_buffer_pool_host_cached_pinned_to_one_memory_type() {
            Some(opaque_handle_buffer_pool_host_cached) => {
                Self::new_exported_as_an_opaque_handle_from_pool(
                    vulkan_device,
                    size,
                    opaque_handle_buffer_pool_host_cached,
                    MappedOpaqueHandleBufferHostAccessPattern::Random,
                    "HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached",
                )
            }
            None => Self::new_exported_as_an_opaque_handle(vulkan_device, size),
        }
    }

    /// Allocate a mapped opaque-handle-exportable HOST_VISIBLE buffer from
    /// `pool` under `host_access_pattern`.
    ///
    /// `export_pool` must have been probed with the same `host_access_pattern`
    /// and the same usage flags: a VMA pool is pinned to one memory type
    /// index, and a mismatch between the probe's `memoryTypeBits` and
    /// this buffer's trips VUID-vkBindBufferMemory-memory-01035.
    fn new_exported_as_an_opaque_handle_from_pool(
        vulkan_device: &Arc<HostVulkanDevice>,
        size: u64,
        export_pool: &VmaExportPoolPinnedToOneMemoryType,
        host_access_pattern: MappedOpaqueHandleBufferHostAccessPattern,
        constructor_label: &'static str,
    ) -> Result<Self> {
        if size == 0 {
            return Err(Error::Configuration(format!(
                "{constructor_label}: size must be > 0"
            )));
        }
        let size = size as vk::DeviceSize;

        let mut external_buffer_info = vk::ExternalMemoryBufferCreateInfo::builder()
            .handle_types(OPAQUE_MEMORY_HANDLE_TYPE)
            .build();

        let buffer_info = vk::BufferCreateInfo::builder()
            .size(size)
            .usage(TRANSFER_AND_STORAGE_BUFFER_USAGE)
            .sharing_mode(vulkan_device.sharing_mode_of_a_resource_both_queues_use())
            .queue_family_indices(vulkan_device.queue_families_sharing_a_resource())
            .push_next(&mut external_buffer_info);

        let alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY
                | host_access_pattern.vma_allocation_create_flags(),
            required_flags: vk::MemoryPropertyFlags::HOST_VISIBLE
                | vk::MemoryPropertyFlags::HOST_COHERENT,
            ..Default::default()
        };

        let (buffer, allocation) = vulkan_device
            .create_frame_buffer_within_the_device_memory_budget(
                DeviceMemoryBudgetAdmission::FrameRefusedPastTheDeviceMemoryBudget,
                VmaFrameAllocationSource::ExportPool(export_pool),
                &buffer_info,
                &alloc_opts,
                constructor_label,
                |e| {
                    Error::GpuError(format!(
                        "{constructor_label}: failed to create the opaque-handle exportable buffer: {e}"
                    ))
                },
            )?;

        let allocator = vulkan_device.allocator();
        let alloc_info = allocator.get_allocation_info(allocation);
        let mapped_ptr = alloc_info.pMappedData.cast::<u8>();
        if mapped_ptr.is_null() {
            unsafe { allocator.destroy_buffer(buffer, allocation) };
            return Err(Error::GpuError(format!(
                "{constructor_label}: VMA mapped pointer is null — expected persistent mapping"
            )));
        }

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer,
            allocation: Some(allocation),
            imported_memory: None,
            memory_origin: HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueHandle,
            opaque_handle_kept_between_exports: Default::default(),
            imported_host_range_owner: None,
            mapped_ptr,
            extra_imported_planes: Vec::new(),
            size,
            usage: TRANSFER_AND_STORAGE_BUFFER_USAGE,
            completion_timeline: std::sync::OnceLock::new(),
            batches_and_rewrites: BatchesAndRewritesOfABuffer::default(),
            is_shared_between_queue_families: vulkan_device.queues_share_the_resources_both_use(),
        })
    }

    /// Allocate an opaque-handle-exportable, **DEVICE_LOCAL** `VkBuffer` from
    /// the device's [`HostVulkanDevice::opaque_handle_buffer_pool_device_local`].
    ///
    /// GPU-resident sibling of [`Self::new_exported_as_an_opaque_handle`]: same
    /// opaque-handle export semantics, same usage flags, but the underlying
    /// memory lives in VRAM rather than pinned host. The returned buffer's
    /// [`Self::mapped_ptr`] is `null` — callers must populate it via
    /// `vkCmdCopyImageToBuffer` / `vkCmdBlitImage` from a host-side
    /// pipeline step before signaling the consumer's timeline.
    ///
    /// Use this for hot-path camera→cuda flows where pinned-host PCIe
    /// bandwidth is the bottleneck. CUDA classifies the imported memory
    /// as `cudaMemoryTypeDevice` (DLPack `kDLCUDA`) automatically via
    /// `cudaPointerGetAttributes` on `cudaExternalMemoryGetMappedBuffer`'s
    /// returned pointer, so no separate handle-type wire flag is needed.
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(size))]
    pub fn new_exported_as_an_opaque_handle_device_local(
        vulkan_device: &Arc<HostVulkanDevice>,
        size: u64,
    ) -> Result<Self> {
        if size == 0 {
            return Err(Error::Configuration(
                "HostVulkanBuffer::new_exported_as_an_opaque_handle_device_local: size must be > 0"
                    .into(),
            ));
        }
        let size = size as vk::DeviceSize;

        let mut external_buffer_info = vk::ExternalMemoryBufferCreateInfo::builder()
            .handle_types(OPAQUE_MEMORY_HANDLE_TYPE)
            .build();

        let buffer_info = vk::BufferCreateInfo::builder()
            .size(size)
            .usage(TRANSFER_AND_STORAGE_BUFFER_USAGE)
            .sharing_mode(vulkan_device.sharing_mode_of_a_resource_both_queues_use())
            .queue_family_indices(vulkan_device.queue_families_sharing_a_resource())
            .push_next(&mut external_buffer_info);

        let alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };

        let opaque_handle_buffer_pool_device_local = vulkan_device
            .opaque_handle_buffer_pool_device_local_pinned_to_one_memory_type()
            .ok_or_else(|| {
                Error::GpuError(
                    "DEVICE_LOCAL opaque-handle buffer pool unavailable — external memory \
                     unsupported or pool construction failed; GPU-resident CUDA interop \
                     requires this pool"
                        .into(),
                )
            })?;
        let (buffer, allocation) = vulkan_device
            .create_frame_buffer_within_the_device_memory_budget(
                DeviceMemoryBudgetAdmission::FrameRefusedPastTheDeviceMemoryBudget,
                VmaFrameAllocationSource::ExportPool(opaque_handle_buffer_pool_device_local),
                &buffer_info,
                &alloc_opts,
                "HostVulkanBuffer::new_exported_as_an_opaque_handle_device_local",
                |e| {
                    Error::GpuError(format!(
                        "Failed to create DEVICE_LOCAL opaque-handle exportable buffer: {e}"
                    ))
                },
            )?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer,
            allocation: Some(allocation),
            imported_memory: None,
            memory_origin: HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueHandle,
            opaque_handle_kept_between_exports: Default::default(),
            imported_host_range_owner: None,
            mapped_ptr: std::ptr::null_mut(),
            extra_imported_planes: Vec::new(),
            size,
            usage: TRANSFER_AND_STORAGE_BUFFER_USAGE,
            completion_timeline: std::sync::OnceLock::new(),
            batches_and_rewrites: BatchesAndRewritesOfABuffer::default(),
            is_shared_between_queue_families: vulkan_device.queues_share_the_resources_both_use(),
        })
    }

    /// Export the buffer's memory as a new opaque handle.
    ///
    /// Only a buffer from the opaque-handle export pools has one; any other
    /// is refused.
    pub fn export_opaque_handle_to_memory(&self) -> Result<OwnedOpaqueHandle> {
        if self.memory_origin != HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueHandle
        {
            return Err(Error::GpuError(
                "HostVulkanBuffer::export_opaque_handle_to_memory: buffer was not created \
                 with `new_exported_as_an_opaque_handle`, so its memory exports no opaque handle"
                    .into(),
            ));
        }
        let allocation = self.allocation.as_ref().ok_or_else(|| {
            Error::GpuError(
                "HostVulkanBuffer::export_opaque_handle_to_memory: buffer has no VMA allocation"
                    .into(),
            )
        })?;
        let memory = self
            .vulkan_device
            .allocator()
            .get_allocation_info(*allocation)
            .deviceMemory;
        // SAFETY: an opaque-handle export pool made `memory` on this device, exportable as one.
        unsafe {
            export_an_opaque_handle_to_memory(
                self.vulkan_device.device(),
                memory,
                &self.opaque_handle_kept_between_exports,
            )
        }
        .map_err(|e| {
            Error::GpuError(format!(
                "the buffer's memory did not export an opaque handle: {e}"
            ))
        })
    }

    /// Export this buffer as the external handle its allocation has: an
    /// opaque handle for one from [`Self::new_exported_as_an_opaque_handle`],
    /// a DMA-BUF for any other on Linux, and a refusal elsewhere.
    #[tracing::instrument(level = "trace", skip(self), fields(size = self.size, memory_origin = ?self.memory_origin))]
    pub fn export_external_handle(&self) -> Result<RhiExternalHandle> {
        let size = self.size() as usize;
        if self.memory_origin == HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueHandle
        {
            let exporting_allocation_memory_type_index =
                self.vma_allocation_memory_type_index().ok_or_else(|| {
                    Error::GpuError(
                        "HostVulkanBuffer::export_external_handle: an opaque-handle export has \
                         no VMA allocation to state a memory type index from"
                            .into(),
                    )
                })?;
            return Ok(RhiExternalHandle::OpaqueHandle {
                opaque_handle: self.export_opaque_handle_to_memory()?,
                size,
                exporting_allocation_memory_type_index,
            });
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::FromRawFd as _;

            // SAFETY: the export mints a fresh fd and hands it to no one else.
            let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(self.export_dma_buf_fd()?) };
            Ok(RhiExternalHandle::DmaBuf { fd, size })
        }
        #[cfg(target_os = "windows")]
        Err(Error::NotSupported(format!(
            "HostVulkanBuffer::export_external_handle: this buffer's memory on {} belongs to this \
             process alone",
            self.vulkan_device.name()
        )))
    }

    /// Import single-plane memory from an opaque handle as a mapped HOST_VISIBLE `VkBuffer`,
    /// binding the memory type index the exporter allocated from.
    ///
    /// `stated_memory_type_index` is the registration's
    /// `vk_memory_type_index`. Refused by name before any Vulkan call on a
    /// device without external memory, and before the driver is given the handle
    /// when the buffer cannot bind that type or the type is not HOST_VISIBLE
    /// and HOST_COHERENT, which a mapped read needs.
    #[tracing::instrument(
        level = "trace",
        skip(vulkan_device, opaque_handle),
        fields(allocation_size)
    )]
    pub fn from_opaque_handle_at_stated_memory_type_index(
        vulkan_device: &Arc<HostVulkanDevice>,
        opaque_handle: OwnedOpaqueHandle,
        allocation_size: vk::DeviceSize,
        stated_memory_type_index: u32,
    ) -> Result<Self> {
        const CONSTRUCTOR_LABEL: &str =
            "HostVulkanBuffer::from_opaque_handle_at_stated_memory_type_index";
        if !vulkan_device.supports_external_memory() {
            return Err(Error::NotSupported(format!(
                "{CONSTRUCTOR_LABEL}: {} did not enable {}, so no opaque handle can be \
                 imported",
                vulkan_device.name(),
                OPAQUE_HANDLE_MEMORY_EXTENSION.name
            )));
        }
        if allocation_size == 0 {
            return Err(Error::Configuration(format!(
                "{CONSTRUCTOR_LABEL}: allocation_size must be > 0"
            )));
        }
        let plane = create_bind_and_map_imported_plane(
            vulkan_device,
            allocation_size,
            OPAQUE_MEMORY_HANDLE_TYPE,
            move |requirements, imported_allocation_size| {
                // No flush or invalidate exists on this path, so the mapped
                // read needs coherent memory as well as host-visible memory.
                let mapped_read_property_flags =
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
                match vulkan_device.property_flags_of_memory_type_index(stated_memory_type_index) {
                    Some(property_flags) if property_flags.contains(mapped_read_property_flags) => {
                    }
                    Some(property_flags) => {
                        return Err(Error::Configuration(format!(
                            "{CONSTRUCTOR_LABEL}: memory type {stated_memory_type_index} on {} is \
                             {property_flags:?}, not HOST_VISIBLE | HOST_COHERENT, so the import \
                             could not be mapped for reading",
                            vulkan_device.name()
                        )));
                    }
                    None => {
                        return Err(Error::Configuration(format!(
                            "{CONSTRUCTOR_LABEL}: {} has no memory type {stated_memory_type_index}",
                            vulkan_device.name()
                        )));
                    }
                }
                let stated_memory_type_bit =
                    1u32.checked_shl(stated_memory_type_index).unwrap_or(0);
                if requirements.memory_type_bits & stated_memory_type_bit == 0 {
                    return Err(Error::Configuration(format!(
                        "{CONSTRUCTOR_LABEL}: the imported buffer cannot bind memory type \
                         {stated_memory_type_index} on {} (memoryTypeBits {:#x})",
                        vulkan_device.name(),
                        requirements.memory_type_bits
                    )));
                }
                vulkan_device.import_opaque_handle_memory_at_stated_memory_type_index(
                    opaque_handle,
                    imported_allocation_size,
                    stated_memory_type_index,
                )
            },
        )?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer: plane.buffer,
            allocation: None,
            imported_memory: Some(plane.memory),
            memory_origin: HostVulkanBufferMemoryOrigin::ImportedFromOpaqueHandle,
            opaque_handle_kept_between_exports: Default::default(),
            imported_host_range_owner: None,
            mapped_ptr: plane.mapped_ptr,
            extra_imported_planes: Vec::new(),
            size: plane.size,
            usage: TRANSFER_AND_STORAGE_BUFFER_USAGE,
            completion_timeline: std::sync::OnceLock::new(),
            batches_and_rewrites: BatchesAndRewritesOfABuffer::default(),
            is_shared_between_queue_families: false,
        })
    }
}
