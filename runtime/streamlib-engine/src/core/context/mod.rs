// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

pub(crate) mod capture_and_playback_devices;
mod clocks;
mod device_frames_on_the_projects_beat;
pub(crate) mod escalate_gate;
pub(crate) mod gpu_context;
pub(crate) mod held_until_queue_submissions_complete;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod helper_signaled_value_watch;
pub(crate) mod isolation;
mod render_submissions_of_one_node;
#[cfg(test)]
mod render_submissions_of_one_node_tests;
mod runtime_context;
mod store_scoped_to_this_node;
pub(crate) mod surfaces_and_their_stores;
pub(crate) mod texture_pools_and_rings;
pub use texture_pools_and_rings::texture_pool;

pub use capture_and_playback_devices::audio_capture_device_listing::{
    AudioCaptureDevice, AudioCaptureDeviceKind, AudioCaptureDeviceListing,
    DEFAULT_OUTPUT_MONITOR_DEVICE_ID, list_audio_capture_devices, moved_to_the_front, name_or_id,
};
pub use capture_and_playback_devices::audio_device_backend::{
    AudioBlockForPlaybackHandOff, AudioBlockRequestedByDevice, AudioCaptureStream,
    AudioDeviceBackend, AudioDeviceStreamRequest, AudioPlaybackStream, AudioSampleFormat,
    AudioStreamFormat, CapturedAudioBlockFromDevice, CapturedAudioBlockHandOff,
    RequestedAudioStreamFormat, SharedAudioDeviceBackend, open_capture_stream_in_requested_format,
    open_playback_stream_in_requested_format, probe_audio_device_backend,
};
pub use capture_and_playback_devices::capture_device_access_prompting::{
    CAPTURE_DEVICE_ACCESS_PROMPTING_ENVIRONMENT_VARIABLE, CaptureDeviceAccessPrompting,
};
pub use capture_and_playback_devices::device_backend_probe_chain::DeviceBackendArmUnavailableReason;
pub use capture_and_playback_devices::device_stream_liveness_report::{
    DeviceStreamFailureReason, DeviceStreamFailureRecorder, DeviceStreamLivenessReport,
    WhyTheDeviceStreamEnded,
};
pub use clocks::audio_clock::{
    AudioClock, AudioClockConfig, AudioTickCallback, AudioTickContext, SharedAudioClock,
    SoftwareAudioClock, platform_audio_clock_for_one_stream,
};
pub use device_frames_on_the_projects_beat::DeviceFramesOnTheProjectsBeat;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use gpu_context::GpuCapabilitiesSnapshot;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use gpu_context::NextBatchCompletionReadUnderTest;
#[cfg(target_os = "linux")]
pub(crate) use gpu_context::StagingCopyAnswered;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use gpu_context::StorageBufferAllocationFlavor;
pub(crate) use gpu_context::pass_declaration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use gpu_context::{
    A_BATCH_ONLY_READING_A_SHARED_STORAGE_BUFFER_RETURNS_AT_ITS_SUBMIT,
    AnswersOnceItsValuesAreReserved, PassListCompletionRead, PassListGpuTimes, PassListHandedOff,
    PassListInFlight, PassListSubmittedWithOthers, PassListToBeSubmitted,
};
pub(crate) use gpu_context::{
    AFramePastTheBudget, GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT, GraphicsFrameAdmission,
    GraphicsFrameReservation, GraphicsFramesInFlightOfOneNode, TellTheNodeItFailed,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use gpu_context::{
    BatchedComputeKernelDispatch, BatchedComputeKernelDispatchBinding, PassListTimes,
    RayTracingKernelHeldForOneTrace, SurfaceBoundKernelBindingResource,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use gpu_context::{
    BoundKernel, BoundResource, CompletionsOfAWrite, LoweredPassNamed,
    PassListBoundForOneSubmission, SurfaceHeldByTheEngine,
};
pub use gpu_context::{
    GpuContext, GpuContextFullAccess, GpuContextLimitedAccess, OutputTextureRegisteredUntilDropped,
};
#[cfg(target_os = "linux")]
pub use gpu_context::{StagedPixelExtent, SurfaceExportStaging, SurfaceExportStagingResidency};
// The watch's one public path is `apple_surface_share`; a Linux test build
// has no such path, so the watch is reached here only there.
#[cfg(all(test, not(target_os = "macos")))]
pub use helper_signaled_value_watch::{
    CROSS_PROCESS_TIMELINE_WAIT_BOUND, HelperSignaledValueWatch,
};
pub(crate) use isolation::FullAccessGrant;
pub use isolation::IsolationTier;
pub(crate) use render_submissions_of_one_node::RenderSubmissionsOfOneNode;
pub(crate) use runtime_context::{
    LoadedProjectARuntimeContextBelongsTo, StoreOfOneNodeOpenedOnFirstUse,
};
pub use runtime_context::{RuntimeContext, RuntimeContextFullAccess, RuntimeContextLimitedAccess};
pub(crate) use store_scoped_to_this_node::{
    LIVE_INPUT_VALUES_TABLE, forget_the_value_the_node_keeps_under, key_of_the_node,
    the_node_a_key_leads_with, the_value_the_node_keeps_under,
};
pub use store_scoped_to_this_node::{ProjectStoresOpenInThisRuntime, StoreScopedToThisNode};
pub use texture_pools_and_rings::node_output_pixel_buffer_pool_of_one_native_node::{
    NativeNodeOutputPixelBufferFrame, NodeOutputPixelBufferPoolOfOneNativeNode,
};
pub use texture_pools_and_rings::one_off_acquisitions_counted_for_one_native_node::OneOffAcquisitionCountedForItsNode;
pub(crate) use texture_pools_and_rings::one_off_acquisitions_counted_for_one_native_node::{
    OneOffAcquisitionsCountedForOneNativeNode, acquire_a_one_off_counted_against_its_node,
};
pub(crate) use texture_pools_and_rings::one_off_acquisitions_held_for_one_node::{
    HeldForAPassList, HeldForThePassListsAs, OneOffAcquisitionShape,
    OneOffAcquisitionsHeldForOneNode, OneOffRegistration, ReplacedByOneTick,
};
// Exported rather than crate-private so a test about deviceless pacing can open
// the arm it means. The chain's probe takes the first arm that opens, so a test
// that went through it would exercise whatever audio server the machine running
// it happens to have.
pub use capture_and_playback_devices::silent_null_audio_device_backend::SilentNullAudioDeviceBackend;
pub(crate) use capture_and_playback_devices::video_device_backend::refusal_for_a_named_camera_that_is_not_attached;
pub use capture_and_playback_devices::video_device_backend::{
    CapturedVideoFrameFromDevice, CapturedVideoFrameHandOff, SharedVideoDeviceBackend,
    VideoCaptureDevice, VideoCaptureStream, VideoCaptureStreamFormat, VideoDeviceBackend,
    VideoDeviceStreamRequest, probe_video_device_backend,
};
pub use clocks::project_beat_driven_by_its_source::{
    BeatSourceNameCast, BeatTickPublishedAfter, DeviceFrameAnchor,
    DeviceFrameCapturesOfABeatSource, DeviceFrameOfABeatSource, DeviceFrameTick, DrivenBy,
    FramesOfABeatSource, PERIODS_A_SILENT_BEAT_SOURCE_IS_WAITED_FOR, ProjectBeatAsItIsDriven,
    ProjectBeatEpoch, WhoseFramesTheAnchorCounts, the_tick_a_device_frame_is_written_on,
};
#[cfg(test)]
pub(crate) use clocks::project_clock::HowACollectionCompiles;
#[cfg(test)]
pub(crate) use clocks::project_clock::assert_project_time_never_steps_back_while;
pub(crate) use clocks::project_clock::project_time_now_ns_on;
pub use clocks::project_clock::{
    AnchoredProjectBeat, DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS, ProjectBeat, ProjectBeatAnchor,
    ProjectBeatSource, ProjectBeatTick, ProjectClock, ProjectClockReading, ProjectClockSpec,
    beat_of_a_published_clock, machine_time_ns_a_published_clock_reaches,
    pace_time_ns_on_a_published_clock, project_clock_reading_of_a_published_clock,
    project_time_ns_at_a_pace_time_on_a_published_clock, project_time_ns_on_a_published_clock,
    refuse_a_project_clock_this_runtime_cannot_run, step_open_to_depth_on_a_published_clock,
    ticks_passed_over_between,
};
pub use clocks::project_clock::{
    DeviceFrameReport, DeviceFrameWritesHeldOff, PresentationReported,
};
pub(crate) use clocks::project_clock::{
    FrameProgramTickAtTheCompilePoint, FrameProgramTickTurnToSubmit, FrameProgramWorkerNumber,
    NodesOnTheBeatAndTheirLinks, RenderSubmission, TickOfTheBeatAtOneDepth, WhenATickIsAnswered,
    WhetherATickOfTheBeatRuns, machine_monotonic_now_ns,
};
pub(crate) use clocks::video_capture_instant_resolver::{
    DeviceReportedCaptureStamp, VideoCaptureInstantResolver,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use streamlib_ipc_types::GpuPoolClaimTableSharedRows;
pub use streamlib_ipc_types::{
    GpuPoolClaimTableRow, GpuPoolClaimantColumn, GpuPoolFrameRecycled,
    GpuPoolSlotFrameDescriptorBody, GpuPoolSlotRehandTest,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use surfaces_and_their_stores::rgba_or_bgra_image_frame_to_pooled_rgba_conversion_stage::RgbaOrBgraImageFrameToPooledRgbaConversionStage;
pub use surfaces_and_their_stores::surface_check_out_lease_registry::{
    SurfaceCheckOutLeaseHandOff, SurfaceCheckOutLeaseHolderId, SurfaceCheckOutLeaseRegistry,
};
#[cfg(test)]
pub(crate) use surfaces_and_their_stores::surface_claimed_against_producer_reuse::ClaimsOfOneFrame;
pub(crate) use surfaces_and_their_stores::surface_claimed_against_producer_reuse::FrameOfAGpuPoolSlotNotRead;
pub use surfaces_and_their_stores::surface_claimed_against_producer_reuse::SurfaceClaimedAgainstProducerReuse;
pub(crate) use surfaces_and_their_stores::surface_share_wire_verbs::SurfaceShareRegistrationsByRuntime;
pub use surfaces_and_their_stores::surface_store::SurfaceStore;
pub(crate) use texture_pools_and_rings::gpu_pool_claim_table::gpu_pool_claim_table_row_for_a_shared_slot;
pub use texture_pools_and_rings::gpu_pool_claim_table::{
    GpuPoolClaimTable, GpuPoolClaimTableRowLease, GpuPoolClaimTables, GpuPoolClaimTablesOfOnePool,
    GpuPoolClaimantProcessId,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use texture_pools_and_rings::texture_access_left::TextureAccessLeft;
pub use texture_pools_and_rings::texture_pool::{
    PoolSlotId, PooledTextureHandle, TextureCrossProcessImportability, TexturePool,
    TexturePoolDescriptor, TexturePoolKey, TexturePoolStats,
};
pub use texture_pools_and_rings::texture_registration::TextureRegistration;
pub use texture_pools_and_rings::texture_ring::{
    TEXTURE_RING_SLOT_SURFACE_ID_MAX_BYTES, TextureRing, TextureRingInner, TextureRingSlot,
};
