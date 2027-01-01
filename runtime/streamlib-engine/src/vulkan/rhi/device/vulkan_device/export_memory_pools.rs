// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_consumer_rhi::opaque_handle::OPAQUE_MEMORY_HANDLE_TYPE;
use vma::Alloc as _;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::core::{Error, Result};

use super::HostVulkanDevice;
use super::VmaFrameAllocationSource;
use super::memory_type_index_is_host_cached;

/// A VMA pool whose every allocation is exportable, and the one memory type it
/// allocates from.
pub(crate) struct VmaExportPoolPinnedToOneMemoryType {
    pub(crate) pool: vma::Pool,
    pub(crate) memory_type_index: u32,
    /// The pool keeps a raw pointer to this, so it is declared after the pool
    /// and drops after it.
    _export_info: Box<vk::ExportMemoryAllocateInfo>,
}

impl VmaExportPoolPinnedToOneMemoryType {
    /// `pool_label` names the pool in a refusal and in the log.
    pub(super) fn create(
        allocator: &Arc<vma::Allocator>,
        handle_types: vk::ExternalMemoryHandleTypeFlags,
        memory_type_index: u32,
        pool_label: &str,
    ) -> Result<Self> {
        let mut export_info = Box::new(
            vk::ExportMemoryAllocateInfo::builder()
                .handle_types(handle_types)
                .build(),
        );
        let mut pool_options = vma::PoolOptions::default().push_next(export_info.as_mut());
        pool_options.memory_type_index = memory_type_index;
        let pool = allocator
            .create_pool(&pool_options)
            .map_err(|e| Error::GpuError(format!("create {pool_label}: {e}")))?;
        tracing::info!("{pool_label} created — mem_type={memory_type_index}");
        Ok(Self {
            pool,
            memory_type_index,
            _export_info: export_info,
        })
    }
}

/// The pools whose allocations another process or API imports by opaque
/// handle, each absent where the device or its driver could not make it.
///
/// One pool per memory type, and apart from the DMA-BUF pools, because a VMA
/// pool is pinned to one memory type and chains one
/// `VkExportMemoryAllocateInfo`.
#[derive(Default)]
pub(super) struct OpaqueHandleExportPools {
    /// HOST_VISIBLE buffers a producer writes.
    pub(super) buffer: Option<VmaExportPoolPinnedToOneMemoryType>,
    /// HOST_VISIBLE buffers on a HOST_CACHED type, which the CPU reads.
    /// Absent on a device with no cached exportable type.
    pub(super) buffer_host_cached: Option<VmaExportPoolPinnedToOneMemoryType>,
    /// DEVICE_LOCAL buffers, which stay in VRAM.
    pub(super) buffer_device_local: Option<VmaExportPoolPinnedToOneMemoryType>,
    /// DEVICE_LOCAL images of OPTIMAL tiling, with no DRM modifier.
    pub(super) image: Option<VmaExportPoolPinnedToOneMemoryType>,
}

impl OpaqueHandleExportPools {
    /// A pool that cannot be made is logged and left out: an allocation that
    /// needs it is refused where it is asked for.
    pub(super) fn create(allocator: &Arc<vma::Allocator>) -> Self {
        let made_or_logged = |pool: Result<VmaExportPoolPinnedToOneMemoryType>, lost: &str| {
            pool.inspect_err(|e| tracing::warn!("{lost}: {e}")).ok()
        };
        Self {
            buffer: made_or_logged(
                HostVulkanDevice::create_opaque_handle_buffer_pool(allocator),
                "no opaque-handle buffer pool, so CUDA/OpenCL interop will be unavailable",
            ),
            buffer_host_cached: made_or_logged(
                HostVulkanDevice::create_opaque_handle_buffer_pool_host_cached(allocator),
                "no host-cached opaque-handle buffer pool, so CPU readback of a texture-backed \
                 surface keeps the write-combined staging and reads it far more slowly",
            ),
            buffer_device_local: made_or_logged(
                HostVulkanDevice::create_opaque_handle_buffer_pool_device_local(allocator),
                "no DEVICE_LOCAL opaque-handle buffer pool, so GPU-resident CUDA interop will \
                 be unavailable",
            ),
            image: made_or_logged(
                HostVulkanDevice::create_opaque_handle_image_pool(allocator),
                "no opaque-handle image pool, so CUDA `VkImage` interop (mipmapped-array \
                 import) will be unavailable",
            ),
        }
    }
}

