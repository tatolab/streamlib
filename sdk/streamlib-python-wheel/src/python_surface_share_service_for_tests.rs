// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A real surface-share service, for tests that have to prove a claim.
//!
//! The lease is the whole lifetime contract, and the wheel's device tests are
//! `requires_gpu` while CI declares no GPU runner — so anything about leases
//! that is not provable here is not protected anywhere. The service is the real
//! one on each platform — the Unix socket on Linux, raw Mach on macOS. On Linux
//! the surface behind it is a stand-in, a sized memfd, because a claim is
//! bookkeeping over an id and never touches the memory; on macOS it is a small
//! private IOSurface, the only thing the service registers.

#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicU64, Ordering};

use streamlib::sdk::context::SurfaceCheckOutLeaseRegistry;
#[cfg(target_os = "linux")]
use streamlib::sdk::engine::linux_surface_share::{SurfaceShareState, UnixSocketSurfaceService};
#[cfg(target_os = "linux")]
use streamlib_runtime_client_contract::directory_at_an_explicit_mode::{
    OWNER_ONLY_DIRECTORY_MODE, create_directory_and_its_missing_parents_at_mode,
};

/// A running service, and the lease table the pool reads to decide whether a
/// slot may be rehanded.
#[cfg(target_os = "linux")]
pub(crate) struct SurfaceShareUnderTest {
    _service: UnixSocketSurfaceService,
    pub(crate) socket_path: PathBuf,
    check_out_leases: Arc<SurfaceCheckOutLeaseRegistry>,
    socket_directory: PathBuf,
    /// Publisher connections held open for the test's lifetime: the service
    /// releases a publisher's surfaces when its connection drops.
    held_publisher_connections: parking_lot::Mutex<Vec<std::os::unix::net::UnixStream>>,
}

#[cfg(target_os = "linux")]
impl Drop for SurfaceShareUnderTest {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.socket_directory);
    }
}

#[cfg(target_os = "linux")]
impl SurfaceShareUnderTest {
    /// What the parent names the channel by in a helper's environment.
    pub(crate) fn channel_name_for_the_helper(&self) -> std::ffi::OsString {
        self.socket_path.clone().into_os_string()
    }

    /// Start a service on a socket of this test's own.
    pub(crate) fn start(label: &str) -> Self {
        let socket_directory = Self::a_directory_short_enough_for_a_unix_socket(label);
        let _ = std::fs::remove_dir_all(&socket_directory);
        create_directory_and_its_missing_parents_at_mode(
            &socket_directory,
            OWNER_ONLY_DIRECTORY_MODE,
        )
        .expect("a directory for the test socket");
        let socket_path = socket_directory.join("s.sock");

        let state = SurfaceShareState::new();
        let check_out_leases = Arc::clone(state.check_out_leases());
        let mut service = UnixSocketSurfaceService::new(state, socket_path.clone());
        service.start().expect("the surface-share service starts");
        std::thread::sleep(std::time::Duration::from_millis(50));

        Self {
            _service: service,
            socket_path,
            check_out_leases,
            socket_directory,
            held_publisher_connections: parking_lot::Mutex::new(Vec::new()),
        }
    }

    /// A directory whose socket path fits in `sun_path`.
    ///
    /// A unix socket address is 108 bytes including the terminator, and it is
    /// the *path* that has to fit, not the filename — so a build box with a
    /// long `TMPDIR` (a CI workspace, a sandbox) makes `bind` fail for a reason
    /// that looks nothing like the cause. `/tmp` is the fallback because this
    /// module is Linux-only and every Linux box has one. Each service of the
    /// process gets a directory of its own, so two tests under one label never
    /// remove each other's socket.
    fn a_directory_short_enough_for_a_unix_socket(label: &str) -> PathBuf {
        const SUN_PATH_CAPACITY: usize = 108;
        static SERVICES_STARTED_IN_THIS_PROCESS: AtomicU64 = AtomicU64::new(0);
        let leaf = format!(
            "sl-ss-{}-{}-{}",
            label,
            std::process::id(),
            SERVICES_STARTED_IN_THIS_PROCESS.fetch_add(1, Ordering::Relaxed)
        );
        for root in [std::env::temp_dir(), PathBuf::from("/tmp")] {
            let candidate = root.join(&leaf);
            if candidate.join("s.sock").as_os_str().len() < SUN_PATH_CAPACITY {
                return candidate;
            }
        }
        panic!("no temporary directory leaves room for a {SUN_PATH_CAPACITY}-byte socket path");
    }

