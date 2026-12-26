// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Shared scaffolding for the round-trip / crash subprocess tests.
//! Pulled in via `#[path = "common.rs"] mod common;` in each test file.

#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#![allow(
    dead_code,
    reason = "each test binary compiles its own copy and uses part of it"
)]

#[path = "support/render_target_texture.rs"]
pub(crate) mod render_target_texture;

#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd, RawFd};
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use streamlib::sdk::engine::{HostGpuDeviceExt, HostTextureExt};

/// The in-crate `vulkan_adapter_subprocess_helper` `[[bin]]` target,
/// surfaced by Cargo as `CARGO_BIN_EXE_<name>` because it lives in
/// this crate.
#[cfg(target_os = "linux")]
pub(crate) fn vulkan_adapter_subprocess_helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_vulkan_adapter_subprocess_helper"))
}

use streamlib::sdk::context::GpuContext;
use streamlib::sdk::engine::host_rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};
use streamlib::sdk::rhi::{Texture, TextureFormat};
use streamlib_adapter_vulkan::{
    HostSurfaceRegistration, VulkanContext, VulkanLayout, VulkanSurfaceAdapter,
};
use streamlib_surface_adapter::{
    StreamlibSurface, SurfaceFormat, SurfaceId, SurfaceSyncState, SurfaceTransportHandle,
    SurfaceUsage,
};

pub(crate) fn try_init_gpu() -> Option<GpuContext> {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("streamlib_adapter_vulkan=debug,streamlib=warn")
        .try_init();
    GpuContext::init_for_platform_sync().ok()
}

pub(crate) struct HostFixture {
    pub gpu: GpuContext,
    pub adapter: Arc<VulkanSurfaceAdapter<HostVulkanDevice>>,
    pub ctx: VulkanContext<HostVulkanDevice>,
}

impl HostFixture {
    pub(crate) fn try_new() -> Option<Self> {
        let gpu = try_init_gpu()?;
        let adapter = Arc::new(VulkanSurfaceAdapter::new(Arc::clone(
            gpu.device().vulkan_device(),
        )));
        let ctx = VulkanContext::new(Arc::clone(&adapter));
        Some(Self { gpu, adapter, ctx })
    }

    pub(crate) fn register_surface(
        &self,
        surface_id: SurfaceId,
        width: u32,
        height: u32,
    ) -> RegisteredSurface {
        let texture = render_target_texture::acquire_render_target_texture(
            &self.gpu,
            width,
            height,
            TextureFormat::Bgra8Unorm,
        )
        .expect("acquire_render_target_texture");
        // Single-writer-per-edge: each timeline has exactly one writer
        // process. produce_done is signaled by the producer side
        // (end_write_access); consume_done is signaled by the consumer
        // side (end_read_access). See
        // the single-writer-per-edge timeline rule.
        let produce_done = Arc::new(
            HostVulkanTimelineSemaphore::new_exportable(self.adapter.device().device(), 0)
                .expect("exportable produce_done timeline"),
        );
        let consume_done = Arc::new(
            HostVulkanTimelineSemaphore::new_exportable(self.adapter.device().device(), 0)
                .expect("exportable consume_done timeline"),
        );
        self.adapter
            .register_host_surface(
                surface_id,
                HostSurfaceRegistration {
                    texture: texture.vulkan_inner().clone(),
                    produce_done: Arc::clone(&produce_done),
                    consume_done: Arc::clone(&consume_done),
                    initial_layout: VulkanLayout::UNDEFINED,
                },
            )
            .expect("register host surface");
        let descriptor = StreamlibSurface::new(
            surface_id,
            width,
            height,
            SurfaceFormat::Bgra8,
            SurfaceUsage::RENDER_TARGET | SurfaceUsage::SAMPLED,
            SurfaceTransportHandle::empty(),
            SurfaceSyncState::default(),
        );
        RegisteredSurface {
            descriptor,
            texture,
            produce_done,
            consume_done,
            width,
            height,
        }
    }
}

pub(crate) struct RegisteredSurface {
    pub descriptor: StreamlibSurface,
    pub texture: Texture,
    /// `produce_done` timeline — signaled by the producer side
    /// (host's `end_write_access` or subprocess's write helper).
    pub produce_done: Arc<HostVulkanTimelineSemaphore>,
    /// `consume_done` timeline — signaled by the consumer side
    /// (host's `end_read_access` or subprocess's read helper).
    pub consume_done: Arc<HostVulkanTimelineSemaphore>,
    pub width: u32,
    pub height: u32,
}