impl<'a> VmaFrameAllocationSource<'a> {
    /// `export_pool` where the device created it, the default allocator otherwise.
    pub(crate) fn export_pool_or_the_default_allocator(
        export_pool: Option<&'a VmaExportPoolPinnedToOneMemoryType>,
    ) -> Self {
        export_pool.map_or(Self::DefaultAllocator, Self::ExportPool)
    }
}

/// Refuse, naming the image's format and usage, an image whose
/// `memory_type_bits` exclude the one memory type an export pool is pinned
/// to — the pool was probed with one image shape, and an image of another
/// may not bind its type.
pub(super) fn refuse_an_image_the_export_pools_memory_type_cannot_bind(
    image_memory_type_bits: u32,
    export_pool_memory_type_index: u32,
    image_create_info: &vk::ImageCreateInfo,
    frame_allocation_site: &'static str,
) -> Result<()> {
    let export_pool_memory_type_bit = 1u32.checked_shl(export_pool_memory_type_index).unwrap_or(0);
    if image_memory_type_bits & export_pool_memory_type_bit != 0 {
        return Ok(());
    }
    Err(Error::GpuError(format!(
        "{frame_allocation_site}: a {:?} image with usage {:?} cannot bind memory type {} its \
         export pool is pinned to (the image's memory_type_bits are {:#x})",
        image_create_info.format,
        image_create_info.usage,
        export_pool_memory_type_index,
        image_memory_type_bits,
    )))
}

/// How a mapped opaque-handle buffer allocation is reached from the host.
///
/// One choice rather than two flags: VMA asserts when both HOST_ACCESS
/// bits are set on one allocation. A pool and every allocation it serves
/// must carry the same one, or the probe's `memoryTypeBits` stop matching
/// the real buffer's and the bind trips
/// VUID-vkBindBufferMemory-memory-01035.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum MappedOpaqueHandleBufferHostAccessPattern {
    /// Producer-write memory — the shared opaque-handle pool's hint.
    SequentialWrite,
    /// CPU-read memory; steers VMA to prefer a HOST_CACHED type.
    Random,
}

impl MappedOpaqueHandleBufferHostAccessPattern {
    /// `MAPPED` plus this pattern's single HOST_ACCESS bit.
    pub(crate) fn vma_allocation_create_flags(self) -> vma::AllocationCreateFlags {
        vma::AllocationCreateFlags::MAPPED
            | match self {
                Self::SequentialWrite => vma::AllocationCreateFlags::HOST_ACCESS_SEQUENTIAL_WRITE,
                Self::Random => vma::AllocationCreateFlags::HOST_ACCESS_RANDOM,
            }
    }
}

