// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Consumer-side Vulkan texture — imports a host-allocated DMA-BUF
//! into the consumer's `VkDevice` and exposes the resulting `VkImage`.
//!
//! Surface adapters running inside a cdylib hand subprocess customers
//! one of these directly through the
//! [`crate::DevicePrivilege::Texture`] associated type. The type
//! carries only the carve-out methods: import constructors, raw
//! accessors, lazy image-view creation. There is no allocation path
//! and no DMA-BUF export — the host owns those.

use std::sync::{Arc, OnceLock};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::consumer_vulkan_device::refuse_unless_the_imported_resource_can_bind_the_stated_memory_type_index;
use crate::opaque_handle::{OPAQUE_MEMORY_HANDLE_TYPE, OwnedOpaqueHandle};
use crate::{ConsumerRhiError, ConsumerVulkanDevice, Result, TextureFormat, VulkanTextureLike};

/// The `vk::Format` a [`TextureFormat`] is allocated, imported and viewed as, host and
/// consumer alike.
pub fn texture_format_to_vk(format: TextureFormat) -> vk::Format {
    match format {
        TextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        TextureFormat::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
        TextureFormat::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
        TextureFormat::Bgra8UnormSrgb => vk::Format::B8G8R8A8_SRGB,
        TextureFormat::Rgba16Float => vk::Format::R16G16B16A16_SFLOAT,
        TextureFormat::Rgba32Float => vk::Format::R32G32B32A32_SFLOAT,
        TextureFormat::R8Unorm => vk::Format::R8_UNORM,
        TextureFormat::R16Float => vk::Format::R16_SFLOAT,
        TextureFormat::R32Float => vk::Format::R32_SFLOAT,
        TextureFormat::Rg16Float => vk::Format::R16G16_SFLOAT,
        TextureFormat::Nv12 => vk::Format::G8_B8R8_2PLANE_420_UNORM,
        TextureFormat::Depth32Float => vk::Format::D32_SFLOAT,
        TextureFormat::Bc7Unorm => vk::Format::BC7_UNORM_BLOCK,
        TextureFormat::Bc5Unorm => vk::Format::BC5_UNORM_BLOCK,
    }
}

/// The aspect a view of, or a barrier on, a whole texture of `format` names: depth for a depth
/// format, color for every other.
pub fn texture_aspect_to_vk(format: TextureFormat) -> vk::ImageAspectFlags {
    if format.is_depth() {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    }
}

/// Consumer-side Vulkan texture. See module docs.
pub struct ConsumerVulkanTexture {
    /// Owning consumer device, kept for `Drop` and lazy-view creation.
    vulkan_device: Arc<ConsumerVulkanDevice>,
    image: vk::Image,
    /// Imported `VkDeviceMemory` from the host's DMA-BUF FD.
    imported_memory: vk::DeviceMemory,
    /// Byte size of the imported memory allocation. Tracked because
    /// `VulkanTextureLike::vk_memory_size` needs it for Skia's
    /// `GrVkAlloc.fSize` and serializing debug snapshots.
    imported_memory_size: vk::DeviceSize,
    /// `VkImageTiling` used at create time — `DRM_FORMAT_MODIFIER_EXT`
    /// for `import_render_target_dma_buf`, `LINEAR` for
    /// `from_dma_buf_fd`.
    vk_image_tiling: vk::ImageTiling,
    /// `VkImageUsageFlags` the image was created with.
    vk_image_usage_flags: vk::ImageUsageFlags,
    cached_image_view: OnceLock<vk::ImageView>,
    /// DRM format modifier the host's driver chose at allocation time.
    /// Zero is reserved for `DRM_FORMAT_MOD_LINEAR` — sampler-only on
    /// NVIDIA, refused at the render-target import path.
    drm_format_modifier: u64,
    width: u32,
    height: u32,
    format: TextureFormat,
    /// The IOSurface an image imported by [`Self::from_iosurface`] is created
    /// over, held for the image's life.
    #[cfg(target_os = "macos")]
    backing_iosurface: Option<objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>>,
}

