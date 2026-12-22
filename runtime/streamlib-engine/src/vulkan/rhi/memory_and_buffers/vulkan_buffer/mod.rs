// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

mod device_local_buffer_creation_and_gpu_side_writes;
#[cfg(test)]
mod gpu_write_failing_after_submission;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod host_pointer_import;
mod host_visible_buffer_creation_and_accessors;
#[cfg(target_os = "linux")]
mod linux_opaque_fd_and_dma_buf_export_and_import;
#[cfg(target_os = "macos")]
mod macos_iosurface_backing;

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::vulkan::rhi::HostVulkanDevice;
#[cfg(target_os = "linux")]
use linux_opaque_fd_and_dma_buf_export_and_import::teardown_imported_plane;

/// The usage every storage-buffer allocation carries: written and read by
/// transfers, and bound as a shader storage buffer.
pub(crate) const TRANSFER_AND_STORAGE_BUFFER_USAGE: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_bits_truncate(
        vk::BufferUsageFlags::TRANSFER_SRC.bits()
            | vk::BufferUsageFlags::TRANSFER_DST.bits()
            | vk::BufferUsageFlags::STORAGE_BUFFER.bits(),
    );

/// Process-global HostVulkanDevice reference for external-handle import —
/// DMA-BUF on Linux, IOSurface on macOS.
///
/// Set once, when [`GpuDevice::new()`] creates the process's one device. The import trait
/// (`RhiPixelBufferImport::from_external_handle`) is a static method with no
/// device parameter, so this global bridges that gap.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) static VULKAN_DEVICE_FOR_IMPORT: std::sync::OnceLock<Arc<HostVulkanDevice>> =
    std::sync::OnceLock::new();

/// One extra plane of a multi-plane DMA-BUF import (planes 1..N on the
/// Linux side). Plane 0 lives in [`HostVulkanBuffer::buffer`] /
/// `imported_memory` / `mapped_ptr` for back-compat with the
/// single-plane accessors; additional planes are stored here so an
/// exported multi-plane format (e.g. NV12 with disjoint Y and UV
/// allocations) survives the round-trip.
#[cfg(target_os = "linux")]
struct VulkanImportedPlane {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped_ptr: *mut u8,
    size: vk::DeviceSize,
}

pub struct HostVulkanBuffer {
    /// HostVulkanDevice reference for tracked allocation/free through the RHI.
    vulkan_device: Arc<HostVulkanDevice>,
    buffer: vk::Buffer,
    /// VMA allocation (HOST_VISIBLE | DEDICATED_MEMORY for DMA-BUF export).
    allocation: Option<vma::Allocation>,
    /// Imported device memory for the DMA-BUF and host-pointer import paths
    /// (VMA cannot import external memory).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    imported_memory: Option<vk::DeviceMemory>,
    /// Where this buffer's memory came from: what it exports as and how it
    /// is freed.
    memory_origin: HostVulkanBufferMemoryOrigin,
    /// Whatever owns the pages a host-pointer import aliases, released only
    /// after the importing `VkDeviceMemory` is freed. `None` when the caller
    /// keeps the range alive itself, and on every other allocation path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    imported_host_range_owner: Option<Box<dyn Send + Sync>>,
    /// Persistently mapped CPU pointer — plane 0 for multi-plane imports.
    /// `null` for DEVICE_LOCAL allocations.
    mapped_ptr: *mut u8,
    /// Planes 1..N for multi-plane DMA-BUF imports. Empty for single-plane
    /// imports and for VMA-allocated buffers.
    #[cfg(target_os = "linux")]
    extra_imported_planes: Vec<VulkanImportedPlane>,
    /// The IOSurface whose pages this buffer's memory is, released only after
    /// that memory is freed. `None` on every other allocation path.
    #[cfg(target_os = "macos")]
    backing_iosurface: Option<crate::apple::iosurface::RetainedIOSurfaceSharedAcrossThreads>,
    /// Plane 0 size in bytes.
    size: vk::DeviceSize,
    /// What the buffer was created to be used as; a binding site refuses a
    /// role these flags do not grant.
    usage: vk::BufferUsageFlags,
    /// The timeline every batch binding the buffer signals as it completes,
    /// which another process imports with it; unset on a buffer no reader in
    /// another process waits on.
    completion_timeline: std::sync::OnceLock<Arc<SurfaceCompletionTimeline>>,
    /// What covers every batch, of any helper, that bound the buffer and may
    /// still run, which a write of it outside the engine lets complete first;
    /// `None` once such a write saw them all complete.
    batches_of_any_helper_binding_it: parking_lot::Mutex<Option<GpuQueueSubmissionsSnapshot>>,
}