/// Spawn a subprocess running the test helper binary with role `role`.
/// Returns the child handle and the parent end of the socketpair the
/// helper reads its descriptor + fds from.
#[cfg(target_os = "linux")]
pub(crate) fn spawn_helper(role: &str, host: &HostFixture) -> (Child, UnixStream) {
    let (parent, child) = UnixStream::pair().expect("socketpair");
    // Move the child end's fd into the helper's fd table without
    // closing it on exec; the parent side is normal Rust ownership.
    let child_fd = child.into_raw_fd();
    // Clear FD_CLOEXEC on the inherited fd so it survives `execve`.
    unsafe {
        let flags = libc::fcntl(child_fd, libc::F_GETFD);
        libc::fcntl(child_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
    }

    let bin_path = vulkan_adapter_subprocess_helper_path();
    let mut cmd = Command::new(bin_path);
    streamlib_consumer_rhi::name_the_runtime_vulkan_device_to_a_spawned_process(
        &mut cmd,
        host.adapter.device().physical_device_uuid(),
    );
    cmd.arg(role)
        .env("STREAMLIB_HELPER_SOCKET_FD", child_fd.to_string())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let child_proc = cmd.spawn().expect("spawn subprocess helper");
    // The helper inherited child_fd; close our copy to drop the
    // refcount. The parent UnixStream owns its end.
    unsafe { libc::close(child_fd) };
    (child_proc, parent)
}

/// Send the helper its descriptor + DMA-BUF fds + dual timeline FDs
/// (produce_done first, then consume_done) via SCM_RIGHTS. The fds
/// passed in are dup'd by the kernel; the caller retains ownership of
/// their copies (close after send). Single-writer-per-edge per
/// the single-writer-per-edge timeline rule: the helper
/// imports both timelines; whether it signals produce_done or
/// consume_done depends on its role.
#[cfg(target_os = "linux")]
pub(crate) fn send_helper_request(
    parent: &UnixStream,
    descriptor: &serde_json::Value,
    dma_buf_fds: &[RawFd],
    produce_done_fd: OwnedFd,
    consume_done_fd: OwnedFd,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(descriptor).expect("serialize");
    let mut all_fds: Vec<RawFd> = dma_buf_fds.to_vec();
    all_fds.push(produce_done_fd.as_raw_fd());
    all_fds.push(consume_done_fd.as_raw_fd());
    // `send_message_with_fds` already prefixes with a 4-byte BE length;
    // the helper reads the prefix, then `recv_message_with_fds` for the
    // payload.
    streamlib_surface_client::send_message_with_fds(parent, &body, &all_fds)
}

/// Read the helper's response (length-prefixed JSON, no fds).
#[cfg(target_os = "linux")]
pub(crate) fn recv_helper_response(parent: &UnixStream) -> serde_json::Value {
    let mut len_buf = [0u8; 4];
    let mut total = 0;
    while total < 4 {
        let n = unsafe {
            libc::read(
                parent.as_raw_fd(),
                len_buf[total..].as_mut_ptr() as *mut libc::c_void,
                4 - total,
            )
        };
        assert!(
            n > 0,
            "read response length: {}",
            std::io::Error::last_os_error()
        );
        total += n as usize;
    }
    let msg_len = u32::from_be_bytes(len_buf) as usize;
    let (payload, fds) =
        streamlib_surface_client::recv_message_with_fds(parent, msg_len, 1).expect("recv response");
    for fd in fds {
        unsafe { libc::close(fd) };
    }
    serde_json::from_slice(&payload).expect("parse helper response JSON")
}

/// Build the request descriptor the helper expects, using the
/// metadata stored on a registered surface.
#[cfg(target_os = "linux")]
pub(crate) fn helper_descriptor(
    role: &str,
    surface: &RegisteredSurface,
    wait_value: u64,
    clear_color: Option<[f32; 4]>,
) -> serde_json::Value {
    let plane_layout = surface
        .texture
        .vulkan_inner()
        .dma_buf_plane_layout()
        .expect("dma_buf_plane_layout");
    let plane_offsets: Vec<u64> = plane_layout.iter().map(|(o, _)| *o).collect();
    let plane_strides: Vec<u64> = plane_layout.iter().map(|(_, s)| *s).collect();
    let modifier = surface.texture.vulkan_inner().chosen_drm_format_modifier();

    serde_json::json!({
        "role": role,
        "width": surface.width,
        "height": surface.height,
        "drm_format_modifier": modifier,
        "plane_offsets": plane_offsets,
        "plane_strides": plane_strides,
        // Adapter buffer size is conservative: width * height * 4 bytes.
        "allocation_size": (surface.width as u64) * (surface.height as u64) * 4,
        "wait_value": wait_value,
        "clear_color": clear_color,
    })
}
