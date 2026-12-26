// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `streamlib_adapter_vulkan::tests::conformance` — runs the public
//! `run_conformance` suite from `streamlib-surface-adapter` against a real
//! Vulkan adapter wired to a host-allocated render-target image
//! and an exportable timeline semaphore.
//!
//! Exercises the same eight contracts MockAdapter passes (acquire/drop
//! pairs, parallel reads, `WriteContended` on contention, `try_acquire_*`
//! returning `Ok(None)`, multi-thread Send+Sync). A green run confirms
//! the trait shape is honored — it does NOT prove cross-process
//! correctness; that's the round-trip and crash tests.

#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

#[path = "support/render_target_texture.rs"]
mod render_target_texture;

use std::sync::Arc;
use streamlib::sdk::engine::{HostGpuDeviceExt, HostTextureExt};

use streamlib::sdk::context::GpuContext;
use streamlib::sdk::engine::host_rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};
use streamlib::sdk::rhi::TextureFormat;
use streamlib_adapter_vulkan::{HostSurfaceRegistration, VulkanLayout, VulkanSurfaceAdapter};
use streamlib_surface_adapter::testing::{empty_surface, run_conformance};
use streamlib_surface_adapter::{
    AdapterError, StreamlibSurface, SurfaceAdapter, SurfaceFormat, SurfaceId, SurfaceSyncState,
    SurfaceTransportHandle, SurfaceUsage,
};

fn try_init_gpu() -> Option<GpuContext> {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("streamlib_adapter_vulkan=debug,streamlib=warn")
        .try_init();
    GpuContext::init_for_platform_sync().ok()
}

fn register_one(
    adapter: &VulkanSurfaceAdapter<HostVulkanDevice>,
    gpu: &GpuContext,
    id: SurfaceId,
) -> StreamlibSurface {
    let stream_tex = render_target_texture::acquire_render_target_texture(
        gpu,
        64,
        64,
        TextureFormat::Bgra8Unorm,
    )
    .expect("acquire_render_target_texture");
    let texture = stream_tex.vulkan_inner().clone();
    // Single-writer-per-edge per
    // the single-writer-per-edge timeline rule: two
    // independent timelines, one per edge of the producer ↔ consumer
    // pair.
    let produce_done = Arc::new(
        HostVulkanTimelineSemaphore::new(adapter.device().device(), 0)
            .expect("produce_done timeline"),
    );
    let consume_done = Arc::new(
        HostVulkanTimelineSemaphore::new(adapter.device().device(), 0)
            .expect("consume_done timeline"),
    );
    adapter
        .register_host_surface(
            id,
            HostSurfaceRegistration {
                texture,
                produce_done,
                consume_done,
                initial_layout: VulkanLayout::UNDEFINED,
            },
        )
        .expect("register_host_surface");
    StreamlibSurface::new(
        id,
        64,
        64,
        SurfaceFormat::Bgra8,
        SurfaceUsage::RENDER_TARGET | SurfaceUsage::SAMPLED,
        SurfaceTransportHandle::empty(),
        SurfaceSyncState::default(),
    )
}

struct ConformanceFactory<'a> {
    adapter: &'a VulkanSurfaceAdapter<HostVulkanDevice>,
    gpu: &'a GpuContext,
}

impl<'a> streamlib_surface_adapter::testing::ConformanceSurfaceFactory for ConformanceFactory<'a> {
    fn make(&self, id: SurfaceId) -> StreamlibSurface {
        register_one(self.adapter, self.gpu, id)
    }
}

#[test]
fn vulkan_adapter_passes_run_conformance() {
    let gpu = match try_init_gpu() {
        Some(g) => g,
        None => {
            println!("vulkan-adapter conformance: skipping — no Vulkan device available");
            return;
        }
    };
    let adapter = VulkanSurfaceAdapter::new(Arc::clone(gpu.device().vulkan_device()));

    let factory = ConformanceFactory {
        adapter: &adapter,
        gpu: &gpu,
    };
    run_conformance(&adapter, factory);

    let bogus = empty_surface(0xdead_beef);
    match adapter.acquire_read(&bogus) {
        Err(AdapterError::SurfaceNotFound { surface_id }) => {
            assert_eq!(surface_id, 0xdead_beef);
        }
        other => panic!("expected SurfaceNotFound, got {other:?}"),
    }
}

#[test]
fn duplicate_registration_returns_surface_already_registered() {
    let gpu = match try_init_gpu() {
        Some(g) => g,
        None => {
            println!(
                "vulkan-adapter duplicate-registration: skipping — no Vulkan device available"
            );
            return;
        }
    };
    let adapter = VulkanSurfaceAdapter::new(Arc::clone(gpu.device().vulkan_device()));
    let id: SurfaceId = 0xfeed_face;
    let _first = register_one(&adapter, &gpu, id);

    let stream_tex = render_target_texture::acquire_render_target_texture(
        &gpu,
        64,
        64,
        TextureFormat::Bgra8Unorm,
    )
    .expect("acquire_render_target_texture");
    let texture = stream_tex.vulkan_inner().clone();
    let produce_done = Arc::new(
        HostVulkanTimelineSemaphore::new(adapter.device().device(), 0)
            .expect("produce_done timeline"),
    );
    let consume_done = Arc::new(
        HostVulkanTimelineSemaphore::new(adapter.device().device(), 0)
            .expect("consume_done timeline"),
    );
    let result = adapter.register_host_surface(
        id,
        HostSurfaceRegistration {
            texture,
            produce_done,
            consume_done,
            initial_layout: VulkanLayout::UNDEFINED,
        },
    );
    match result {
        Err(AdapterError::SurfaceAlreadyRegistered { surface_id }) => {
            assert_eq!(surface_id, id);
        }
        other => panic!("expected SurfaceAlreadyRegistered, got {other:?}"),
    }
}
