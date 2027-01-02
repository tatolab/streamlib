// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::{
    VulkanShaderCapabilitySupport, VulkanTextureArraySupport, ray_tracing_tier_absent_refusal,
};

use super::{HostVulkanDevice, RayTracingPipelineProperties};

impl HostVulkanDevice {
    /// Get the graphics queue family index.
    pub fn queue_family_index(&self) -> u32 {
        self.queue_family_index
    }

    /// Get the dedicated transfer queue family index (falls back to graphics queue).
    pub fn transfer_queue_family_index(&self) -> u32 {
        self.transfer_queue_family_index
    }

    /// Whether memory crosses to another process or API as an opaque handle.
    pub fn supports_external_memory(&self) -> bool {
        self.supports_external_memory
    }

    /// Whether the device is a CPU-type software rasterizer.
    pub fn device_is_software(&self) -> bool {
        self.device_is_software
    }

    /// Whether the device counts what each pass does.
    pub(crate) fn counts_the_work_of_passes(&self) -> bool {
        self.counts_the_work_of_passes
    }

    /// Whether the shader of a draw's pixels writes to a buffer, as one that counts does.
    pub(crate) fn pixels_write_to_buffers(&self) -> bool {
        self.pixels_write_to_buffers
    }

    /// Whether a draw shades each tile of its picture at a rate read from a
    /// texture; where not, it shades every pixel.
    pub(crate) fn shades_tiles_at_rates_of_their_own(&self) -> bool {
        self.shades_tiles_at_rates_of_their_own
    }

    /// Whether the device samples block-compressed (BC) textures; where not,
    /// a texture of such a format is refused at its creation.
    pub(crate) fn samples_block_compressed_textures(&self) -> bool {
        self.samples_block_compressed_textures
    }

    /// Whether frames can cross as DMA-BUF; never on a software device.
    pub fn supports_dma_buf_export(&self) -> bool {
        self.supports_dma_buf_export
    }

    /// Whether `VK_EXT_external_memory_dma_buf` was enabled at device
    /// creation, so a DMA-BUF may be imported.
    pub fn supports_dma_buf_memory_import(&self) -> bool {
        self.supports_dma_buf_memory_import
    }

    /// Whether a timeline semaphore can be exported as an OPAQUE_FD.
    pub fn supports_semaphore_export(&self) -> bool {
        self.supports_semaphore_export
    }

    /// Whether the driver tolerates a failed cross-device DMA-BUF import
    /// attempt without perturbing per-handle-type kernel accounting for
    /// other export handle types (notably OPAQUE_FD).
    ///
    /// Cross-device meaning: the source DMA-BUF was allocated by a
    /// different DRM device (e.g. UVC camera kernel driver) than this
    /// `VkDevice`. Same-device DMA-BUF imports (e.g. a helper process's
    /// import of this device's own frames) are unaffected and always safe.
    ///
    /// Returns `false` on NVIDIA Linux today: failed cross-device DMA-BUF
    /// imports flake the engine's OPAQUE_FD allocation budget for the
    /// device's lifetime, even with the engine-side OPAQUE_FD sentinels
    /// from #637 in place. Returns `true` on Mesa drivers (Intel iris,
    /// AMD radeonsi) where the probe runs without observable side
    /// effects.
    pub fn supports_cross_device_dma_buf_probe(&self) -> bool {
        self.supports_cross_device_dma_buf_probe
    }

    /// Get the dedicated compute queue family index (if available).
    pub fn compute_queue_family_index(&self) -> Option<u32> {
        self.compute_queue_family_index
    }
}

impl HostVulkanDevice {
    /// Whether `VK_EXT_external_memory_host` was enabled at device
    /// construction — the imported tier of
    /// [`HostMappingReadByGpu`](crate::vulkan::rhi::HostMappingReadByGpu) is reachable only then.
    pub fn supports_host_pointer_import(&self) -> bool {
        self.has_external_memory_host
    }

    /// The alignment every imported host range must start and end on
    /// (`minImportedHostPointerAlignment`); zero when
    /// [`Self::supports_host_pointer_import`] is false.
    pub fn min_imported_host_pointer_alignment(&self) -> u64 {
        self.min_imported_host_pointer_alignment
    }