/// Where a [`HostVulkanBuffer`]'s memory came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostVulkanBufferMemoryOrigin {
    /// A VMA allocation; DMA-BUF exportable on a device that exports DMA-BUF.
    VmaAllocation,
    /// A VMA allocation from an OPAQUE_FD export pool; exports only as OPAQUE_FD.
    #[cfg(target_os = "linux")]
    VmaAllocationExportableAsOpaqueFd,
    /// Imported from DMA-BUF fds, one `VkDeviceMemory` per plane.
    #[cfg(target_os = "linux")]
    ImportedFromDmaBuf,
    /// Imported from an OPAQUE_FD at the exporter's stated memory type index.
    #[cfg(target_os = "linux")]
    ImportedFromOpaqueFd,
    /// A caller-owned host range imported through `VK_EXT_external_memory_host`.
    /// Never mapped by the driver: `mapped_ptr` is the caller's own pointer,
    /// and teardown frees the `VkDeviceMemory` without unmapping.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    ImportedFromHostPointer,
}

/// How the host is going to touch a formatless HOST_VISIBLE buffer, and
/// whether it must be DMA-BUF exportable — the two axes the shared
/// constructor spine varies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostVisibleAllocationIntent {
    /// Producer-write memory from the device's export pool: the CPU fills it
    /// once per frame and another process may import it.
    SequentialWriteExportable,
    /// CPU-write memory a GPU copy reads once, such as transient upload
    /// staging: never exported.
    SequentialWritePrivate,
    /// CPU-read memory the GPU writes — private staging on a HOST_CACHED
    /// type wherever the device has one, never write-combined, never
    /// exported.
    #[cfg(target_os = "linux")]
    RandomReadPrivate,
}

impl HostVisibleAllocationIntent {
    /// Whether the allocation declares a DMA-BUF export handle type on
    /// `vulkan_device`.
    ///
    /// An exportable intent on a device that exports no DMA-BUF degrades to
    /// a local allocation rather than failing.
    fn declares_dma_buf_export_on_device(self, vulkan_device: &HostVulkanDevice) -> bool {
        vulkan_device.supports_dma_buf_export() && matches!(self, Self::SequentialWriteExportable)
    }

    fn vma_allocation_create_flags(self) -> vma::AllocationCreateFlags {
        match self {
            Self::SequentialWriteExportable => {
                vma::AllocationCreateFlags::DEDICATED_MEMORY
                    | vma::AllocationCreateFlags::MAPPED
                    | vma::AllocationCreateFlags::HOST_ACCESS_SEQUENTIAL_WRITE
            }
            Self::SequentialWritePrivate => {
                vma::AllocationCreateFlags::MAPPED
                    | vma::AllocationCreateFlags::HOST_ACCESS_SEQUENTIAL_WRITE
            }
            #[cfg(target_os = "linux")]
            Self::RandomReadPrivate => {
                vma::AllocationCreateFlags::MAPPED | vma::AllocationCreateFlags::HOST_ACCESS_RANDOM
            }
        }
    }

    fn vma_preferred_memory_property_flags(self) -> vk::MemoryPropertyFlags {
        match self {
            Self::SequentialWriteExportable => vk::MemoryPropertyFlags::empty(),
            Self::SequentialWritePrivate => vk::MemoryPropertyFlags::empty(),
            #[cfg(target_os = "linux")]
            Self::RandomReadPrivate => vk::MemoryPropertyFlags::HOST_CACHED,
        }
    }
}

impl crate::vulkan::rhi::VulkanRhiBuffer for HostVulkanBuffer {
    fn buffer(&self) -> vk::Buffer {
        HostVulkanBuffer::buffer(self)
    }
    fn mapped_ptr(&self) -> *mut u8 {
        HostVulkanBuffer::mapped_ptr(self)
    }
    fn size(&self) -> vk::DeviceSize {
        HostVulkanBuffer::size(self)
    }
}

impl Drop for HostVulkanBuffer {
    fn drop(&mut self) {
        match self.memory_origin {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            HostVulkanBufferMemoryOrigin::ImportedFromHostPointer => {
                unsafe {
                    self.vulkan_device
                        .device()
                        .destroy_buffer(self.buffer, None)
                };
                if let Some(memory) = self.imported_memory.take() {
                    self.vulkan_device.free_imported_memory(memory);
                }
                // VK_EXT_external_memory_host needs the range valid for as long
                // as the memory importing it exists, so the owner goes last.
                drop(self.imported_host_range_owner.take());
            }
            #[cfg(target_os = "linux")]
            HostVulkanBufferMemoryOrigin::ImportedFromDmaBuf
            | HostVulkanBufferMemoryOrigin::ImportedFromOpaqueFd => {
                unsafe {
                    self.vulkan_device
                        .device()
                        .destroy_buffer(self.buffer, None)
                };
                if let Some(memory) = self.imported_memory.take() {
                    self.vulkan_device.unmap_imported_memory(memory);
                    self.vulkan_device.free_imported_memory(memory);
                }
                for plane in self.extra_imported_planes.drain(..) {
                    teardown_imported_plane(&self.vulkan_device, plane);
                }
            }
            #[cfg(target_os = "linux")]
            HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueFd => {
                self.destroy_vma_allocated_buffer();
            }
            HostVulkanBufferMemoryOrigin::VmaAllocation => {
                self.destroy_vma_allocated_buffer();
            }
        }
    }
}