impl HostVulkanDevice {
    /// Probe the memory type index an opaque-handle-exportable HOST_VISIBLE
    /// buffer pool must pin itself to under `host_access_pattern`.
    ///
    /// The probe shape mirrors `HostVulkanBuffer`'s real allocations —
    /// HOST_VISIBLE | HOST_COHERENT, TRANSFER_SRC | TRANSFER_DST |
    /// STORAGE_BUFFER, chained `VkExternalMemoryBufferCreateInfo` of
    /// [`OPAQUE_MEMORY_HANDLE_TYPE`].
    /// The probe's `memoryTypeBits` must match the real buffer's or the
    /// bind fails with VUID-vkBindBufferMemory-memory-01035.
    fn probe_opaque_handle_host_visible_buffer_memory_type_index(
        allocator: &Arc<vma::Allocator>,
        host_access_pattern: MappedOpaqueHandleBufferHostAccessPattern,
    ) -> Result<u32> {
        let mut probe_external_info =
            vk::ExternalMemoryBufferCreateInfo::builder().handle_types(OPAQUE_MEMORY_HANDLE_TYPE);
        let probe_buffer_info = vk::BufferCreateInfo::builder()
            .size(64 * 1024)
            .usage(
                vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut probe_external_info);
        let probe_alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY
                | host_access_pattern.vma_allocation_create_flags(),
            required_flags: vk::MemoryPropertyFlags::HOST_VISIBLE
                | vk::MemoryPropertyFlags::HOST_COHERENT,
            ..Default::default()
        };
        unsafe {
            allocator.find_memory_type_index_for_buffer_info(probe_buffer_info, &probe_alloc_opts)
        }
        .map_err(|e| {
            Error::GpuError(format!(
                "find memory type for opaque-handle buffer pool: {e}"
            ))
        })
    }

    /// Build a VMA pool dedicated to opaque-handle-exportable HOST_VISIBLE buffers.
    ///
    /// Used by CUDA / OpenCL interop: the host allocates from this pool
    /// and exports an opaque handle, and the remote API
    /// (`cudaImportExternalMemory` etc.) imports the same underlying memory
    /// from it. Separate from the DMA-BUF pools because a VMA pool chains
    /// one `VkExportMemoryAllocateInfo`, and the two handle types are
    /// mutually exclusive.
    ///
    /// `HOST_ACCESS_SEQUENTIAL_WRITE` is the right hint for this pool's
    /// producer-write consumers; the CPU-read sibling is
    /// [`Self::create_opaque_handle_buffer_pool_host_cached`].
    pub(super) fn create_opaque_handle_buffer_pool(
        allocator: &Arc<vma::Allocator>,
    ) -> Result<VmaExportPoolPinnedToOneMemoryType> {
        let memory_type_index = Self::probe_opaque_handle_host_visible_buffer_memory_type_index(
            allocator,
            MappedOpaqueHandleBufferHostAccessPattern::SequentialWrite,
        )?;
        VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            OPAQUE_MEMORY_HANDLE_TYPE,
            memory_type_index,
            "opaque-handle buffer pool",
        )
    }

    /// Build a VMA pool dedicated to opaque-handle-exportable HOST_VISIBLE
    /// buffers on a HOST_CACHED memory type — the CPU-read sibling of
    /// [`Self::create_opaque_handle_buffer_pool`], whose write-combined memory
    /// the CPU reads roughly an order of magnitude slower.
    ///
    /// Refused where the device has no cached exportable type: `HOST_ACCESS_RANDOM` makes VMA *prefer* HOST_CACHED and
    /// `vk_mem_alloc.h` is explicit that it "cannot require it", so the
    /// probe succeeds on a cache-less device and hands back an uncached
    /// index. Reading the probed index's flags is therefore the detection,
    /// not a probe error.
    ///
    /// HOST_COHERENT stays required: the child-side opaque-handle import binds
    /// the memory as HOST_VISIBLE | HOST_COHERENT and no flush or
    /// invalidate exists anywhere on this path.
    pub(super) fn create_opaque_handle_buffer_pool_host_cached(
        allocator: &Arc<vma::Allocator>,
    ) -> Result<VmaExportPoolPinnedToOneMemoryType> {
        let memory_type_index = Self::probe_opaque_handle_host_visible_buffer_memory_type_index(
            allocator,
            MappedOpaqueHandleBufferHostAccessPattern::Random,
        )?;
        if !memory_type_index_is_host_cached(allocator.get_memory_properties(), memory_type_index) {
            return Err(Error::NotSupported(
                "the device has no cached exportable host-visible memory type".into(),
            ));
        }
        VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            OPAQUE_MEMORY_HANDLE_TYPE,
            memory_type_index,
            "host-cached opaque-handle buffer pool",
        )
    }

    /// Build a VMA pool dedicated to opaque-handle-exportable DEVICE_LOCAL
    /// buffers (GPU-resident sibling of [`Self::create_opaque_handle_buffer_pool`]).
    ///
    /// Exports [`OPAQUE_MEMORY_HANDLE_TYPE`] as its sibling does, but the
    /// memory-type probe excludes HOST_VISIBLE so VMA picks a true VRAM
    /// type instead of the BAR aperture or pinned-host fallback. Used by
    /// hot-path camera→cuda flows where pinned-host PCIe bandwidth is a
    /// real bottleneck (~16-32 GB/s vs ~600 GB/s on VRAM, RTX 3090).
    /// Pool storage is single-memory-type-index by VMA contract — that's
    /// why this is a separate pool from the HOST_VISIBLE one.
    pub(super) fn create_opaque_handle_buffer_pool_device_local(
        allocator: &Arc<vma::Allocator>,
    ) -> Result<VmaExportPoolPinnedToOneMemoryType> {
        let mut probe_external_info =
            vk::ExternalMemoryBufferCreateInfo::builder().handle_types(OPAQUE_MEMORY_HANDLE_TYPE);
        let probe_buffer_info = vk::BufferCreateInfo::builder()
            .size(64 * 1024)
            .usage(
                vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut probe_external_info);
        let probe_alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let mem_type_idx = unsafe {
            allocator.find_memory_type_index_for_buffer_info(probe_buffer_info, &probe_alloc_opts)
        }
        .map_err(|e| {
            Error::GpuError(format!(
                "find memory type for DEVICE_LOCAL opaque-handle buffer pool: {e}"
            ))
        })?;

        VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            OPAQUE_MEMORY_HANDLE_TYPE,
            mem_type_idx,
            "DEVICE_LOCAL opaque-handle buffer pool",
        )
    }

    /// Build a VMA pool dedicated to opaque-handle-exportable DEVICE_LOCAL
    /// **images** — image-flavored sibling of
    /// [`Self::create_opaque_handle_buffer_pool_device_local`].
    ///
    /// Probe shape matches [`HostVulkanTexture::new_exported_as_an_opaque_handle`](crate::vulkan::rhi::HostVulkanTexture::new_exported_as_an_opaque_handle)
    /// exactly so the pool's `memoryTypeBits` matches the real
    /// allocations' bind requirements (VUID-vkBindImageMemory-memory-01047):
    ///
    /// - `vk::Format::R8G8B8A8_UNORM` — the canonical CUDA-mappable
    ///   8-bit RGBA format. It stands in for every other CUDA-mappable
    ///   format (the one-, two- and four-channel 16/32-bit float and
    ///   `R8_UNORM` images), which share the same DEVICE_LOCAL memory-type
    ///   bits on every Vulkan driver shipping today.
    /// - `vk::ImageTiling::OPTIMAL` — LINEAR returns
    ///   `CUDA_ERROR_INVALID_VALUE` from `cuExternalMemoryGetMappedMipmappedArray`;
    ///   no DRM modifier (opaque-handle + `DRM_FORMAT_MODIFIER_EXT` is not
    ///   a valid combination on NVIDIA).
    /// - `VkExternalMemoryImageCreateInfo` of [`OPAQUE_MEMORY_HANDLE_TYPE`]
    ///   — the export handle type `cudaImportExternalMemory` pairs with on
    ///   the consumer side.
    /// - `DEDICATED_MEMORY` allocation flag — CUDA's
    ///   `cudaExternalMemoryGetMappedMipmappedArray` imports the whole
    ///   `VkDeviceMemory` block.
    ///
    /// VMA's `find_memory_type_index_for_image_info` works for OPTIMAL
    /// tiling (unlike `DRM_FORMAT_MODIFIER_EXT`, which requires the
    /// raw `vkCreateImage` + `vkGetImageMemoryRequirements` probe used
    /// in `probe_tiled_dma_buf_memory_type`).
    pub(super) fn create_opaque_handle_image_pool(
        allocator: &Arc<vma::Allocator>,
    ) -> Result<VmaExportPoolPinnedToOneMemoryType> {
        let mut probe_external_info =
            vk::ExternalMemoryImageCreateInfo::builder().handle_types(OPAQUE_MEMORY_HANDLE_TYPE);
        let probe_image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: 64,
                height: 64,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::STORAGE,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut probe_external_info);
        let probe_alloc_opts = vma::AllocationOptions {
            flags: vma::AllocationCreateFlags::DEDICATED_MEMORY,
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let mem_type_idx = unsafe {
            allocator.find_memory_type_index_for_image_info(probe_image_info, &probe_alloc_opts)
        }
        .map_err(|e| {
            Error::GpuError(format!(
                "find memory type for opaque-handle image pool: {e}"
            ))
        })?;

        VmaExportPoolPinnedToOneMemoryType::create(
            allocator,
            OPAQUE_MEMORY_HANDLE_TYPE,
            mem_type_idx,
            "opaque-handle image pool",
        )
    }
}

