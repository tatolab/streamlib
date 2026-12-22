// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! RHI device abstraction.

use crate::core::Result;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::host_rhi::HostTextureExt;

use super::command_queue::RhiCommandQueue;
use super::texture::{Texture, TextureDescriptor};

/// The process's one GPU device. Two live Vulkan devices in one process crash
/// MoltenVK and NVIDIA's Linux driver.
static PROCESS_GPU_DEVICE: std::sync::Mutex<Option<GpuDevice>> = std::sync::Mutex::new(None);

#[derive(Clone)]
pub struct GpuDevice {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) inner: std::sync::Arc<crate::vulkan::rhi::HostVulkanDevice>,

    #[cfg(target_os = "windows")]
    pub(crate) inner: std::sync::Arc<crate::windows::rhi::DX12Device>,

    /// Shared command queue for all GPU operations.
    command_queue: RhiCommandQueue,
}

impl GpuDevice {
    // Privileged Host-flavor accessor (`vulkan_device`) lives on the
    // [`crate::host_rhi::HostGpuDeviceExt`] extension trait —
    // type-system-enforced boundary so the SDK's public inherent impl
    // stays Host-free. Engine RHI helpers and in-tree adapters
    // `use crate::host_rhi::HostGpuDeviceExt;` to surface it.

    /// The process's one GPU device, created on the first call; every later
    /// or concurrent call returns that same device.
    pub fn new() -> Result<Self> {
        let mut process_gpu_device = PROCESS_GPU_DEVICE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(process_gpu_device) = process_gpu_device.as_ref() {
            return Ok(process_gpu_device.clone());
        }
        let created_gpu_device = Self::create_the_process_gpu_device()?;
        *process_gpu_device = Some(created_gpu_device.clone());
        Ok(created_gpu_device)
    }

    fn create_the_process_gpu_device() -> Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let device_arc = crate::vulkan::rhi::HostVulkanDevice::new()?;
            let vulkan_queue = device_arc.create_command_queue_wrapper();

            let command_queue = {
                let inner = crate::core::rhi::command_queue::RhiCommandQueueInner {
                    inner: std::sync::Arc::new(vulkan_queue),
                };
                RhiCommandQueue::from_arc_into_raw(std::sync::Arc::new(inner))
            };

            if crate::vulkan::rhi::memory_and_buffers::vulkan_buffer::VULKAN_DEVICE_FOR_IMPORT
                .set(std::sync::Arc::clone(&device_arc))
                .is_err()
            {
                return Err(crate::core::Error::GpuError(
                    "the external-handle import device was set before the process's GPU device \
                     was created"
                        .into(),
                ));
            }