    /// Whether the `VK_KHR_ray_tracing_pipeline` extension chain
    /// (acceleration_structure + ray_tracing_pipeline +
    /// deferred_host_operations + pipeline_library) was enabled at
    /// device creation. Gates [`VulkanRayTracingKernel`] and
    /// [`VulkanAccelerationStructure`] construction.
    pub fn supports_ray_tracing_pipeline(&self) -> bool {
        self.has_ray_tracing_pipeline
    }

    /// `VkPhysicalDeviceRayTracingPipelinePropertiesKHR` snapshot
    /// queried at device construction. `Some(_)` whenever
    /// [`Self::supports_ray_tracing_pipeline`] is true.
    pub fn ray_tracing_pipeline_properties(&self) -> Option<RayTracingPipelineProperties> {
        self.ray_tracing_properties
    }

    /// Refuse a ray-tracing constructor on a device without the ray-tracing
    /// tier, naming the tier.
    pub(crate) fn refuse_without_the_ray_tracing_tier(
        &self,
        constructor_description: &str,
    ) -> crate::core::Result<()> {
        if self.has_ray_tracing_pipeline {
            return Ok(());
        }
        Err(ray_tracing_tier_absent_refusal(
            constructor_description,
            &self.device_name,
        ))
    }

    /// The numbers, subgroup operations and stages this device's driver serves,
    /// checked against each kernel stage before anything is built.
    pub(crate) fn shader_capability_support(&self) -> &VulkanShaderCapabilitySupport {
        &self.shader_capability_support
    }

    /// What this device serves of arrays of sampled textures, checked against
    /// each graphics kernel stage before anything is built.
    pub(crate) fn texture_array_support(&self) -> &VulkanTextureArraySupport {
        &self.texture_array_support
    }

    /// Whether a volume texture can be made: its slices are drawn through 2D
    /// views of its 3D image.
    pub(crate) fn serves_2d_views_of_3d_images(&self) -> bool {
        self.serves_2d_views_of_3d_images
    }

    /// The most samples an anisotropic kernel sampler may take, 1 when the
    /// device serves no anisotropic filtering.
    pub(crate) fn sampler_anisotropy_limit(&self) -> u32 {
        self.sampler_anisotropy_limit
    }
}

/// Whether `physical_device` resets a query with no command buffer, as a queue that only copies
/// needs.
pub(super) fn resets_queries_from_the_host(
    instance: &vulkanalia::Instance,
    physical_device: vulkanalia::vk::PhysicalDevice,
) -> bool {
    use vulkanalia::prelude::v1_4::InstanceV1_1;
    use vulkanalia::vk::{self, HasBuilder};
    let mut served = vk::PhysicalDeviceHostQueryResetFeatures::builder().build();
    let mut features2 = vk::PhysicalDeviceFeatures2::builder()
        .push_next(&mut served)
        .build();
    unsafe { instance.get_physical_device_features2(physical_device, &mut features2) };
    served.host_query_reset == vk::TRUE
}

/// The portability-subset features to enable on a portability implementation:
/// imageView2DOn3DImage where it is served, which a volume's slice views need.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(super) fn portability_subset_features(
    instance: &vulkanalia::Instance,
    physical_device: vulkanalia::vk::PhysicalDevice,
) -> vulkanalia::vk::PhysicalDevicePortabilitySubsetFeaturesKHR {
    use vulkanalia::prelude::v1_4::InstanceV1_1;
    use vulkanalia::vk::{self, HasBuilder};
    let mut served = vk::PhysicalDevicePortabilitySubsetFeaturesKHR::builder().build();
    let mut features2 = vk::PhysicalDeviceFeatures2::builder()
        .push_next(&mut served)
        .build();
    unsafe { instance.get_physical_device_features2(physical_device, &mut features2) };
    vk::PhysicalDevicePortabilitySubsetFeaturesKHR::builder()
        .image_view_2d_on_3d_image(served.image_view_2d_on_3d_image == vk::TRUE)
        .build()
}
