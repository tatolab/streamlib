// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Shared test scaffolding for the cpu-readback adapter integration
//! tests. Pulled in via `#[path = "common.rs"] mod common;` from each
//! test file.
//!
//! Post-#562 (Path E single-pattern shape) every host-side test
//! pre-allocates the staging buffers + timeline directly via the RHI
//! and constructs the adapter with an in-process trigger. No
//! surface-share IPC, no cross-process wiring — the host adapter
//! sees the imported staging buffers natively as
//! `Arc<HostVulkanBuffer>` through `HostSurfaceRegistration<HostMarker>`.

#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#![allow(
    dead_code,
    reason = "each test binary compiles its own copy and uses part of it"
)]

#[path = "../../streamlib-adapter-vulkan/tests/support/render_target_texture.rs"]
pub(crate) mod render_target_texture;

use std::sync::{Arc, OnceLock};
use streamlib::sdk::engine::{HostGpuDeviceExt, HostTextureExt};

use streamlib::sdk::context::GpuContext;
use streamlib::sdk::engine::host_rhi::{
    HostMarker, HostVulkanBuffer, HostVulkanDevice, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::error::Error;
use streamlib::sdk::rhi::TextureFormat;
use streamlib_adapter_cpu_readback::{
    CpuReadbackContext, CpuReadbackCopyTrigger, CpuReadbackSurfaceAdapter, HostSurfaceRegistration,
    InProcessCpuReadbackCopyTrigger, VulkanLayout,
};
use streamlib_surface_adapter::{
    StreamlibSurface, SurfaceFormat, SurfaceId, SurfaceSyncState, SurfaceTransportHandle,
    SurfaceUsage,
};

/// Convenience alias — every host-side test instantiates the adapter
/// against a real `HostVulkanDevice`.
pub(crate) type HostAdapter = CpuReadbackSurfaceAdapter<HostVulkanDevice>;
pub(crate) type HostContext = CpuReadbackContext<HostVulkanDevice>;

/// Shared `GpuContext` for every test in this binary. Two `VkDevice`s
/// in one process race on NVIDIA Linux (see
/// the NVIDIA dual-device crash); a single
/// shared device is the standard mitigation for parallel-test
/// execution.
static SHARED_GPU: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();

pub(crate) fn try_init_gpu() -> Option<Arc<GpuContext>> {
    SHARED_GPU
        .get_or_init(|| {
            let _ = tracing_subscriber::fmt()
                .with_test_writer()
                .with_env_filter("streamlib_adapter_cpu_readback=debug,streamlib=warn")
                .try_init();
            GpuContext::init_for_platform_sync().ok().map(Arc::new)
        })
        .clone()
}

pub(crate) struct HostFixture {
    pub gpu: Arc<GpuContext>,
    pub adapter: Arc<HostAdapter>,
    pub ctx: HostContext,
    /// Typed handle to the in-process trigger so tests can read its
    /// `submit_pool_create_count()` (e.g. for #620's amortisation
    /// invariant). The adapter holds the `dyn`-erased `Arc`; this
    /// keeps the typed `Arc` alongside it.
    pub trigger: Arc<InProcessCpuReadbackCopyTrigger<HostVulkanDevice>>,
}

impl HostFixture {
    pub(crate) fn try_new() -> Option<Self> {
        Self::try_new_wrapping_copy_trigger(|in_process| {
            (
                in_process as Arc<dyn CpuReadbackCopyTrigger<HostMarker>>,
                (),
            )
        })
        .map(|(fixture, ())| fixture)
    }

    /// Fixture whose adapter drives whatever `wrap` returns around the
    /// in-process trigger — a test that needs to observe every trigger
    /// call passes a decorator, and gets its own handle on it back
    /// alongside the fixture. `self.trigger` stays the inner in-process
    /// trigger either way.
    pub(crate) fn try_new_wrapping_copy_trigger<T>(
        wrap: impl FnOnce(
            Arc<InProcessCpuReadbackCopyTrigger<HostVulkanDevice>>,
        ) -> (Arc<dyn CpuReadbackCopyTrigger<HostMarker>>, T),
    ) -> Option<(Self, T)> {
        let gpu = try_init_gpu()?;
        let host_device = Arc::clone(gpu.device().vulkan_device());
        let trigger = Arc::new(InProcessCpuReadbackCopyTrigger::new(Arc::clone(
            &host_device,
        )));
        let (copy_trigger, wrapper_handle) = wrap(Arc::clone(&trigger));
        let adapter = Arc::new(CpuReadbackSurfaceAdapter::new(
            Arc::clone(&host_device),
            copy_trigger,
        ));
        let ctx = CpuReadbackContext::new(Arc::clone(&adapter));
        Some((
            Self {
                gpu,
                adapter,
                ctx,
                trigger,
            },
            wrapper_handle,
        ))
    }

    /// Allocate a host BGRA8 `VkImage` + per-plane staging buffer +
    /// exportable timeline, register them with the adapter under
    /// `surface_id`, and return a [`StreamlibSurface`] descriptor
    /// pointing at the registration.
    pub(crate) fn register_surface(
        &self,
        surface_id: SurfaceId,
        width: u32,
        height: u32,
    ) -> StreamlibSurface {
        self.register_surface_with_format(
            surface_id,
            width,
            height,
            SurfaceFormat::Bgra8,
            TextureFormat::Bgra8Unorm,
        )
    }

    pub(crate) fn register_surface_with_format(
        &self,
        surface_id: SurfaceId,
        width: u32,
        height: u32,
        surface_format: SurfaceFormat,
        texture_format: TextureFormat,
    ) -> StreamlibSurface {
        self.try_register_surface_with_format(
            surface_id,
            width,
            height,
            surface_format,
            texture_format,
        )
        .expect("register_surface_with_format")
    }

    /// Fallible variant — returns `Err(Error)` when the host
    /// can't allocate a render-target image in `texture_format` on
    /// this driver (typically NV12 RT modifier missing on the EGL
    /// probe; on macOS the IOSurface-backed image is single-plane).
    /// Multi-plane tests use this to skip cleanly.
    pub(crate) fn try_register_surface_with_format(
        &self,
        surface_id: SurfaceId,
        width: u32,
        height: u32,
        surface_format: SurfaceFormat,
        texture_format: TextureFormat,
    ) -> Result<StreamlibSurface, Error> {
        let stream_texture = render_target_texture::acquire_render_target_texture(
            &self.gpu,
            width,
            height,
            texture_format,
        )?;
        let texture_arc = Arc::clone(stream_texture.vulkan_inner());

        // Allocate one HOST_VISIBLE staging buffer per logical plane.
        let plane_count = surface_format.plane_count();
        let mut staging_planes: Vec<Arc<HostVulkanBuffer>> =
            Vec::with_capacity(plane_count as usize);
        for plane_idx in 0..plane_count {
            let plane_w = surface_format.plane_width(width, plane_idx);
            let plane_h = surface_format.plane_height(height, plane_idx);
            let plane_bpp = surface_format.plane_bytes_per_pixel(plane_idx);
            let pb = HostVulkanBuffer::new(
                self.adapter.device(),
                (plane_w as u64) * (plane_h as u64) * (plane_bpp as u64),
            )
            .map_err(|e| Error::GpuError(format!("staging plane {plane_idx}: {e}")))?;
            staging_planes.push(Arc::new(pb));
        }

        let produce_done = Arc::new(
            HostVulkanTimelineSemaphore::new(self.adapter.device().device(), 0)
                .map_err(|e| Error::GpuError(format!("create produce_done timeline: {e}")))?,
        );
        let consume_done = Arc::new(
            HostVulkanTimelineSemaphore::new(self.adapter.device().device(), 0)
                .map_err(|e| Error::GpuError(format!("create consume_done timeline: {e}")))?,
        );
        self.adapter
            .register_host_surface(
                surface_id,
                HostSurfaceRegistration::<HostMarker> {
                    texture: Some(texture_arc),
                    staging_planes,
                    produce_done,
                    consume_done,
                    initial_image_layout: VulkanLayout::UNDEFINED,
                    format: surface_format,
                    width,
                    height,
                },
            )
            .map_err(|e| Error::GpuError(format!("register_host_surface: {e:?}")))?;
        Ok(StreamlibSurface::new(
            surface_id,
            width,
            height,
            surface_format,
            SurfaceUsage::CPU_READBACK,
            SurfaceTransportHandle::empty(),
            SurfaceSyncState::default(),
        ))
    }
}