            Ok(Self {
                inner: device_arc,
                command_queue,
            })
        }

        #[cfg(target_os = "windows")]
        {
            let dx12_device = crate::windows::rhi::DX12Device::new()?;
            let dx12_queue = dx12_device.create_command_queue_wrapper();
            let command_queue = {
                let inner = crate::core::rhi::command_queue::RhiCommandQueueInner {
                    inner: std::sync::Arc::new(dx12_queue),
                };
                RhiCommandQueue::from_arc_into_raw(std::sync::Arc::new(inner))
            };
            Ok(Self {
                inner: std::sync::Arc::new(dx12_device),
                command_queue,
            })
        }
    }

    /// Create a texture on this device.
    pub fn create_texture(&self, desc: &TextureDescriptor) -> Result<Texture> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let vulkan_texture = self.inner.create_texture(desc)?;
            Ok(Texture::from_vulkan(vulkan_texture))
        }

        #[cfg(target_os = "windows")]
        {
            let dx12_texture = self.inner.create_texture(desc)?;
            Ok(Texture::from_dx12(dx12_texture))
        }
    }

    /// Create a non-exportable, device-local texture for same-process consumers.
    ///
    /// Skips the DMA-BUF export pool where applicable. Use for textures that
    /// never cross process boundaries; reduces pressure on NVIDIA Linux's
    /// DMA-BUF allocation cap.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn create_texture_local(&self, desc: &TextureDescriptor) -> Result<Texture> {
        let vulkan_texture = self.inner.create_texture_local(desc)?;
        Ok(Texture::from_vulkan(vulkan_texture))
    }

    /// Create an OPAQUE_FD-exportable texture a foreign process can import
    /// whole — see [`crate::vulkan::rhi::HostVulkanTexture::new_opaque_fd_export`]
    /// for the usage it carries and the formats it takes.
    #[cfg(target_os = "linux")]
    pub fn create_texture_opaque_fd_export(&self, desc: &TextureDescriptor) -> Result<Texture> {
        let vulkan_texture = self.inner.create_texture_opaque_fd_export(desc)?;
        Ok(Texture::from_vulkan(vulkan_texture))
    }

    /// Create an explicit-DRM-modifier DMA-BUF texture a foreign process can
    /// import as the same tiled image. Errors when the format has no DRM
    /// FOURCC or the EGL probe advertised no RT-capable modifier for it.
    #[cfg(target_os = "linux")]
    pub fn create_texture_render_target_dma_buf(
        &self,
        desc: &TextureDescriptor,
    ) -> Result<Texture> {
        let vulkan_texture = self.inner.create_texture_render_target_dma_buf(desc)?;
        Ok(Texture::from_vulkan(vulkan_texture))
    }

    /// Create a texture over a fresh private IOSurface a foreign process can
    /// import from the surface's Mach port — see
    /// [`crate::vulkan::rhi::HostVulkanTexture::new_iosurface_backed`].
    #[cfg(target_os = "macos")]
    pub fn create_texture_iosurface_backed(&self, desc: &TextureDescriptor) -> Result<Texture> {
        let vulkan_texture = self.inner.create_texture_iosurface_backed(desc)?;
        Ok(Texture::from_vulkan(vulkan_texture))
    }

    pub fn command_queue(&self) -> &RhiCommandQueue {
        &self.command_queue
    }

    /// What this process has submitted to the device's queues so far.
    pub(crate) fn snapshot_of_queue_submissions_made_so_far(&self) -> GpuQueueSubmissionsSnapshot {
        GpuQueueSubmissionsSnapshot {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            vulkan_queue_submissions: self.inner.snapshot_of_queue_submissions_made_so_far(),
        }
    }

    /// Whether every queue submission `snapshot` names has completed, read
    /// without blocking.
    pub(crate) fn every_queue_submission_in_snapshot_has_completed(
        &self,
        snapshot: &GpuQueueSubmissionsSnapshot,
    ) -> Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.inner.every_queue_submission_in_snapshot_has_completed(
                &snapshot.vulkan_queue_submissions,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = snapshot;
            Ok(true)
        }
    }

    /// Signal every completion value of a surface owed to its readers, its
    /// write never submitted and its signal refused by the queue, that can be
    /// signaled by now, without blocking on the GPU. Refused by name where the
    /// device is known lost.
    pub(crate) fn signal_every_completion_value_owed(&self) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.inner.signal_every_timeline_value_owed()?;
        Ok(())
    }

    /// Refused, naming the device, once a call on it answered that it is lost,
    /// which every project of the runtime is told, since they share it.
    pub(crate) fn refuse_where_it_is_lost(&self) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.inner.refuse_where_it_is_lost()?;
        Ok(())
    }

    /// Block until every queue submission `snapshot` names has completed or
    /// `timeout` passes; `Ok(false)` on timeout.
    pub(crate) fn wait_for_every_queue_submission_in_snapshot(
        &self,
        snapshot: &GpuQueueSubmissionsSnapshot,
        timeout: std::time::Duration,
    ) -> Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.inner.wait_for_every_queue_submission_in_snapshot(
                &snapshot.vulkan_queue_submissions,
                timeout,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (snapshot, timeout);
            Ok(true)
        }
    }
}

/// What this process had submitted to a [`GpuDevice`]'s queues at one moment;
/// the default names no submission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuQueueSubmissionsSnapshot {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    vulkan_queue_submissions: crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot,
}

impl GpuQueueSubmissionsSnapshot {
    /// The snapshot naming the Vulkan queue submissions
    /// `vulkan_queue_submissions` names.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn of_vulkan_queue_submissions(
        vulkan_queue_submissions: crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot,
    ) -> Self {
        Self {
            vulkan_queue_submissions,
        }
    }

    /// The Vulkan queue submissions this snapshot names.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn vulkan_queue_submissions(
        &self,
    ) -> &crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot {
        &self.vulkan_queue_submissions
    }

    /// The later of the two snapshots on every queue.
    pub(crate) fn covering_both(&self, other: &Self) -> Self {
        Self {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            vulkan_queue_submissions: self
                .vulkan_queue_submissions
                .covering_both(&other.vulkan_queue_submissions),
        }
    }
}

impl std::fmt::Debug for GpuDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuDevice").finish()
    }
}

// GpuDevice is Send + Sync because the inner device types are
unsafe impl Send for GpuDevice {}
unsafe impl Sync for GpuDevice {}