impl ConsumerVulkanTexture {
    /// Import a host-allocated render-target DMA-BUF as a tiled image
    /// on the consumer device.
    ///
    /// The host pre-chose a non-LINEAR DRM modifier
    /// (`new_render_target_dma_buf` on the host side); the consumer
    /// reproduces the exact image-create state via
    /// `VkImageDrmFormatModifierExplicitCreateInfoEXT` so the GPU
    /// memory layout is consistent across the IPC boundary.
    ///
    /// fd ownership: the consumer transfers ownership to Vulkan on
    /// success (the driver dups internally and releases on
    /// `vkFreeMemory`). On error the caller still owns `fds[0]`.
    ///
    /// Refused by name, before any Vulkan call, on a device without
    /// `VK_EXT_external_memory_dma_buf` or `VK_EXT_image_drm_format_modifier`.
    #[cfg(unix)]
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per field of the DMA-BUF import the producer describes"
    )]
    pub fn import_render_target_dma_buf(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        fds: &[std::os::unix::io::RawFd],
        plane_offsets: &[u64],
        plane_strides: &[u64],
        drm_format_modifier: u64,
        width: u32,
        height: u32,
        format: TextureFormat,
        allocation_size: vk::DeviceSize,
    ) -> Result<Self> {
        vulkan_device.refuse_unless_device_extension_is_enabled(
            "ConsumerVulkanTexture::import_render_target_dma_buf",
            vk::EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION,
            "no DMA-BUF can be imported",
        )?;
        vulkan_device.refuse_unless_device_extension_is_enabled(
            "ConsumerVulkanTexture::import_render_target_dma_buf",
            vk::EXT_IMAGE_DRM_FORMAT_MODIFIER_EXTENSION,
            "no image with an explicit DRM format modifier can be created",
        )?;
        if fds.is_empty() {
            return Err(ConsumerRhiError::Gpu(
                "ConsumerVulkanTexture::import_render_target_dma_buf: empty fd vec".into(),
            ));
        }
        if plane_offsets.len() != fds.len() || plane_strides.len() != fds.len() {
            return Err(ConsumerRhiError::Gpu(format!(
                "import_render_target_dma_buf: plane arrays length mismatch — fds={} offsets={} strides={}",
                fds.len(),
                plane_offsets.len(),
                plane_strides.len()
            )));
        }
        if drm_format_modifier == 0 {
            return Err(ConsumerRhiError::Gpu(
                "import_render_target_dma_buf: zero (LINEAR) modifier — host should have allocated a tiled modifier; LINEAR DMA-BUFs are sampler-only on NVIDIA".into(),
            ));
        }

        let device = vulkan_device.device();
        let vk_format = texture_format_to_vk(format);
        // Same usage set as the raw create_info builder below — tracked
        // separately so VulkanTextureLike::vk_image_usage_flags can
        // report it without re-reading the image_create_info chain.
        let usage_flags = vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::STORAGE;

        let plane_layouts: Vec<vk::SubresourceLayout> = plane_offsets
            .iter()
            .zip(plane_strides.iter())
            .map(|(off, stride)| vk::SubresourceLayout {
                offset: *off,
                size: 0,
                row_pitch: *stride,
                array_pitch: 0,
                depth_pitch: 0,
            })
            .collect();

        let mut explicit_modifier_info = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::builder()
            .drm_format_modifier(drm_format_modifier)
            .plane_layouts(&plane_layouts);
        let mut external_image_info = vk::ExternalMemoryImageCreateInfo::builder()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);

        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk_format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(usage_flags)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut explicit_modifier_info)
            .push_next(&mut external_image_info);

        let image = unsafe { device.create_image(&image_info, None) }.map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "import_render_target_dma_buf: create_image failed (modifier=0x{:016x}): {e}",
                drm_format_modifier
            ))
        })?;

        let mem_requirements = unsafe { device.get_image_memory_requirements(image) };
        let alloc_size = allocation_size.max(mem_requirements.size);

        // Single-plane import covers BGRA / RGBA — the formats #510
        // currently publishes RT modifiers for. Multi-plane import via
        // VkBindImagePlaneMemoryInfo is added when a multi-plane
        // consumer surfaces.
        let memory = vulkan_device
            .import_dma_buf_memory_dedicated_to_image(
                fds[0],
                alloc_size,
                mem_requirements.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                image,
            )
            .inspect_err(|_| {
                unsafe { device.destroy_image(image, None) };
            })?;

        unsafe { device.bind_image_memory(image, memory, 0) }.map_err(|e| {
            vulkan_device.free_imported_memory(memory);
            unsafe { device.destroy_image(image, None) };
            ConsumerRhiError::Gpu(format!(
                "import_render_target_dma_buf: bind_image_memory failed: {e}"
            ))
        })?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            image,
            imported_memory: memory,
            imported_memory_size: alloc_size,
            vk_image_tiling: vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT,
            vk_image_usage_flags: usage_flags,
            cached_image_view: OnceLock::new(),
            drm_format_modifier,
            width,
            height,
            format,
            #[cfg(target_os = "macos")]
            backing_iosurface: None,
        })
    }

    /// Import a host-allocated `VkImage` from its opaque handle as a DEVICE_LOCAL
    /// OPTIMAL image on the consumer device — the cross-process image
    /// flavor of a device without DMA-BUF, and the Vulkan → CUDA interop
    /// flavor of one with.
    ///
    /// Pairs with the host's
    /// [`streamlib::vulkan::rhi::HostVulkanTexture::new_exported_as_an_opaque_handle`].
    /// The image is rebuilt with the registration's `vk_image_usage` — the
    /// host's create-time usage, which the bind requirements depend on —
    /// for any single-plane format, OPTIMAL tiling and no DRM modifier
    /// chain. For DRM-modifier tiled DMA-BUF imports, use
    /// [`Self::import_render_target_dma_buf`].
    ///
    /// `allocation_size` must be ≥ the consumer's
    /// `vkGetImageMemoryRequirements(image).size`; pass the host's
    /// `HostVulkanTexture::vma_allocation_size()` to avoid bind
    /// failures across the boundary.
    ///
    /// `stated_memory_type_index` is the registration's
    /// `vk_memory_type_index` — the type the exporter allocated from, which
    /// an opaque handle gives an importer no way to derive. One the rebuilt image
    /// cannot bind is refused by name.
    #[allow(
        clippy::too_many_arguments,
        reason = "each argument is one field of the external memory import Vulkan asks for"
    )]
    pub fn from_opaque_handle(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        opaque_handle: OwnedOpaqueHandle,
        width: u32,
        height: u32,
        format: TextureFormat,
        vk_image_usage: u32,
        allocation_size: vk::DeviceSize,
        stated_memory_type_index: u32,
    ) -> Result<Self> {
        if format.plane_count() != 1 {
            return Err(ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTexture::from_opaque_handle: format {format:?} is multi-plane; an \
                 opaque handle's image crosses as one memory block no import can split into planes"
            )));
        }
        if width == 0 || height == 0 {
            return Err(ConsumerRhiError::Gpu(
                "ConsumerVulkanTexture::from_opaque_handle: width and height must be > 0".into(),
            ));
        }
        let usage_flags = vk::ImageUsageFlags::from_bits(vk_image_usage)
            .filter(|usage| !usage.is_empty())
            .ok_or_else(|| {
                ConsumerRhiError::Gpu(format!(
                    "ConsumerVulkanTexture::from_opaque_handle: vk_image_usage {vk_image_usage:#x} \
                     is not a usage this consumer can rebuild the image with"
                ))
            })?;

        let device = vulkan_device.device();
        let vk_format = texture_format_to_vk(format);

        let mut external_image_info =
            vk::ExternalMemoryImageCreateInfo::builder().handle_types(OPAQUE_MEMORY_HANDLE_TYPE);

        // An import states every parameter the engine made the image with.
        let queue_families_sharing_it = vulkan_device.queue_families_sharing_an_exported_image();
        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk_format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage_flags)
            .sharing_mode(if queue_families_sharing_it.is_empty() {
                vk::SharingMode::EXCLUSIVE
            } else {
                vk::SharingMode::CONCURRENT
            })
            .queue_family_indices(queue_families_sharing_it)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_image_info);

        let image = unsafe { device.create_image(&image_info, None) }.map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTexture::from_opaque_handle: create_image failed: {e}"
            ))
        })?;

        let mem_requirements = unsafe { device.get_image_memory_requirements(image) };
        let alloc_size = allocation_size.max(mem_requirements.size);

        let memory = refuse_unless_the_imported_resource_can_bind_the_stated_memory_type_index(
            "ConsumerVulkanTexture::from_opaque_handle",
            mem_requirements.memory_type_bits,
            stated_memory_type_index,
        )
        .and_then(|()| {
            vulkan_device
                .import_opaque_handle_memory_dedicated_to_image_at_stated_memory_type_index(
                    opaque_handle,
                    alloc_size,
                    stated_memory_type_index,
                    image,
                )
        })
        .inspect_err(|_| unsafe { device.destroy_image(image, None) })?;

        unsafe { device.bind_image_memory(image, memory, 0) }.map_err(|e| {
            vulkan_device.free_imported_memory(memory);
            unsafe { device.destroy_image(image, None) };
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTexture::from_opaque_handle: bind_image_memory failed: {e}"
            ))
        })?;
        if !queue_families_sharing_it.is_empty() {
            vulkan_device.note_an_image_shared_between_queue_families(image);
        }

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            image,
            imported_memory: memory,
            imported_memory_size: alloc_size,
            vk_image_tiling: vk::ImageTiling::OPTIMAL,
            vk_image_usage_flags: usage_flags,
            cached_image_view: OnceLock::new(),
            // An opaque handle has no DRM modifier — zero is "not applicable".
            drm_format_modifier: 0,
            width,
            height,
            format,
            #[cfg(target_os = "macos")]
            backing_iosurface: None,
        })
    }

    /// Import a single-plane LINEAR DMA-BUF as a sampler-only image.
    ///
    /// Use [`Self::import_render_target_dma_buf`] when the consumer
    /// will render INTO the imported image — LINEAR is sampler-only on
    /// NVIDIA. Refused by name, before any Vulkan call, on a device without
    /// `VK_EXT_external_memory_dma_buf`.
    #[cfg(unix)]
    pub fn from_dma_buf_fd(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        fd: std::os::unix::io::RawFd,
        width: u32,
        height: u32,
        format: TextureFormat,
        allocation_size: vk::DeviceSize,
    ) -> Result<Self> {
        vulkan_device.refuse_unless_device_extension_is_enabled(
            "ConsumerVulkanTexture::from_dma_buf_fd",
            vk::EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION,
            "no DMA-BUF can be imported",
        )?;
        let device = vulkan_device.device();
        let vk_format = texture_format_to_vk(format);
        let usage_flags = vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::SAMPLED;

        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk_format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::LINEAR)
            .usage(usage_flags)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .build();

        let image = unsafe { device.create_image(&image_info, None) }.map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTexture::from_dma_buf_fd: create_image failed: {e}"
            ))
        })?;

        let mem_requirements = unsafe { device.get_image_memory_requirements(image) };
        let alloc_size = allocation_size.max(mem_requirements.size);

        let memory = vulkan_device
            .import_dma_buf_memory(
                fd,
                alloc_size,
                mem_requirements.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .inspect_err(|_| {
                unsafe { device.destroy_image(image, None) };
            })?;

        unsafe { device.bind_image_memory(image, memory, 0) }.map_err(|e| {
            vulkan_device.free_imported_memory(memory);
            unsafe { device.destroy_image(image, None) };
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTexture::from_dma_buf_fd: bind_image_memory failed: {e}"
            ))
        })?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            image,
            imported_memory: memory,
            imported_memory_size: alloc_size,
            vk_image_tiling: vk::ImageTiling::LINEAR,
            vk_image_usage_flags: usage_flags,
            cached_image_view: OnceLock::new(),
            drm_format_modifier: 0,
            width,
            height,
            format,
            #[cfg(target_os = "macos")]
            backing_iosurface: None,
        })
    }

    /// Import an IOSurface another process allocated as an image on the
    /// consumer device, per the contract in
    /// [`crate::create_image_over_iosurface`]: `OPTIMAL` over the surface's own
    /// rows, with the usage the registration stated, bound to device-local
    /// memory that is not host-visible. The extent, the element size and the
    /// usage bits are checked first and refused by name.
    ///
    /// Reach the pixels on the CPU through the surface, never by mapping the
    /// image's memory: MoltenVK maps a private copy there.
    #[cfg(target_os = "macos")]
    pub fn from_iosurface(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        iosurface: &objc2_io_surface::IOSurfaceRef,
        width: u32,
        height: u32,
        format: TextureFormat,
        usage: crate::VulkanImageUsage,
    ) -> Result<Self> {
        const OPERATION: &str = "ConsumerVulkanTexture::from_iosurface";
        if !vulkan_device.supports_metal_objects_interop() {
            return Err(ConsumerRhiError::Gpu(format!(
                "{OPERATION}: VK_EXT_metal_objects is not enabled on this device, so an \
                 IOSurface cannot be imported as an image"
            )));
        }
        if (iosurface.width(), iosurface.height()) != (width as usize, height as usize) {
            return Err(ConsumerRhiError::Gpu(format!(
                "{OPERATION}: the IOSurface is {}x{}, not the registered {width}x{height}",
                iosurface.width(),
                iosurface.height()
            )));
        }
        if let Some(refusal) =
            crate::refusal_of_an_iosurface_for_an_image_of_format(iosurface, format)
        {
            return Err(ConsumerRhiError::Gpu(format!("{OPERATION}: {refusal}")));
        }
        let usage_flags = usage
            .as_vk_or_refusal()
            .map_err(|refusal| ConsumerRhiError::Gpu(format!("{OPERATION}: {refusal}")))?;

        let device = vulkan_device.device();
        // SAFETY: the extension is enabled (checked above) and the surface is
        // retained below for the image's whole life.
        let image = unsafe {
            crate::create_image_over_iosurface(
                device,
                iosurface,
                width,
                height,
                texture_format_to_vk(format),
                usage_flags,
                &[],
            )
        }
        .map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "{OPERATION}: the driver refused a {width}x{height} {format:?} image over the \
                 IOSurface: {e}"
            ))
        })?;
        // SAFETY: `image` was just created on this device.
        let memory_requirements = unsafe { device.get_image_memory_requirements(image) };
        let memory = vulkan_device
            .allocate_device_local_memory_for_an_iosurface_backed_image(
                memory_requirements.size,
                memory_requirements.memory_type_bits,
            )
            // SAFETY: nothing else holds the image yet.
            .inspect_err(|_| unsafe { device.destroy_image(image, None) })?;
        // SAFETY: `memory` was allocated for this image's requirements.
        unsafe { device.bind_image_memory(image, memory, 0) }.map_err(|e| {
            vulkan_device.free_imported_memory(memory);
            // SAFETY: nothing else holds the image yet.
            unsafe { device.destroy_image(image, None) };
            ConsumerRhiError::Gpu(format!("{OPERATION}: bind_image_memory failed: {e}"))
        })?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            image,
            imported_memory: memory,
            imported_memory_size: memory_requirements.size,
            vk_image_tiling: vk::ImageTiling::OPTIMAL,
            vk_image_usage_flags: usage_flags,
            cached_image_view: OnceLock::new(),
            drm_format_modifier: 0,
            width,
            height,
            format,
            backing_iosurface: Some(objc2_core_foundation::CFRetained::from(iosurface)),
        })
    }

    /// The IOSurface an image imported by [`Self::from_iosurface`] is created
    /// over — the door to its pixels on the CPU.
    #[cfg(target_os = "macos")]
    pub fn backing_iosurface(&self) -> Option<&objc2_io_surface::IOSurfaceRef> {
        self.backing_iosurface.as_deref()
    }

    /// The device this was imported onto.
    pub fn vulkan_device(&self) -> &Arc<ConsumerVulkanDevice> {
        &self.vulkan_device
    }

    /// Underlying `VkImage` handle.
    pub fn image(&self) -> vk::Image {
        self.image
    }

    /// Texture width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Texture height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Texture format.
    pub fn format(&self) -> TextureFormat {
        self.format
    }

    /// DRM format modifier propagated from the host's allocation. Zero
    /// for textures imported via [`Self::from_dma_buf_fd`] (LINEAR).
    pub fn chosen_drm_format_modifier(&self) -> u64 {
        self.drm_format_modifier
    }

    /// Consumer-side QFOT acquire into `target` — the barrier a foreign
    /// process issues after importing so its layout tracking starts from
    /// the layout the producer published. No-op when `target` is
    /// UNDEFINED. Thin vk-free wrapper over
    /// [`ConsumerVulkanDevice::acquire_from_foreign`] so non-RHI callers
    /// (the Python wheel) can join the layout protocol without touching
    /// Vulkan types.
    pub fn acquire_from_foreign_layout(&self, target: crate::VulkanLayout) -> Result<()> {
        self.vulkan_device
            .acquire_from_foreign(self.image, target.as_vk())
    }

    /// Producer-side QFOT release declaring `dst` as the post-use layout
    /// and returning ownership to the external family. Thin vk-free
    /// wrapper over [`ConsumerVulkanDevice::release_to_foreign`].
    pub fn release_to_foreign_layout(
        &self,
        src: crate::VulkanLayout,
        dst: crate::VulkanLayout,
    ) -> Result<()> {
        self.vulkan_device
            .release_to_foreign(self.image, src.as_vk(), dst.as_vk())
    }

    /// [`Self::acquire_from_foreign_layout`], recorded into `command_buffer`
    /// after `after_stages` of the semaphore wait its submission opens with,
    /// as [`ConsumerVulkanDevice::record_acquire_from_foreign`] records it.
    ///
    /// # Safety
    /// `command_buffer` is recording, on a pool of `recorded_for_queue_family`
    /// on the texture's device.
    pub unsafe fn record_acquire_from_foreign_layout(
        &self,
        command_buffer: vk::CommandBuffer,
        recorded_for_queue_family: u32,
        target: crate::VulkanLayout,
        after_stages: vk::PipelineStageFlags2,
    ) -> Result<()> {
        unsafe {
            self.vulkan_device.record_acquire_from_foreign(
                command_buffer,
                recorded_for_queue_family,
                self.image,
                target.as_vk(),
                after_stages,
            )
        }
    }

    /// [`Self::release_to_foreign_layout`], recorded into `command_buffer`
    /// as [`ConsumerVulkanDevice::record_release_to_foreign`] records it.
    ///
    /// # Safety
    /// `command_buffer` is recording, on a pool of `recorded_for_queue_family`
    /// on the texture's device.
    pub unsafe fn record_release_to_foreign_layout(
        &self,
        command_buffer: vk::CommandBuffer,
        recorded_for_queue_family: u32,
        src: crate::VulkanLayout,
        dst: crate::VulkanLayout,
    ) -> Result<()> {
        unsafe {
            self.vulkan_device.record_release_to_foreign(
                command_buffer,
                recorded_for_queue_family,
                self.image,
                src.as_vk(),
                dst.as_vk(),
            )
        }
    }

    /// Lazy-cached `VkImageView` covering the texture's full subresource
    /// range. Created on first call; subsequent calls return the cached
    /// handle.
    pub fn image_view(&self) -> Result<vk::ImageView> {
        if let Some(&view) = self.cached_image_view.get() {
            return Ok(view);
        }
        let vk_format = texture_format_to_vk(self.format);
        let view_info = vk::ImageViewCreateInfo::builder()
            .image(self.image)
            .view_type(vk::ImageViewType::_2D)
            .format(vk_format)
            .subresource_range(
                vk::ImageSubresourceRange::builder()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(0)
                    .level_count(1)
                    .base_array_layer(0)
                    .layer_count(1)
                    .build(),
            )
            .build();
        let view = unsafe {
            self.vulkan_device
                .device()
                .create_image_view(&view_info, None)
        }
        .map_err(|e| ConsumerRhiError::Gpu(format!("create_image_view failed: {e}")))?;
        Ok(*self.cached_image_view.get_or_init(|| view))
    }
}

