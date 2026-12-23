// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Consumer-side StreamLib RHI carve-out.
//!
//! Surface adapters and polyglot cdylibs depend on **this** crate
//! instead of the full `streamlib` so the `FullAccess` capability
//! boundary is enforced by the type system rather than by convention:
//! a cdylib whose dep graph excludes `streamlib` cannot reach
//! `HostVulkanDevice::new`, the host's VMA pools, the modifier probe,
//! or any other privileged primitive.
//!
//! What lives here:
//!
//! - [`ConsumerVulkanDevice`] — own `VkInstance` + `VkDevice` for the
//!   subprocess; only the carve-out methods listed in
//!   the subprocess RHI parity rule (DMA-BUF AND OPAQUE_FD
//!   FD import + bind + map on Linux, an IOSurface's pages imported as
//!   host memory on macOS, single-shot layout transitions, sync
//!   wait/signal on imported timeline semaphores). DMA-BUF imports back
//!   memory that EGL / V4L2 / multi-plane Vulkan importers consume;
//!   OPAQUE_FD imports back memory that Vulkan-aware importers (CUDA via
//!   UUID-matched device, peer VkInstance) consume.
//! - [`ConsumerVulkanTexture`], [`ConsumerVulkanBuffer`],
//!   [`ConsumerVulkanTimelineSemaphore`] — import-only resource
//!   wrappers paired with the consumer device.
//! - [`VulkanRhiDevice`], [`DevicePrivilege`], [`VulkanTextureLike`],
//!   [`VulkanTimelineSemaphoreLike`], [`ConsumerMarker`] — the trait
//!   machinery surface adapters (`streamlib-adapter-vulkan` etc.) use
//!   to abstract over device flavor.
//! - [`TextureFormat`], [`TextureUsages`], [`PixelFormat`] — RHI format
//!   primitives shared with the host side. `streamlib::sdk::rhi` and
//!   `streamlib::sdk::rhi::pixel_format` re-export these so existing
//!   call sites compile unchanged.
//! - [`ConsumerRhiError`] — thin error taxonomy for the carve-out.
//!   `streamlib::sdk::error::Error` provides a `From` impl, so the
//!   host side can wrap consumer errors with `?`.
//!
//! - [`OwnedVulkanVideoCodecDevice`] — the owned-device tier: a
//!   consumer device a codec module creates on the runtime's GPU with a
//!   Vulkan Video encode or decode queue and an allocator of its own.
//!   Frames still cross by import; the codec's own sessions, reference
//!   pictures and bitstream buffers are allocated on it by
//!   `streamlib-vulkan-video`.
//! - [`ConsumerVulkanDeviceForExternalRenderer`] — the owned-device tier
//!   for an embedded renderer: the one place raw Vulkan handles leave the
//!   RHI, for a third-party renderer's own code to draw into node output
//!   textures imported as render targets.
//!
//! What does NOT live here: anything that calls `vkAllocateMemory`
//! without an `VkImportMemoryFdInfoKHR` outside the owned-device tier,
//! anything that builds a `VkPipeline`, and the host's own transfer /
//! encode / decode / compute queues. Those stay in
//! `streamlib::vulkan::rhi` and are reachable only behind the host-side
//! `GpuContextFullAccess` capability.

#![cfg_attr(docsrs, feature(doc_auto_cfg))]

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod compute_queue_family_beside_graphics;
mod error;
mod formats;
pub mod h273_color_vui;
mod pixel_format;
#[cfg(test)]
mod pixel_format_p010_tests;
pub mod runtime_unit_layout;
mod runtime_vulkan_device_named_at_spawn;

// Compiled wherever `ConsumerVulkanDevice` is, because it is
// `ConsumerMarker::Buffer` and the privilege ladder does not resolve without
// it. Only its imports are Linux — see the constructors.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod consumer_vulkan_buffer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod consumer_vulkan_device;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod consumer_vulkan_device_for_external_renderer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod consumer_vulkan_sync;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod consumer_vulkan_texture;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod device_capability;
#[cfg(target_os = "macos")]
mod iosurface_backed_image;
#[cfg(target_os = "linux")]
mod owned_vulkan_video_codec_device;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod slang_compiler_library;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vulkan_extension_names;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vulkan_image_usage;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vulkan_instance_api_version;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vulkan_layout;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vulkan_loader_library;
mod waiting_for_a_producers_write;