    /// Publish one surface and return the id it lives under.
    pub(crate) fn publish_one_surface(&self) -> String {
        use std::os::unix::io::{FromRawFd as _, IntoRawFd as _};

        let name = std::ffi::CString::new("streamlib-lease-debt-test").unwrap();
        // SAFETY: an ordinary libc call taking a NUL-terminated name; the fd it
        // answers with is adopted immediately below.
        let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
        assert!(raw_fd >= 0, "memfd_create failed");
        // SAFETY: adopting the fd `memfd_create` just returned; nothing else
        // holds it.
        let backing = unsafe { std::fs::File::from_raw_fd(raw_fd) };
        backing.set_len(4096).expect("size the backing memfd");
        let backing_fd = backing.into_raw_fd();

        let publisher =
            streamlib_surface_client::connect_to_surface_share_socket(&self.socket_path)
                .expect("a publisher connection");
        let (response, _no_reply_fds) = streamlib_surface_client::send_request_with_fds(
            &publisher,
            &serde_json::json!({
                "op": "check_in",
                "runtime_id": "lease-debt-test-runtime",
                "width": 32,
                "height": 32,
                "format": "bgra32",
                "resource_type": "pixel_buffer",
            }),
            &[backing_fd],
            0,
        )
        .expect("check_in");
        // SAFETY: the service dup'd this fd over SCM_RIGHTS; this side's copy
        // is ours to close.
        unsafe { libc::close(backing_fd) };
        // Held open deliberately: closing it would take the surface with it.
        self.held_publisher_connections.lock().push(publisher);
        response
            .get("surface_id")
            .and_then(|value| value.as_str())
            .expect("the service minted a surface id")
            .to_string()
    }

    /// Register `slot_id` as a pool-slot surface and publish `frame_generation`
    /// as its current frame — the state a pool producer's acquire leaves
    /// behind, without needing a pool or a GPU.
    pub(crate) fn publish_pool_slot_frame(&self, slot_id: &str, frame_generation: u64) {
        use std::os::unix::io::{FromRawFd as _, IntoRawFd as _};

        if self
            .check_out_leases
            .current_frame_generation(slot_id)
            .expect("the lease table stays readable")
            .is_none()
        {
            let name = std::ffi::CString::new("streamlib-frame-generation-test").unwrap();
            // SAFETY: an ordinary libc call taking a NUL-terminated name; the
            // fd it answers with is adopted immediately below.
            let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
            assert!(raw_fd >= 0, "memfd_create failed");
            // SAFETY: adopting the fd `memfd_create` just returned; nothing
            // else holds it.
            let backing = unsafe { std::fs::File::from_raw_fd(raw_fd) };
            backing.set_len(4096).expect("size the backing memfd");
            let backing_fd = backing.into_raw_fd();

            let publisher =
                streamlib_surface_client::connect_to_surface_share_socket(&self.socket_path)
                    .expect("a publisher connection");
            let (response, _no_reply_fds) = streamlib_surface_client::send_request_with_fds(
                &publisher,
                &serde_json::json!({
                    "op": "register",
                    "surface_id": slot_id,
                    "runtime_id": "frame-generation-test-runtime",
                    "width": 32,
                    "height": 32,
                    "format": "bgra32",
                    "resource_type": "pixel_buffer",
                }),
                &[backing_fd],
                0,
            )
            .expect("register");
            // SAFETY: the service dup'd this fd over SCM_RIGHTS; this side's
            // copy is ours to close.
            unsafe { libc::close(backing_fd) };
            // Held open deliberately: closing it would take the surface with it.
            self.held_publisher_connections.lock().push(publisher);
            assert_eq!(
                response.get("success").and_then(serde_json::Value::as_bool),
                Some(true),
                "the slot registration must succeed: {response:?}"
            );
        }

        self.check_out_leases
            .publish_frame_generation(slot_id, frame_generation)
            .expect("the lease table stays readable");
    }
}