impl Drop for ConsumerVulkanTexture {
    fn drop(&mut self) {
        if let Some(&view) = self.cached_image_view.get() {
            unsafe { self.vulkan_device.device().destroy_image_view(view, None) };
        }
        self.vulkan_device
            .forget_an_image_shared_between_queue_families(self.image);
        unsafe { self.vulkan_device.device().destroy_image(self.image, None) };
        self.vulkan_device
            .free_imported_memory(self.imported_memory);
    }
}

unsafe impl Send for ConsumerVulkanTexture {}
unsafe impl Sync for ConsumerVulkanTexture {}

impl VulkanTextureLike for ConsumerVulkanTexture {
    fn image(&self) -> Option<vk::Image> {
        Some(ConsumerVulkanTexture::image(self))
    }
    fn chosen_drm_format_modifier(&self) -> u64 {
        ConsumerVulkanTexture::chosen_drm_format_modifier(self)
    }
    fn width(&self) -> u32 {
        ConsumerVulkanTexture::width(self)
    }
    fn height(&self) -> u32 {
        ConsumerVulkanTexture::height(self)
    }
    fn format(&self) -> TextureFormat {
        ConsumerVulkanTexture::format(self)
    }
    fn vk_format(&self) -> vk::Format {
        texture_format_to_vk(self.format)
    }
    fn vk_image_tiling(&self) -> vk::ImageTiling {
        self.vk_image_tiling
    }
    fn vk_image_usage_flags(&self) -> vk::ImageUsageFlags {
        self.vk_image_usage_flags
    }
    fn vk_memory(&self) -> vk::DeviceMemory {
        self.imported_memory
    }
    fn vk_memory_size(&self) -> vk::DeviceSize {
        self.imported_memory_size
    }
    // Defaults cover sample_count, level_count, memory_offset (0 because
    // import binds at offset 0), memory_property_flags (DEVICE_LOCAL —
    // both consumer-side import paths request DEVICE_LOCAL), protected,
    // ycbcr_conversion_handle.
}