pub use error::{ConsumerRhiError, Result};
pub use formats::{TextureFormat, TextureUsages};
pub use h273_color_vui::{H273_UNSPECIFIED, H273ColorVui};
pub use pixel_format::PixelFormat;
pub use runtime_vulkan_device_named_at_spawn::{
    RUNTIME_VULKAN_DEVICE_UUID_ENVIRONMENT_VARIABLE, lowercase_hex_of_vulkan_device_uuid,
    name_the_runtime_vulkan_device_to_a_spawned_process, runtime_vulkan_device_uuid_named_at_spawn,
    vulkan_device_uuid_from_hex,
};
pub use waiting_for_a_producers_write::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use waiting_for_a_producers_write::wait_for_the_producers_write_at_most;

/// This crate's package version, captured at compile time. Folded into
/// the engine's build fingerprint so a host and plugin that disagree on
/// the consumer-side carve-out (the `Consumer*` texture / buffer /
/// device / timeline types every subprocess-wired adapter imports
/// through) are refused at load rather than skewing silently.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use compute_queue_family_beside_graphics::{
    compute_queue_family_beside_graphics, queue_families_sharing_an_image,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use consumer_vulkan_buffer::ConsumerVulkanBuffer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use consumer_vulkan_device::{
    ConsumerVulkanDevice, ConsumerVulkanVideoCodecQueue, VulkanVideoCodecDirection,
    vulkan_device_uuid_of_the_first_device_the_loader_enumerates,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use consumer_vulkan_device_for_external_renderer::{
    ConsumerVulkanDeviceForExternalRenderer, ExternalRendererEnabledVulkanFeatures,
    ExternalRendererFrame, ExternalRendererFrameRawVulkanHandles, ExternalRendererRawVulkanHandles,
    ExternalRendererRenderTarget,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use consumer_vulkan_sync::ConsumerVulkanTimelineSemaphore;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use consumer_vulkan_texture::{
    ConsumerVulkanTexture, texture_aspect_to_vk, texture_format_to_vk,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use device_capability::{
    ConsumerMarker, DevicePrivilege, VulkanRhiBuffer, VulkanRhiDevice, VulkanTextureLike,
    VulkanTimelineSemaphoreLike, terminal_layout_for_shader_read_access_of_image_usage,
};
#[cfg(target_os = "macos")]
pub use iosurface_backed_image::{
    create_image_over_iosurface, device_local_memory_type_that_is_not_host_visible,
    refusal_of_an_iosurface_for_an_image_of_format,
};
#[cfg(target_os = "linux")]
pub use owned_vulkan_video_codec_device::OwnedVulkanVideoCodecDevice;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use slang_compiler_library::slang_compiler_library_candidate_paths;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use vulkan_extension_names::vulkan_extension_names_borrowed_from_properties;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use vulkan_image_usage::VulkanImageUsage;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use vulkan_instance_api_version::REQUESTED_VULKAN_INSTANCE_API_VERSION;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use vulkan_layout::{SampledImageReadLayout, VulkanLayout};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use vulkan_loader_library::{
    VulkanLoaderLibraryNotFound, open_the_first_vulkan_loader_library_that_opens,
};

/// Sealing supertrait module for [`DevicePrivilege`]. Re-exported so
/// `streamlib::vulkan::rhi::HostMarker` can `impl Sealed for HostMarker`
/// from the streamlib crate. See [`device_capability::private`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[doc(hidden)]
pub use device_capability::private;

/// Compile-time capability checks for the consumer-rhi boundary.
///
/// These doctests are a *narrow* layer of the boundary story:
/// they assert that **`streamlib-consumer-rhi` itself does not
/// depend on `streamlib`** — the doctest compilation context
/// inherits only this crate's `[dependencies]` and
/// `[dev-dependencies]`, so any `use streamlib::*` fails to
/// resolve. If a future change ever pulls `streamlib` into this
/// crate's deps, these `compile_fail` tests start compiling and
/// the suite fails, catching the regression.
///
/// What these doctests do **NOT** prove on their own: that the
/// polyglot cdylibs (which depend on this crate *plus*
/// `streamlib-adapter-vulkan`, `streamlib-adapter-opengl`,
/// `streamlib-surface-adapter`, etc.) can't reach `streamlib` through
/// a different path. That stronger property is asserted by:
///
/// - `cargo tree -p streamlib-{python,deno}-native | grep -c "^streamlib v"`
///   returning 0.
/// - The polyglot adapter crates (`streamlib-adapter-vulkan`,
///   `streamlib-adapter-opengl`) holding `streamlib` in
///   `[dev-dependencies]` only, with the subprocess helper bin built
///   through the `streamlib-consumer-rhi` carve-out so it needs no
///   `streamlib` runtime dep at all.
///
/// Together those two checks plus the doctests below give the full
/// boundary; this module is one piece of three.
///
/// ```compile_fail
/// // HostVulkanDevice is host-only. From this crate's dep graph the
/// // `streamlib` crate is not present and the import does not
/// // resolve.
/// use streamlib::vulkan::rhi::HostVulkanDevice;
/// fn _force(_: HostVulkanDevice) {}
/// ```
///
/// ```compile_fail
/// // GpuContextFullAccess is the privileged capability typestate.
/// use streamlib::sdk::context::GpuContextFullAccess;
/// fn _force(_: &GpuContextFullAccess) {}
/// ```
///
/// ```compile_fail
/// // The host's allocator-backed texture is host-only.
/// use streamlib::vulkan::rhi::HostVulkanTexture;
/// fn _force(_: HostVulkanTexture) {}
/// ```
///
/// ```compile_fail
/// // The transitional `streamlib::adapter_support` re-export this
/// // crate replaces was deleted alongside the crate landing.
/// use streamlib::adapter_support::HostVulkanDevice;
/// fn _force(_: HostVulkanDevice) {}
/// ```
///
/// The seal on [`DevicePrivilege`] keeps external crates from
/// **accidentally** inventing their own privilege flavors. `Sealed`
/// lives in [`private`] (`pub` so streamlib can implement it on
/// `HostMarker` across the crate boundary, but `#[doc(hidden)]` so
/// rustdoc doesn't surface it). The default failure mode for an
/// outside crate is an unsatisfied trait bound:
///
/// ```compile_fail
/// // External marker doesn't implement Sealed → can't impl
/// // DevicePrivilege on it.
/// use streamlib_consumer_rhi::{
///     ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore, DevicePrivilege,
/// };
///
/// pub struct OutsideMarker;
///
/// impl DevicePrivilege for OutsideMarker {
///     type TimelineSemaphore = ConsumerVulkanTimelineSemaphore;
///     type Texture = ConsumerVulkanTexture;
/// }
/// ```
///
/// This is the standard cross-crate seal trade-off (serde / std use
/// the same pattern): the seal is **convention with friction** —
/// `private` is reachable, named with an `__`-style hint that it's
/// not part of the API, and a determined external crate can still
/// write `impl streamlib_consumer_rhi::private::Sealed for MyMarker`
/// before implementing `DevicePrivilege`. The hard guarantee is
/// against accidental implementation; the looser guarantee is that
/// any deliberate breach is visible at the call site.
///
/// Positive control: the consumer-side path compiles fine. Only
/// type-checked — no Vulkan loader call at test time.
///
/// ```
/// use streamlib_consumer_rhi::{
///     ConsumerMarker, ConsumerVulkanDevice, DevicePrivilege, VulkanRhiDevice,
/// };
///
/// fn _accepts_consumer<D: VulkanRhiDevice<Privilege = ConsumerMarker>>(_: &D) {}
///
/// #[cfg(target_os = "linux")]
/// type _ConsumerTexture = <ConsumerMarker as DevicePrivilege>::Texture;
///
/// // Constructor is reachable but not called — avoids hitting the
/// // Vulkan loader on doc-test runs.
/// fn _ctor_signature()
///     -> fn([u8; 16]) -> Result<ConsumerVulkanDevice, streamlib_consumer_rhi::ConsumerRhiError>
/// {
///     ConsumerVulkanDevice::new_on_the_device_the_runtime_named
/// }
/// ```
#[doc(hidden)]
pub mod __capability_doctests {}
