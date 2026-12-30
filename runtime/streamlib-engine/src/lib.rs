// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#![allow(
    clippy::too_many_arguments,
    reason = "some engine APIs take many independent parameters, such as a video encoding config"
)]
#![cfg_attr(
    windows,
    allow(
        dead_code,
        unused_imports,
        reason = "what DMA-BUF frames and the engine's own camera streams use, which have no Windows arm"
    )
)]
#![allow(
    clippy::type_complexity,
    reason = "the engine's nested generic types read clearly where they are used"
)]
#![allow(
    clippy::missing_safety_doc,
    reason = "safety contracts are documented in the implementation comments"
)]
#![allow(
    clippy::wrong_self_convention,
    reason = "to_* methods on Copy types take self by value on purpose"
)]
#![allow(
    clippy::collapsible_match,
    reason = "nested matches read more clearly in some places"
)]
#![allow(
    clippy::manual_clamp,
    reason = "a written-out clamp reads more clearly in some places"
)]
#![allow(
    clippy::should_implement_trait,
    reason = "some method names match a std trait's without implementing it"
)]

// Allow `::streamlib::` paths to work inside this crate (for proc macro generated code)
extern crate self as streamlib;

// Re-export crossbeam_channel for macro-generated code
pub use crossbeam_channel;
pub use schemars;
pub use serde_json;

pub mod core;
pub mod iceoryx2;

/// Unified logging pathway. Wraps the engine-internal
/// [`core::logging`] module so customer code can reach the
/// pathway via `streamlib_engine::logging::*` while the
/// `streamlib_engine::core::logging` module path stays
/// engine-private.
pub mod logging {
    pub use crate::core::logging::{
        ENGINE_DEFAULT_TRACING_FILTER_DIRECTIVES, EngineLogRecordForTheParentProcess,
        EngineLogRecordsDrainedForTheParentProcess, HelperProcessEngineLogRecordRing,
        LoggingTunables, PrettyLogMirrorStandardStream, ProcessLoggingPathwayHold, ProjectLogRoute,
        ProjectLogRouteEntry, ProjectLogRouteEntryEnteredOnThisThread,
        RUNTIME_OWN_LOG_INSTANCE_NAME, StreamlibLoggingConfig, StreamlibLoggingGuard,
        capture_this_helper_processes_engine_log_records,
        carrying_this_threads_project_log_route_entry, hold_the_process_logging_pathway,
        init_for_tests, listen_for_each_project_log_written,
        run_in_the_project_log_route_entry_when_there_is_one,
        the_project_log_route_entry_of_this_thread,
    };
}

pub use streamlib_macros::node;

#[cfg(doctest)]
pub struct NodeAttributeAcceptsNoIdentity;

/// `#[node(...)]` on a struct is refused, showing the node written as one function.
///
/// ```compile_fail
/// use streamlib_engine::node;
///
/// #[node(execution = manual)]
/// pub struct RetiredNode;
/// ```
#[cfg(doctest)]
pub struct NodeAttributeRefusesAStruct;

pub use core::{
    Error,
    GpuContext,
    GraphSnapshot,
    InputPortMarker,
    NODE_REGISTRY,
    NativeTextureHandle,
    NodeSpec,
    OutputPortMarker,
    PooledTextureHandle,
    ProjectClock,
    ProjectClockSpec,
    Result,
    RuntimeContext,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    Texture,
    TextureDescriptor,
    TextureFormat,
    TexturePool,
    TexturePoolDescriptor,
    TextureUsages,
    TimedBlock,
    // Port marker traits and helpers for compile-time safe connections
    input,
    media_clock::MediaClock,
    output,
};

// The one RHI, on every supported platform. MoltenVK is the macOS driver;
// there is no second backend and no per-platform RHI.
pub(crate) mod vulkan;

// Linux platform services
#[cfg(target_os = "linux")]
pub(crate) mod linux;

// Windows platform services
#[cfg(target_os = "windows")]
pub(crate) mod windows;