/// A running Mach service, the connection its surfaces were registered over,
/// and the lease table the pool reads to decide whether a slot may be
/// rehanded.
#[cfg(target_os = "macos")]
pub(crate) struct SurfaceShareUnderTest {
    service: streamlib::sdk::engine::apple_surface_share::MachSurfaceShareService,
    check_out_leases: Arc<SurfaceCheckOutLeaseRegistry>,
    /// Held open for the test's lifetime, as a publisher's would be.
    publisher_connection: streamlib_surface_client::SurfaceShareMachServiceConnection,
    published_iosurfaces_by_surface_id: parking_lot::Mutex<
        std::collections::HashMap<
            String,
            objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>,
        >,
    >,
}

/// A texture [`SurfaceShareUnderTest::register_an_iosurface_texture_as`]
/// registered: its surface and the engine's side of its timeline pair.
#[cfg(target_os = "macos")]
pub(crate) struct RegisteredIOSurfaceTextureUnderTest {
    pub(crate) iosurface: objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>,
    #[expect(
        dead_code,
        reason = "held so the producer's edge the helper imports stays a live event"
    )]
    pub(crate) produce_done:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLSharedEvent>>,
    pub(crate) consume_done:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLSharedEvent>>,
}

#[cfg(target_os = "macos")]
impl SurfaceShareUnderTest {
    /// Start a service under a bootstrap name of this test's own.
    pub(crate) fn start(label: &str) -> Self {
        use streamlib::sdk::engine::apple_surface_share::{
            IOSurfaceShareState, MachSurfaceShareService,
        };
        let state = IOSurfaceShareState::new().expect("the share state's watch starts");
        let check_out_leases = Arc::clone(state.check_out_leases());
        let service_name = format!(
            "com.tatolab.streamlib.wheel-surface-share-test.{label}.{}",
            std::process::id()
        );
        let mut service = MachSurfaceShareService::new(state, service_name);
        service.start().expect("the surface-share service starts");
        let publisher_connection =
            streamlib_surface_client::SurfaceShareMachServiceConnection::connect(
                service.service_name(),
                std::time::Duration::from_secs(5),
            )
            .expect("the test process is admitted to its own service");
        Self {
            service,
            check_out_leases,
            publisher_connection,
            published_iosurfaces_by_surface_id: parking_lot::Mutex::new(
                std::collections::HashMap::new(),
            ),
        }
    }

    /// What the parent names the channel by in a helper's environment.
    pub(crate) fn channel_name_for_the_helper(&self) -> std::ffi::OsString {
        self.service.service_name().into()
    }

    /// Register `surface_id` over a fresh 32x32 BGRA IOSurface.
    fn register_an_iosurface_as(&self, surface_id: &str) {
        self.register_a_32x32_iosurface(serde_json::json!({
            "op": "register",
            "surface_id": surface_id,
            "runtime_id": "lease-debt-test-runtime",
            "width": 32,
            "height": 32,
            "format": "bgra32",
            "resource_type": "pixel_buffer",
        }));
    }

    /// Register `surface_id` as a 32x32 `float32` tensor over a fresh
    /// IOSurface.
    pub(crate) fn register_an_iosurface_tensor_as(&self, surface_id: &str) {
        self.register_a_32x32_iosurface(serde_json::json!({
            "op": "register",
            "surface_id": surface_id,
            "runtime_id": "tensor-under-test-runtime",
            "resource_type": "storage_buffer",
            "shape": [32, 32],
            "dtype": "float32",
        }));
    }

    /// Register a fresh IOSurface of 32 rows of 32 four-byte elements as
    /// `registration` names it.
    fn register_a_32x32_iosurface(&self, registration: serde_json::Value) {
        use streamlib::sdk::engine::apple_surface_share::{
            create_iosurface_mach_send_right, create_private_iosurface_with_packed_rows,
        };
        let iosurface = create_private_iosurface_with_packed_rows(
            32,
            32,
            4,
            streamlib::sdk::rhi::PixelFormat::Bgra32,
        )
        .expect("a private IOSurface");
        let iosurface_port = create_iosurface_mach_send_right(&iosurface).expect("a port to it");
        let (response, _no_reply_ports) = self
            .publisher_connection
            .send_request_with_ports(&registration, vec![iosurface_port])
            .expect("register");
        assert_eq!(
            response.get("success").and_then(serde_json::Value::as_bool),
            Some(true),
            "the registration must succeed: {response:?}"
        );
        self.published_iosurfaces_by_surface_id.lock().insert(
            registration["surface_id"]
                .as_str()
                .expect("a registration names its surface")
                .to_string(),
            iosurface,
        );
    }