#[cfg(all(test, target_os = "macos"))]
mod iosurface_import_tests {
    use super::*;
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use objc2_io_surface::{
        IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfaceWidth,
    };

    fn a_private_iosurface(
        width: u32,
        height: u32,
        bytes_per_element: u32,
    ) -> CFRetained<IOSurfaceRef> {
        let width_number = CFNumber::new_i64(i64::from(width));
        let height_number = CFNumber::new_i64(i64::from(height));
        let bytes_per_element_number = CFNumber::new_i64(i64::from(bytes_per_element));
        // SAFETY: the IOSurface property keys are immutable framework statics.
        let keys: [&CFString; 3] =
            unsafe { [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement] };
        let values: [&CFType; 3] = [&width_number, &height_number, &bytes_per_element_number];
        let properties = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: the dictionary holds only documented keys with CFNumber values.
        unsafe { IOSurfaceRef::new(properties.as_opaque()) }.expect("IOSurfaceCreate")
    }

    fn try_create_device() -> Option<Arc<ConsumerVulkanDevice>> {
        match crate::consumer_vulkan_device::consumer_vulkan_device_on_the_first_device_the_loader_enumerates() {
            Ok(device) => Some(Arc::new(device)),
            Err(unavailable) => {
                println!("Skipping test — ConsumerVulkanDevice unavailable: {unavailable}");
                None
            }
        }
    }