impl HostVulkanBuffer {
    /// A buffer whose memory is the plain VMA `allocation`, mapped at
    /// `mapped_ptr`, or null when no host mapping reaches it.
    fn from_vma_allocation(
        vulkan_device: &Arc<HostVulkanDevice>,
        buffer: vk::Buffer,
        allocation: vma::Allocation,
        mapped_ptr: *mut u8,
        size: vk::DeviceSize,
        usage: vk::BufferUsageFlags,
    ) -> Self {
        Self {
            vulkan_device: Arc::clone(vulkan_device),
            buffer,
            allocation: Some(allocation),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            imported_memory: None,
            memory_origin: HostVulkanBufferMemoryOrigin::VmaAllocation,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            imported_host_range_owner: None,
            mapped_ptr,
            #[cfg(target_os = "linux")]
            extra_imported_planes: Vec::new(),
            #[cfg(target_os = "macos")]
            backing_iosurface: None,
            size,
            usage,
            completion_timeline: std::sync::OnceLock::new(),
            batches_of_any_helper_binding_it: parking_lot::Mutex::new(None),
        }
    }

    /// Give the buffer `completion_timeline`, which every batch binding it
    /// signals from then on; refused by name for a buffer that already
    /// carries one, whose readers wait on that one.
    pub(crate) fn carry_a_completion_timeline(
        &self,
        completion_timeline: Arc<SurfaceCompletionTimeline>,
    ) -> crate::core::Result<()> {
        self.completion_timeline
            .set(completion_timeline)
            .map_err(|_| {
                crate::core::Error::GpuError(
                    "the buffer already carries a completion timeline its readers wait on"
                        .to_string(),
                )
            })
    }

    /// The timeline every batch binding the buffer signals, where it carries
    /// one.
    pub(crate) fn completion_timeline(&self) -> Option<&Arc<SurfaceCompletionTimeline>> {
        self.completion_timeline.get()
    }

    /// Note that `submission` is a batch binding the buffer.
    pub(crate) fn note_bound_by(&self, submission: GpuQueueSubmissionsSnapshot) {
        let mut binding_it = self.batches_of_any_helper_binding_it.lock();
        *binding_it =
            Some(binding_it.map_or(submission, |earlier| earlier.covering_both(&submission)));
    }

    /// The batches, of any helper, that bound the buffer and may still run.
    pub(crate) fn batches_binding_it(&self) -> Option<GpuQueueSubmissionsSnapshot> {
        *self.batches_of_any_helper_binding_it.lock()
    }

    /// Note that `seen_complete`, the batches binding the buffer, have
    /// completed; one noted since is kept.
    pub(crate) fn note_the_batches_binding_it_completed(
        &self,
        seen_complete: &GpuQueueSubmissionsSnapshot,
    ) {
        let mut binding_it = self.batches_of_any_helper_binding_it.lock();
        if binding_it.as_ref() == Some(seen_complete) {
            *binding_it = None;
        }
    }

    /// Whether another process may import this buffer's memory: an OPAQUE_FD
    /// export on Linux, an IOSurface on macOS.
    pub(crate) fn may_cross_a_process(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(
                self.memory_origin,
                HostVulkanBufferMemoryOrigin::VmaAllocationExportableAsOpaqueFd
            )
        }
        #[cfg(target_os = "macos")]
        {
            self.backing_iosurface.is_some()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        false
    }

    /// Free a VMA-allocated buffer: `vmaDestroyBuffer` frees the buffer and
    /// its allocation together.
    fn destroy_vma_allocated_buffer(&mut self) {
        if let Some(allocation) = self.allocation.take() {
            unsafe {
                self.vulkan_device
                    .allocator()
                    .destroy_buffer(self.buffer, allocation)
            };
        }
    }
}

// Safety: Vulkan handles are thread-safe
unsafe impl Send for HostVulkanBuffer {}
unsafe impl Sync for HostVulkanBuffer {}

#[cfg(test)]
mod tests;