impl HostVulkanDevice {
    /// VMA pool dedicated to opaque-handle-exportable HOST_VISIBLE buffers.
    ///
    /// Returns `None` when external memory isn't supported on this device,
    /// or when the pool's memory-type probe failed at construction.
    /// Used by CUDA / OpenCL interop — see
    /// [`crate::vulkan::rhi::HostVulkanBuffer::new_exported_as_an_opaque_handle`].
    pub fn opaque_handle_buffer_pool(&self) -> Option<&vma::Pool> {
        self.opaque_handle_export_pools
            .buffer
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// VMA pool dedicated to opaque-handle-exportable HOST_VISIBLE buffers on
    /// a HOST_CACHED memory type — the CPU-read sibling of
    /// [`Self::opaque_handle_buffer_pool`].
    ///
    /// `HOST_CACHED` is a VMA *preference*, never a requirement, so this
    /// is `None` on a device whose probe came back uncached — as well as
    /// when external memory is unsupported.
    ///
    /// `None` is not a refusal:
    /// [`crate::vulkan::rhi::HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached`]
    /// degrades to [`Self::opaque_handle_buffer_pool`].
    pub fn opaque_handle_buffer_pool_host_cached(&self) -> Option<&vma::Pool> {
        self.opaque_handle_export_pools
            .buffer_host_cached
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// VMA pool dedicated to opaque-handle-exportable DEVICE_LOCAL buffers
    /// (GPU-resident sibling of [`Self::opaque_handle_buffer_pool`]).
    ///
    /// Returns `None` when external memory isn't supported or the
    /// DEVICE_LOCAL probe failed at construction. Used by GPU-resident
    /// CUDA interop paths — see
    /// [`crate::vulkan::rhi::HostVulkanBuffer::new_exported_as_an_opaque_handle_device_local`].
    pub fn opaque_handle_buffer_pool_device_local(&self) -> Option<&vma::Pool> {
        self.opaque_handle_export_pools
            .buffer_device_local
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// VMA pool dedicated to opaque-handle-exportable DEVICE_LOCAL **images**
    /// (image-flavored sibling of [`Self::opaque_handle_buffer_pool_device_local`]).
    /// `VK_IMAGE_TILING_OPTIMAL`, no DRM modifier.
    ///
    /// Returns `None` when external memory isn't supported or the
    /// image-side probe failed at construction. Used by CUDA's
    /// `cudaExternalMemoryGetMappedMipmappedArray` import path — see
    /// [`crate::vulkan::rhi::HostVulkanTexture::new_exported_as_an_opaque_handle`].
    pub fn opaque_handle_image_pool(&self) -> Option<&vma::Pool> {
        self.opaque_handle_export_pools
            .image
            .as_ref()
            .map(|pinned_pool| &pinned_pool.pool)
    }

    /// [`Self::opaque_handle_buffer_pool`] with the memory type it is pinned to.
    pub(crate) fn opaque_handle_buffer_pool_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.opaque_handle_export_pools.buffer.as_ref()
    }

    /// [`Self::opaque_handle_buffer_pool_host_cached`] with the memory type it is pinned to.
    pub(crate) fn opaque_handle_buffer_pool_host_cached_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.opaque_handle_export_pools.buffer_host_cached.as_ref()
    }

    /// [`Self::opaque_handle_buffer_pool_device_local`] with the memory type it is pinned to.
    pub(crate) fn opaque_handle_buffer_pool_device_local_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.opaque_handle_export_pools.buffer_device_local.as_ref()
    }

    /// [`Self::opaque_handle_image_pool`] with the memory type it is pinned to.
    pub(crate) fn opaque_handle_image_pool_pinned_to_one_memory_type(
        &self,
    ) -> Option<&VmaExportPoolPinnedToOneMemoryType> {
        self.opaque_handle_export_pools.image.as_ref()
    }
}