    const STORAGE_AND_TRANSFER: crate::VulkanImageUsage = crate::VulkanImageUsage(
        vk::ImageUsageFlags::TRANSFER_SRC.bits()
            | vk::ImageUsageFlags::TRANSFER_DST.bits()
            | vk::ImageUsageFlags::SAMPLED.bits()
            | vk::ImageUsageFlags::STORAGE.bits(),
    );

    #[test]
    fn an_iosurface_imports_as_an_image_that_holds_its_surface() {
        let Some(device) = try_create_device() else {
            return;
        };
        let iosurface = a_private_iosurface(37, 5, 4);
        let live_before = device.live_import_allocation_count();
        let texture = ConsumerVulkanTexture::from_iosurface(
            &device,
            &iosurface,
            37,
            5,
            TextureFormat::Bgra8Unorm,
            STORAGE_AND_TRANSFER,
        )
        .expect("a 4-byte-element surface imports as a BGRA8 image");
        assert_ne!(texture.image(), vk::Image::null());
        assert_eq!(texture.vk_image_tiling, vk::ImageTiling::OPTIMAL);
        assert_eq!(
            texture.backing_iosurface().map(IOSurfaceRef::id),
            Some(iosurface.id())
        );
        texture
            .image_view()
            .expect("a view over the imported image");
        drop(texture);
        assert_eq!(device.live_import_allocation_count(), live_before);
    }

