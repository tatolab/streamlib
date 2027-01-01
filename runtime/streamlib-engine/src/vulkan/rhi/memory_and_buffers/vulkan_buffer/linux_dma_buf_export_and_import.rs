// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Exporting a Linux buffer as a DMA-BUF, and importing DMA-BUFs.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};

use crate::vulkan::rhi::HostVulkanDevice;

use super::imported_plane::{
    VulkanImportedPlane, create_bind_and_map_imported_plane, teardown_imported_plane,
};
use super::{
    BatchesAndRewritesOfABuffer, HostVulkanBuffer, HostVulkanBufferMemoryOrigin,
    TRANSFER_AND_STORAGE_BUFFER_USAGE,
};

impl HostVulkanBuffer {
    /// Export the buffer's memory as a DMA-BUF file descriptor.
    ///
    /// Refused by name for memory that carries no DMA-BUF export: an
    /// OPAQUE_FD allocation or import, an imported host range, and any
    /// allocation on a device that exports no DMA-BUF.
    pub fn export_dma_buf_fd(&self) -> Result<std::os::unix::io::RawFd> {
        let device_memory = match self.memory_origin {
            HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueHandle
            | HostVulkanBufferMemoryOrigin::ImportedFromOpaqueHandle => {
                return Err(Error::NotSupported(format!(
                    "HostVulkanBuffer::export_dma_buf_fd: this buffer's memory on {} is an \
                     OPAQUE_FD allocation, which exports no DMA-BUF; its handle is the OPAQUE_FD",
                    self.vulkan_device.name()
                )));
            }
            HostVulkanBufferMemoryOrigin::ImportedFromHostPointer => {
                return Err(Error::NotSupported(format!(
                    "HostVulkanBuffer::export_dma_buf_fd: this buffer's memory on {} is an \
                     imported host range, which exports no DMA-BUF",
                    self.vulkan_device.name()
                )));
            }
            HostVulkanBufferMemoryOrigin::ImportedFromDmaBuf => {
                self.imported_memory.ok_or_else(|| {
                    Error::GpuError(
                        "HostVulkanBuffer::export_dma_buf_fd: a DMA-BUF import holds no \
                         imported memory"
                            .into(),
                    )
                })?
            }
            HostVulkanBufferMemoryOrigin::VmaAllocation => {
                if !self.vulkan_device.supports_dma_buf_export() {
                    return Err(Error::NotSupported(format!(
                        "HostVulkanBuffer::export_dma_buf_fd: {} exports no DMA-BUF",
                        self.vulkan_device.name()
                    )));
                }
                let allocation = self.allocation.as_ref().ok_or_else(|| {
                    Error::GpuError(
                        "HostVulkanBuffer::export_dma_buf_fd: buffer has no VMA allocation".into(),
                    )
                })?;
                self.vulkan_device
                    .allocator()
                    .get_allocation_info(*allocation)
                    .deviceMemory
            }
        };

        let get_fd_info = vk::MemoryGetFdInfoKHR::builder()
            .memory(device_memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .build();

        use vulkanalia::vk::KhrExternalMemoryFdExtensionDeviceCommands;
        let fd = unsafe { self.vulkan_device.device().get_memory_fd_khr(&get_fd_info) }
            .map_err(|e| Error::GpuError(format!("Failed to export DMA-BUF fd: {e}")))?;

        Ok(fd)
    }

    /// Import a buffer from a single-plane DMA-BUF file descriptor.
    ///
    /// Thin wrapper over [`Self::from_dma_buf_fds`] with the same fd
    /// ownership contract.
    #[tracing::instrument(
        level = "trace",
        skip(vulkan_device, dma_buf_fd),
        fields(allocation_size)
    )]
    pub fn from_dma_buf_fd(
        vulkan_device: &Arc<HostVulkanDevice>,
        dma_buf_fd: std::os::fd::OwnedFd,
        allocation_size: vk::DeviceSize,
    ) -> Result<Self> {
        Self::from_dma_buf_fds(vulkan_device, vec![dma_buf_fd], &[allocation_size])
    }

    /// Import one `vk::Buffer` + `vk::DeviceMemory` pair per plane from
    /// the given DMA-BUF fds. `plane_sizes[i]` must be the non-zero
    /// allocation size of plane `i`.
    ///
    /// Takes the fds by value because the caller holds nothing after this
    /// returns: each fd is either handed to the driver at its plane's
    /// `vkAllocateMemory` — the driver's from then on, whatever that call
    /// returned (see [`HostVulkanDevice::import_dma_buf_memory`]) — or
    /// closed here on an exit before that point. If plane N fails, planes
    /// 0..N are torn down with their memory and the fds of the planes
    /// after N are closed here.
    #[tracing::instrument(level = "trace", skip(vulkan_device, dma_buf_fds, plane_sizes), fields(plane_count = dma_buf_fds.len()))]
    pub fn from_dma_buf_fds(
        vulkan_device: &Arc<HostVulkanDevice>,
        dma_buf_fds: Vec<std::os::fd::OwnedFd>,
        plane_sizes: &[vk::DeviceSize],
    ) -> Result<Self> {
        if dma_buf_fds.is_empty() {
            return Err(Error::Configuration(
                "DMA-BUF import: fd vec must be non-empty".into(),
            ));
        }
        if dma_buf_fds.len() != plane_sizes.len() {
            return Err(Error::Configuration(format!(
                "DMA-BUF import: plane_sizes length ({}) must match fds length ({})",
                plane_sizes.len(),
                dma_buf_fds.len()
            )));
        }
        if dma_buf_fds.len() > streamlib_surface_client::MAX_DMA_BUF_PLANES {
            return Err(Error::Configuration(format!(
                "DMA-BUF import: plane count {} exceeds MAX_DMA_BUF_PLANES ({})",
                dma_buf_fds.len(),
                streamlib_surface_client::MAX_DMA_BUF_PLANES
            )));
        }

        // Import every plane. Stash each successful import in a vec so we
        // can unwind on partial failure; the fds not yet reached stay in
        // the iterator and close with it on the way out.
        let mut imported: Vec<VulkanImportedPlane> = Vec::with_capacity(dma_buf_fds.len());
        for (idx, (fd, &plane_size)) in dma_buf_fds.into_iter().zip(plane_sizes.iter()).enumerate()
        {
            if plane_size == 0 {
                for plane in imported.into_iter() {
                    teardown_imported_plane(vulkan_device, plane);
                }
                return Err(Error::Configuration(format!(
                    "DMA-BUF import: plane {idx} has size=0 — caller must supply each \
                     plane's allocation size (pixel-shape derivation no longer lives on \
                     the bottom-layer primitive)"
                )));
            }

            match import_single_plane(vulkan_device, fd, plane_size) {
                Ok(plane) => imported.push(plane),
                Err(e) => {
                    for plane in imported.into_iter() {
                        teardown_imported_plane(vulkan_device, plane);
                    }
                    return Err(e);
                }
            }
        }

        // Split plane 0 out; the rest become `extra_imported_planes`.
        let plane0 = imported.remove(0);
        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer: plane0.buffer,
            allocation: None,
            imported_memory: Some(plane0.memory),
            memory_origin: HostVulkanBufferMemoryOrigin::ImportedFromDmaBuf,
            opaque_handle_kept_between_exports: Default::default(),
            imported_host_range_owner: None,
            mapped_ptr: plane0.mapped_ptr,
            extra_imported_planes: imported,
            size: plane0.size,
            usage: TRANSFER_AND_STORAGE_BUFFER_USAGE,
            completion_timeline: std::sync::OnceLock::new(),
            batches_and_rewrites: BatchesAndRewritesOfABuffer::default(),
            is_shared_between_queue_families: false,
        })
    }

    /// Import a DMA-BUF fd as a STORAGE_BUFFER-usage `VkBuffer` bound to
    /// imported memory.
    ///
    /// Sibling of [`Self::from_dma_buf_fd`] for V4L2-shape capture paths
    /// that hand the kernel a flat DMA-BUF fd (e.g. V4L2 `M_DMABUF` MMAP
    /// frames) rather than formatted pixel data. Same plumbing — calls
    /// [`HostVulkanDevice::import_dma_buf_memory`] under the hood — but
    /// the `byte_size` is taken flat and the wrapping
    /// [`crate::core::rhi::PixelBuffer`] receives synthetic dimensions
    /// (see [`Self::new_storage_buffer_host_visible`] for the convention).
    ///
    /// Same fd ownership as [`Self::from_dma_buf_fds`]: the driver's from
    /// its `vkAllocateMemory` on, closed here on any exit before that.
    #[tracing::instrument(level = "trace", skip(vulkan_device, dma_buf_fd), fields(size))]
    pub fn from_dma_buf_fd_as_storage_buffer(
        vulkan_device: &Arc<HostVulkanDevice>,
        dma_buf_fd: std::os::fd::OwnedFd,
        size: u64,
    ) -> Result<Self> {
        if size == 0 {
            return Err(Error::Configuration(
                "HostVulkanBuffer::from_dma_buf_fd_as_storage_buffer: size must be > 0".into(),
            ));
        }
        if size > u32::MAX as u64 {
            return Err(Error::Configuration(format!(
                "HostVulkanBuffer::from_dma_buf_fd_as_storage_buffer: size {size} \
                 exceeds 4 GB synthetic-width cap"
            )));
        }
        let effective_size = size as vk::DeviceSize;
        let plane = import_single_plane(vulkan_device, dma_buf_fd, effective_size)?;
        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer: plane.buffer,
            allocation: None,
            imported_memory: Some(plane.memory),
            memory_origin: HostVulkanBufferMemoryOrigin::ImportedFromDmaBuf,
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

/// Import one DMA-BUF plane as a mapped HOST_VISIBLE | HOST_COHERENT buffer.
fn import_single_plane(
    vulkan_device: &Arc<HostVulkanDevice>,
    dma_buf_fd: std::os::fd::OwnedFd,
    effective_size: vk::DeviceSize,
) -> Result<VulkanImportedPlane> {
    vulkan_device.refuse_unless_dma_buf_memory_import_is_supported(
        "HostVulkanBuffer: DMA-BUF plane import",
    )?;
    create_bind_and_map_imported_plane(
        vulkan_device,
        effective_size,
        vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
        move |requirements, alloc_size| {
            vulkan_device.import_dma_buf_memory(
                dma_buf_fd,
                alloc_size,
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )
        },
    )
}