    /// Register `surface_id` as a `width`x`height` RGBA8 texture over a fresh
    /// IOSurface of GPU-aligned rows, with its timeline pair as two fresh
    /// Metal shared events at zero. Answers the surface and the pair — `None`
    /// where this machine has no Metal device to make the events on.
    pub(crate) fn register_an_iosurface_texture_as(
        &self,
        surface_id: &str,
        width: u32,
        height: u32,
    ) -> Option<RegisteredIOSurfaceTextureUnderTest> {
        use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice as _, MTLSharedEvent as _};
        use streamlib::sdk::engine::apple_surface_share::{
            create_iosurface_mach_send_right, create_private_iosurface_for_a_gpu_image,
        };
        let metal_device = MTLCreateSystemDefaultDevice()?;
        let (produce_done, consume_done) = (
            metal_device.newSharedEvent()?,
            metal_device.newSharedEvent()?,
        );
        let send_right_of =
            |shared_event: &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLSharedEvent>| {
                streamlib_surface_client::mach_send_right_of_metal_shared_event_handle(
                    &shared_event.newSharedEventHandle(),
                )
                .expect("a shared event's send right")
            };
        let iosurface = create_private_iosurface_for_a_gpu_image(
            width,
            height,
            streamlib::sdk::rhi::TextureFormat::Rgba8Unorm,
        )
        .expect("a private IOSurface");
        let (response, _no_reply_ports) = self
            .publisher_connection
            .send_request_with_ports(
                &serde_json::json!({
                    "op": "register",
                    "surface_id": surface_id,
                    "runtime_id": "texture-check-out-test-runtime",
                    "width": width,
                    "height": height,
                    "format": "rgba8_unorm",
                    "resource_type": "texture",
                    // TRANSFER_SRC | TRANSFER_DST | SAMPLED | STORAGE.
                    "vk_image_usage": 0x0F,
                    streamlib_surface_client::SURFACE_SHARE_HAS_PRODUCE_DONE_PORT: true,
                    streamlib_surface_client::SURFACE_SHARE_HAS_CONSUME_DONE_PORT: true,
                }),
                vec![
                    create_iosurface_mach_send_right(&iosurface).expect("a port to it"),
                    send_right_of(&produce_done),
                    send_right_of(&consume_done),
                ],
            )
            .expect("register");
        assert_eq!(
            response.get("success").and_then(serde_json::Value::as_bool),
            Some(true),
            "the registration must succeed: {response:?}"
        );
        Some(RegisteredIOSurfaceTextureUnderTest {
            iosurface,
            produce_done,
            consume_done,
        })
    }

    /// Publish one surface and return the id it lives under.
    pub(crate) fn publish_one_surface(&self) -> String {
        static SURFACES_PUBLISHED_IN_THIS_PROCESS: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let surface_id = format!(
            "surface-under-test-{}",
            SURFACES_PUBLISHED_IN_THIS_PROCESS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        self.register_an_iosurface_as(&surface_id);
        surface_id
    }

    /// Register `slot_id` as a pool-slot surface and publish `frame_generation`
    /// as its current frame — the state a pool producer's acquire leaves
    /// behind, without needing a pool or a GPU.
    pub(crate) fn publish_pool_slot_frame(&self, slot_id: &str, frame_generation: u64) {
        if self
            .check_out_leases
            .current_frame_generation(slot_id)
            .expect("the lease table stays readable")
            .is_none()
        {
            self.register_an_iosurface_as(slot_id);
        }
        self.check_out_leases
            .publish_frame_generation(slot_id, frame_generation)
            .expect("the lease table stays readable");
    }

    /// Unregister the pool slot `slot_id` the way the engine does when it
    /// frees the slot.
    pub(crate) fn unregister_pool_slot(&self, slot_id: &str) {
        let (response, _no_reply_ports) = self
            .publisher_connection
            .send_request_with_ports(
                &serde_json::json!({
                    "op": "unregister",
                    "surface_id": slot_id,
                    "runtime_id": "lease-debt-test-runtime",
                }),
                Vec::new(),
            )
            .expect("unregister");
        assert_eq!(
            response.get("success").and_then(serde_json::Value::as_bool),
            Some(true),
            "the unregistration must succeed: {response:?}"
        );
    }

    /// Admit `pid` — a helper process this test spawned — to the service.
    pub(crate) fn admit_helper_process(
        &self,
        pid: u32,
    ) -> streamlib::sdk::engine::apple_surface_share::SurfaceShareHelperProcessAdmission {
        self.service.rendezvous().admit_helper_process(pid)
    }

    /// The IOSurface registered as `surface_id`, for asking the kernel
    /// whether anything holds it.
    pub(crate) fn iosurface_registered_as(
        &self,
        surface_id: &str,
    ) -> objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef> {
        self.published_iosurfaces_by_surface_id
            .lock()
            .get(surface_id)
            .cloned()
            .expect("a surface this harness registered")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl SurfaceShareUnderTest {
    /// The lease table the service keeps, and the claim tables it hands over.
    pub(crate) fn check_out_leases(&self) -> &Arc<SurfaceCheckOutLeaseRegistry> {
        &self.check_out_leases
    }

    /// Publish `frame_generation` as the current frame of a pool slot the
    /// test registered itself.
    pub(crate) fn publish_frame_generation_over_a_registered_pool_slot(
        &self,
        slot_id: &str,
        frame_generation: u64,
    ) {
        self.check_out_leases
            .publish_frame_generation(slot_id, frame_generation)
            .expect("the lease table stays readable");
    }

    /// How many claims are outstanding on `surface_id` — what the pool asks
    /// before it rehands a slot.
    pub(crate) fn outstanding_claims_on(&self, surface_id: &str) -> u32 {
        self.check_out_leases
            .outstanding_check_out_count(surface_id)
            .expect("the lease table stays readable")
    }

    /// A helper's exchange client on this service, registering foreign
    /// surfaces as `helper:{label}` and importing on the first device the
    /// loader enumerates — for a test whose surfaces no engine device
    /// exported. Its escalate callables are `None`: the paths under test speak
    /// only to the surface-share channel.
    pub(crate) fn exchange_client_labeled(
        &self,
        label: &str,
    ) -> Arc<crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient> {
        self.exchange_client_labeled_importing_on(
            label,
            streamlib_consumer_rhi::vulkan_device_uuid_of_the_first_device_the_loader_enumerates(),
        )
    }

    /// A helper's exchange client on this service importing on
    /// `vulkan_device_uuid_the_runtime_named` — the device that exported the
    /// surfaces the test checks out, as the runtime names it at spawn.
    pub(crate) fn exchange_client_labeled_importing_on(
        &self,
        label: &str,
        vulkan_device_uuid_the_runtime_named: streamlib_consumer_rhi::Result<[u8; 16]>,
    ) -> Arc<crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient> {
        use pyo3::prelude::*;

        Python::initialize();
        let no_parent = Python::attach(|python| python.None());
        self.exchange_client_labeled_importing_on_answered_by(
            label,
            vulkan_device_uuid_the_runtime_named,
            no_parent,
        )
    }

    /// As [`Self::exchange_client_labeled_importing_on`], with
    /// `escalate_request_to_parent` standing in for the parent's escalate
    /// channel — for a path that asks the parent before it checks out.
    pub(crate) fn exchange_client_labeled_importing_on_answered_by(
        &self,
        label: &str,
        vulkan_device_uuid_the_runtime_named: streamlib_consumer_rhi::Result<[u8; 16]>,
        escalate_request_to_parent: pyo3::Py<pyo3::PyAny>,
    ) -> Arc<crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient> {
        use pyo3::prelude::*;

        Python::initialize();
        Python::attach(|python| {
            Arc::new(
                crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient::new(
                    escalate_request_to_parent,
                    python.None(),
                    self.channel_name_for_the_helper(),
                    vulkan_device_uuid_the_runtime_named,
                    format!("helper:{label}"),
                ),
            )
        })
    }
}