    #[test]
    fn a_surface_whose_elements_are_not_the_formats_is_refused_by_name() {
        let Some(device) = try_create_device() else {
            return;
        };
        let refused = ConsumerVulkanTexture::from_iosurface(
            &device,
            &a_private_iosurface(16, 16, 4),
            16,
            16,
            TextureFormat::Rgba16Float,
            STORAGE_AND_TRANSFER,
        )
        .err()
        .expect("a 4-byte element is not an 8-byte RGBA16F texel");
        assert!(refused.to_string().contains("4-byte elements"), "{refused}");
    }

    #[test]
    fn a_usage_carrying_an_unknown_bit_is_refused_by_name() {
        let Some(device) = try_create_device() else {
            return;
        };
        let refused = ConsumerVulkanTexture::from_iosurface(
            &device,
            &a_private_iosurface(16, 16, 4),
            16,
            16,
            TextureFormat::Rgba8Unorm,
            crate::VulkanImageUsage(STORAGE_AND_TRANSFER.0 | 1 << 31),
        )
        .err()
        .expect("an unknown usage bit");
        assert!(
            refused.to_string().contains("no VkImageUsageFlagBits"),
            "{refused}"
        );
    }

    #[test]
    fn a_surface_of_another_extent_than_registered_is_refused_by_name() {
        let Some(device) = try_create_device() else {
            return;
        };
        let refused = ConsumerVulkanTexture::from_iosurface(
            &device,
            &a_private_iosurface(16, 16, 4),
            32,
            16,
            TextureFormat::Rgba8Unorm,
            STORAGE_AND_TRANSFER,
        )
        .err()
        .expect("the extent disagrees");
        assert!(
            refused.to_string().contains("not the registered 32x16"),
            "{refused}"
        );
    }
}
