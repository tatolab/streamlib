// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A dispatch the queue accepted whose wait then runs out still publishes to
//! the surface-share service the layout it leaves each bound surface in.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::context::SurfaceStore;
use crate::core::rhi::TextureDescriptor;
use crate::host_rhi::HostSurfaceStoreExt as _;
use crate::linux::surface_share::{SurfaceShareState, UnixSocketSurfaceService};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
const SURFACE_ID: &str = "written-while-held-back";
/// The bound on the dispatch's wait while the GPU is held back from running
/// it, so the wait runs out before the test lets the GPU go.
const A_DISPATCH_WAITS_AT_MOST_WHILE_HELD_BACK: Duration = Duration::from_millis(200);

const WRITE_ONE_SHADE_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> written_image;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    written_image[invocation.xy] = float4(0.0, 1.0, 0.0, 1.0);
}
";

/// A texture another process imports, registered with the surface-share
/// service in UNDEFINED, is written by a dispatch held back on the GPU past
/// the dispatch's wait. The dispatch answers the wait running out, and the
/// service holds the layout the storage-image write leaves the texture in.
#[test]
fn a_dispatch_whose_wait_runs_out_publishes_the_layout_it_leaves_its_surface_in() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
        .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING);
    let written = host
        .device()
        .create_texture_opaque_fd_export(&descriptor)
        .expect("an OPAQUE_FD storage image");
    sandbox
        .escalate(|full| {
            full.register_texture(SURFACE_ID, written.clone());
            Ok(())
        })
        .expect("the texture registers");

    let socket_directory = crate::core::test_support::a_temporary_directory_at_owner_only_mode()
        .expect("a directory for the test socket");
    let socket_path = socket_directory.path().join("surface-share.sock");
    let state = SurfaceShareState::new();
    let mut service = UnixSocketSurfaceService::new(state.clone(), socket_path.clone());
    service.start().expect("the surface-share service starts");
    let engine_surface_store = SurfaceStore::new(
        socket_path.to_string_lossy().into_owned(),
        "engine:written-while-held-back".to_string(),
    );
    engine_surface_store
        .connect()
        .expect("the engine's store connects");
    engine_surface_store
        .register_texture(
            SURFACE_ID,
            &written,
            None,
            None,
            streamlib_consumer_rhi::VulkanLayout::UNDEFINED,
        )
        .expect("the texture registers with the service");
    host.install_the_engines_surface_store(engine_surface_store)
        .expect("the engine's store installs");

    let kernel_id = register_slang_kernel(&sandbox, WRITE_ONE_SHADE_SLANG);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    host.wait_on_a_batchs_submission_at_most(Some(A_DISPATCH_WAITS_AT_MOST_WHILE_HELD_BACK));
    let dispatched = handle_run_compute_kernel(
        &sandbox,
        "written-while-held-back".to_string(),
        EscalateRequestRunComputeKernel {
            bindings: vec![EscalateRequestRunComputeKernelBinding {
                kind: EscalateComputeBindingKind::StorageImage,
                name: "written_image".to_string(),
                target_id: SURFACE_ID.to_string(),
            }],
            group_count_x: SIDE / 8,
            group_count_y: SIDE / 8,
            group_count_z: 1,
            kernel_id,
            push_constants_hex: String::new(),
            request_id: "written-while-held-back".to_string(),
        },
    );
    host.wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    let refusal = refusal_message(dispatched);
    assert!(
        refusal.contains("taken for hung"),
        "the dispatch failed for another reason than its wait running out: {refusal}"
    );
    let published = state
        .get_surface_planes(SURFACE_ID)
        .expect("the service holds the texture")
        .current_image_layout;
    assert_eq!(
        published,
        streamlib_consumer_rhi::VulkanLayout::GENERAL.0,
        "the service holds a layout other than the one the accepted dispatch leaves the texture in"
    );
}