/// The surface-share service of Linux and Windows. Public for adapter integration tests and
/// tooling that drives it in isolation; production callers go through [`Runner`].
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod linux_and_windows_surface_share;

// Platform services (Apple)
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) mod apple;

/// Per-runtime surface-share service primitives over raw Mach, the macOS
/// peer of `linux_and_windows_surface_share`. Exposed for the service's multi-process
/// tests and tooling that drives it in isolation; production callers go
/// through [`Runner`].
#[cfg(target_os = "macos")]
pub mod apple_surface_share {
    pub use crate::apple::iosurface::{
        RetainedIOSurfaceSharedAcrossThreads, create_iosurface_mach_send_right,
        create_private_iosurface_for_a_gpu_image, create_private_iosurface_with_packed_rows,
    };
    pub use crate::apple::surface_share::{
        CROSS_PROCESS_TIMELINE_WAIT_BOUND, ConsumerReleaseOutcome, CrossProcessTimelinePair,
        CrossProcessTimelinePairsBySurface, HelperSignaledValueWatch, IOSurfaceShareState,
        MachSurfaceShareService, MachSurfaceShareServiceRendezvous,
        SurfaceShareHelperProcessAdmission,
    };
}

/// The ALSA audio arm's own entry point, for the audio tier only.
///
/// The chain's probe takes the first arm that opens and no dial overrides it,
/// so on a machine carrying an audio daemon the tier could never reach this
/// arm through [`core::context::probe_audio_device_backend`] — which is what
/// every production caller uses, and naming this type selects nothing: the
/// runtime still asks the chain. `doc(hidden)` rather than feature-gated so
/// the tier file is typechecked in an ordinary build and its tests report as
/// `ignored` the way every other tier-2 test does.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub mod linux_alsa_audio_device_backend {
    pub use crate::linux::alsa_audio_device_backend::AlsaAudioDeviceBackend;
}

/// The CoreAudio arm's device lookups, the microphone gate's preflight and the
/// application macOS asks on this process's behalf, for the audio tier only: a
/// test pins the devices it measures and names the setting a person must
/// change, and for which application, rather than timing out. `doc(hidden)`
/// for the same reason as the ALSA arm's entry point.
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub mod apple_coreaudio_audio_tier {
    pub use crate::apple::coreaudio_audio_device_backend::{
        CoreAudioStreamDirection, built_in_audio_device_uid, default_audio_device_uid,
    };
    pub use crate::apple::permissions::microphone_access_for_a_capture_hardware_test;
    pub use crate::apple::responsible_gui_application::responsible_gui_application_name;
}

/// The resolved color → V4L2 direction of the engine's V4L2 color map, for
/// the virtual camera's loopback door, which signals a V4L2 output device at
/// `S_FMT` with it.
#[cfg(target_os = "linux")]
pub mod linux_v4l2_color {
    pub use crate::linux::v4l2_color::{V4l2PixFormatColorFields, resolved_color_to_v4l2_color};
}

/// The virtual camera's PipeWire door: a `Video/Source` camera node fed YUY2
/// rows over shared memory, opened by the node that uses it.
#[cfg(target_os = "linux")]
pub mod linux_pipewire_camera {
    pub use crate::linux::pipewire_video_source::{
        PipeWireCameraFramePresentation, PipeWireCameraNode,
    };
}

/// The virtual camera's macOS door: Tato Studio Camera's sink stream, fed YUY2
/// frames, and the request that activates the Camera Extension behind it.
#[cfg(target_os = "macos")]
pub mod apple_coremediaio_camera {
    pub use crate::apple::camera_extension_activation::activate_the_carried_camera_extension;
    pub use crate::apple::coremediaio_virtual_camera::{
        CoreMediaIoCameraFramePresentation, CoreMediaIoCameraRefusal, CoreMediaIoCameraSink,
        TATO_STUDIO_CAMERA_NAME,
    };
}

/// The virtual camera's Windows door: the shared memory Tato Studio Camera's DLL reads in the
/// program that opened the camera, fed YUY2 frames.
#[cfg(target_os = "windows")]
pub mod windows_directshow_camera {
    pub use crate::windows::directshow_virtual_camera::{
        DirectShowCameraRefusal, DirectShowCameraSender,
    };
}

