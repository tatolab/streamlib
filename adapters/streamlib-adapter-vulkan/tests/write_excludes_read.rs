// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `streamlib_adapter_vulkan::tests::write_excludes_read` — explicit
//! redundant-with-conformance test asserting that an active write guard
//! makes a concurrent `acquire_read` fail with `WriteContended`, and that
//! the read succeeds once the write guard drops.
//!
//! Conformance covers the same contract; this exists as a focused
//! regression that surfaces clearly in CI logs when contention semantics
//! drift.

#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

#[path = "support/render_target_texture.rs"]
mod render_target_texture;

use std::sync::Arc;
use streamlib::sdk::engine::{HostGpuDeviceExt, HostTextureExt};

use streamlib::sdk::context::GpuContext;
use streamlib::sdk::engine::host_rhi::HostVulkanTimelineSemaphore;
use streamlib::sdk::rhi::TextureFormat;
use streamlib_adapter_vulkan::{
    HostSurfaceRegistration, VulkanContext, VulkanLayout, VulkanSurfaceAdapter,
};
use streamlib_surface_adapter::{
    AdapterError, StreamlibSurface, SurfaceFormat, SurfaceId, SurfaceSyncState,
    SurfaceTransportHandle, SurfaceUsage,
};

fn try_init_gpu() -> Option<GpuContext> {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("streamlib_adapter_vulkan=debug,streamlib=warn")
        .try_init();
    GpuContext::init_for_platform_sync().ok()
}

#[test]
fn live_write_guard_blocks_acquire_read_until_dropped() {
    let gpu = match try_init_gpu() {
        Some(g) => g,
        None => {
            println!("write_excludes_read: skipping — no Vulkan device available");
            return;
        }
    };

    let adapter = Arc::new(VulkanSurfaceAdapter::new(Arc::clone(
        gpu.device().vulkan_device(),
    )));
    let ctx = VulkanContext::new(Arc::clone(&adapter));

    let surface_id: SurfaceId = 7;
    let stream_tex = render_target_texture::acquire_render_target_texture(
        &gpu,
        64,
        64,
        TextureFormat::Bgra8Unorm,
    )
    .expect("acquire_render_target_texture");
    let texture = stream_tex.vulkan_inner().clone();
    // Single-writer-per-edge per
    // the single-writer-per-edge timeline rule.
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
            surface_id,
            HostSurfaceRegistration {
                texture,
                produce_done,
                consume_done,
                initial_layout: VulkanLayout::UNDEFINED,
            },
        )
        .expect("register");

    let descriptor = StreamlibSurface::new(
        surface_id,
        64,
        64,
        SurfaceFormat::Bgra8,
        SurfaceUsage::RENDER_TARGET | SurfaceUsage::SAMPLED,
        SurfaceTransportHandle::empty(),
        SurfaceSyncState::default(),
    );

    let writer = ctx.acquire_write(&descriptor).expect("first acquire_write");
    match ctx.acquire_read(&descriptor) {
        Err(AdapterError::WriteContended { surface_id: id, .. }) => {
            assert_eq!(id, surface_id);
        }
        Err(other) => panic!("expected WriteContended, got {other:?}"),
        Ok(_) => panic!("acquire_read must fail while write held"),
    }
    drop(writer);

    let _r = ctx
        .acquire_read(&descriptor)
        .expect("acquire_read after writer dropped");
}