/// Waiting on the main thread while its run loop runs, for a process whose
/// main thread otherwise only polls or sleeps and must still see a camera that
/// appears later.
#[cfg(target_os = "macos")]
pub mod apple_main_run_loop {
    pub use crate::apple::main_run_loop::{
        on_the_main_thread, run_what_the_main_run_loop_holds, wait_running_the_main_run_loop,
    };
}

pub mod host_rhi;

pub use host_rhi::{HostGpuDeviceExt, HostPixelBufferRefExt, HostTextureExt};

pub use host_rhi::HostSurfaceStoreExt;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use apple::permissions::{request_audio_permission, request_camera_permission};

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub mod permissions {

    use crate::core::Result;

    pub fn request_camera_permission() -> Result<bool> {
        tracing::info!("Camera permission granted (no system prompt on this platform)");
        Ok(true)
    }

    pub fn request_audio_permission() -> Result<bool> {
        tracing::info!("Audio permission granted (no system prompt on this platform)");
        Ok(true)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub use permissions::{request_audio_permission, request_camera_permission};

pub use core::Runner;

pub mod platform {
    pub fn name() -> &'static str {
        #[cfg(target_os = "macos")]
        return "macOS";
        #[cfg(target_os = "ios")]
        return "iOS";
        #[cfg(target_os = "linux")]
        return "Linux";
        #[cfg(target_os = "windows")]
        return "Windows";
    }
}

pub mod sdk {
    pub use crate::core::context;
    pub use crate::core::descriptors;
    pub use crate::core::error;
    pub use crate::core::execution;
    pub use crate::core::graph;
    pub use crate::core::graph::graph_snapshot;
    pub use crate::core::json_schema;
    pub use crate::core::media_clock;
    pub use crate::core::pin_value_packing;
    pub use crate::core::prelude;
    pub use crate::core::rhi;
    pub use crate::core::runtime;
    pub use crate::core::texture;
    pub use crate::core::utils;

    pub mod nodes {
        pub use crate::core::nodes::{
            __generated_private, Config, ConfigValidationError, DynGeneratedNode,
            DynamicNodeConstructorFn, EmptyConfig, GRAPH_NODE_TYPE_CATEGORY, GeneratedNode,
            InstalledModuleOfANodeType, NODE_REGISTRY, NodeInstance, NodeInstanceFactory, NodeSpec,
            NodeState, NodeStateComponent, NodeTypePortsDescribedOnTheWire,
            NodeTypesOneProjectResolves, OutOfProcessFarSideLinkDelivery,
            OutOfProcessLinkWireOutcome, OutOfProcessLinkWireReply, OutOfProcessLinkWiringEnvelope,
            VIEW_NODE_ARRAY_OUTPUT_ATTRIBUTE_NAME, the_descriptor_of_a_constant,
            the_node_types_of_the_graph_itself, the_pin_type_a_constant_holds_by_default, traits,
        };

        pub use crate::core::graph::{InputPortMarker, OutputPortMarker, input, output};

        pub use crate::core::nodes::__generated_private::computed;
        pub use streamlib_scope::{Computed, Input};
    }

    pub use crate::crossbeam_channel;
    pub use crate::iceoryx2;
    pub use crate::logging;
    pub use crate::schemars;
    pub use crate::serde_json;

    pub use streamlib_macros::node;

    pub mod permissions {
        pub use crate::{request_audio_permission, request_camera_permission};
    }

    pub use crate::platform;

    /// Engine-bridge surface mirror — same shape the SDK exposes via
    /// [`streamlib::sdk::engine`](../../streamlib-sdk/src/lib.rs).
    pub mod engine {
        pub use crate::HostSurfaceStoreExt;
        pub use crate::host_rhi;
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        pub use crate::linux_and_windows_surface_share;
        pub use crate::{HostGpuDeviceExt, HostPixelBufferRefExt, HostTextureExt};
    }
}
