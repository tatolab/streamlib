// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::TextureAccessLeft;
use crate::core::context::{
    OneOffAcquisitionCountedForItsNode, OneOffAcquisitionShape,
    OneOffAcquisitionsCountedForOneNativeNode, TextureRegistration,
    acquire_a_one_off_counted_against_its_node,
};
use crate::core::media_clock::MediaClock;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::rhi::KernelShaderStageMask;
use crate::core::rhi::{
    CommandBuffer, GpuDevice, PixelBuffer, PixelFormat, PublishedPixelBufferFrameId, RhiBlitter,
    RhiColorConverter, RhiCommandQueue, Texture, TextureDescriptor, TextureFormat, TextureUsages,
    pool_slot_key_of_surface_id,
};
use crate::core::{Error, Result};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::host_rhi::HostTextureExt;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use streamlib_consumer_rhi::VulkanLayout;

/// No-op blitter for platforms without a native blitter.
struct NoOpBlitter;

impl RhiBlitter for NoOpBlitter {
    fn blit_copy(&self, _src: &PixelBuffer, _dest: &PixelBuffer) -> Result<()> {
        Err(Error::NotSupported(
            "Blitter not supported on this platform".into(),
        ))
    }

    fn clear_cache(&self) {}
}

use super::surfaces_and_their_stores::surface_store::SurfaceStore;
use super::texture_pools_and_rings::lease_aware_pool_slot_ring::LeaseAwarePoolMintedFrameGenerations;
use super::texture_pools_and_rings::shared_pool_entry_freeing::LONGEST_A_STOPPING_PROJECT_WAITS_FOR_THE_CHECK_OUT_LEASES_ON_ITS_POOL_ENTRIES;
use super::texture_pools_and_rings::slots_outliving_their_producers::SlotsOutlivingTheirProducers;
use super::texture_pools_and_rings::texture_pool::{
    PooledTextureHandle, TexturePool, TexturePoolDescriptor,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::texture_pools_and_rings::transient_textures_of_one_project::TransientTexturesOfOneProject;

#[cfg(all(test, target_os = "linux"))]
mod a_pass_list_waits_for_the_list_before_it_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod batch_descriptor_sets;
#[cfg(all(test, target_os = "linux"))]
mod batch_descriptor_sets_tests;
mod compute_dispatch_batches;
mod counters_and_diagnostics;
#[cfg(target_os = "linux")]
mod dma_buf_opaque_fd_and_host_mapping_acquisition;
mod full_access;
#[cfg(target_os = "linux")]
mod full_access_dma_buf_and_opaque_fd_acquisition;
#[cfg(target_os = "macos")]
mod full_access_iosurface_acquisition;
mod graphics_frames_in_flight_budget;
#[cfg(target_os = "macos")]
mod iosurface_acquisition;
#[cfg(target_os = "macos")]
mod iosurface_check_in_and_out;
mod kernels;
mod limited_access;
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod one_pass_over_a_surface_test_fixture;
pub(crate) mod pass_declaration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_list_planned;
mod pass_list_submission;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_lists_in_flight;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_lists_on_the_compute_queue;
#[cfg(all(test, target_os = "linux"))]
mod pass_lists_on_the_compute_queue_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_lists_submitted_together;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_lowering;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_recording;
mod pixel_buffer_pool_manager;
mod pixel_buffer_pool_slot;
mod pixel_buffers;
mod ray_tracing;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod released_kernels_and_structures;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod render_graph_compile;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod render_graph_of_the_lowered_passes;
mod resource_acquisition;
#[cfg(not(target_os = "macos"))]
mod surface_check_in_and_out_refused_off_macos;
#[cfg(target_os = "linux")]
mod surface_export_staging;
mod surface_store_check_in_and_out;
#[cfg(all(test, target_os = "linux"))]
mod texture_acquired_back_by_two_resolvers_tests;
mod texture_registration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod textures_acquired_back_in_flight;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod values_reserved_by_a_pass_list;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod whether_a_batch_completed;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod writes_outside_a_pass_list;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use compute_dispatch_batches::{
    BatchedComputeKernelDispatch, BatchedComputeKernelDispatchBinding,
    SurfaceBoundKernelBindingResource,
};
pub use full_access::GpuContextFullAccess;
pub(crate) use graphics_frames_in_flight_budget::{
    AFramePastTheBudget, GraphicsFrameAdmission, GraphicsFrameReservation,
    GraphicsFramesInFlightBudgetOfOneProject, GraphicsFramesInFlightOfOneNode,
    MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT, TellTheNodeItFailed,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use kernels::RayTracingKernelHeldForOneTrace;
pub use limited_access::GpuContextLimitedAccess;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use pass_list_submission::PassListTimes;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use pass_lists_in_flight::{
    PassListCompletionRead, PassListGpuTimes, PassListHandedOff, PassListInFlight,
};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use pass_lists_submitted_together::PassListPrepared;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use pass_lists_submitted_together::PassListSubmittedWithOthers;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use pass_lowering::{
    BoundKernel, BoundResource, LoweredPassNamed, PassListBoundForOneSubmission,
    SurfaceHeldByTheEngine,
};
pub(super) use pixel_buffer_pool_manager::PixelBufferPoolManager;
pub(super) use pixel_buffer_pool_slot::{
    PixelBufferPoolKey, PixelBufferPoolSlot, gpu_pool_slot_frame_of_the_pixel_buffer_slot,
    published_pixel_buffer_frame_id,
};
#[cfg(target_os = "linux")]
pub(crate) use surface_export_staging::StagingCopyAnswered;
#[cfg(target_os = "linux")]
pub use surface_export_staging::{
    StagedPixelExtent, SurfaceExportStaging, SurfaceExportStagingResidency,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use values_reserved_by_a_pass_list::{
    AnswersOnceItsValuesAreReserved, PassListToBeSubmitted,
};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use whether_a_batch_completed::NextBatchCompletionReadUnderTest;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use writes_outside_a_pass_list::CompletionsOfAWrite;

/// Read-once GPU capability snapshot returned by
/// [`GpuContext::gpu_capabilities`] /
/// [`GpuContextFullAccess::gpu_capabilities`].
///
/// Plain owned data, populated directly from the host-side getters.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone)]
pub struct GpuCapabilitiesSnapshot {
    /// UTF-8 device name (vendor + model).
    pub device_name: String,
    /// Whether the GPU exposes `VK_KHR_external_memory` +
    /// `VK_KHR_external_memory_fd`.
    pub supports_external_memory: bool,
    /// Whether the device is a CPU-type software rasterizer.
    pub device_is_software: bool,
    /// Whether frames can cross as DMA-BUF; never on a software device.
    pub supports_dma_buf_export: bool,
    /// Whether a timeline semaphore can be exported as an OPAQUE_FD.
    pub supports_semaphore_export: bool,
    /// Whether cross-device DMA-BUF probe is supported (false on
    /// NVIDIA Linux per the engine capability guard).
    pub supports_cross_device_dma_buf_probe: bool,
    /// Whether the GPU exposes `VK_KHR_ray_tracing_pipeline`.
    pub supports_ray_tracing_pipeline: bool,
}

/// Which allocation a storage buffer takes, derived from where it goes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageBufferAllocationFlavor {
    /// HOST_VISIBLE and mapped: the Rust caller that acquired it keeps it.
    CallerHeldHostVisible,
    /// It crosses to a helper process and from there to the floor's array
    /// library: DEVICE_LOCAL OPAQUE_FD on Linux, which CUDA imports and
    /// DMA-BUF it cannot; a byte-shaped private IOSurface on macOS, which a
    /// helper imports and hands torch-MPS or MLX as its `MTLBuffer`.
    CrossesToAHelperProcess,
}

/// The refusal of a surface-share call made through a GPU context no surface
/// store is connected to.
const NO_SURFACE_STORE_IS_CONNECTED_TO_THIS_GPU_CONTEXT: &str = "no surface store is connected to this GPU context: a project's view of the engine's GPU \
     context holds one from the project's start until its stop, so start the project first";

/// The timeline, and the value on it, that a batch a test holds back waits on before the GPU
/// runs it.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) struct BatchHeldBackUntil {
    pub(super) timeline: Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
    pub(super) value: u64,
}

/// The write outside a pass list a test holds the thread of: how many are submitted ahead of it,
/// where the thread says it is held, and where it is told to go on.
#[cfg(all(test, target_os = "linux"))]
struct WriteWhoseThreadIsHeld {
    submissions_ahead: usize,
    held: std::sync::mpsc::Sender<()>,
    told_to_go_on: std::sync::mpsc::Receiver<()>,
}

/// One buffer of the parent-wide map, and the tensor layout of a tensor
/// storage buffer registered with one.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct BufferInTheParentWideMap {
    buffer: crate::core::rhi::Buffer,
    tensor_layout: Option<crate::core::rhi::TensorStorageBufferLayout>,
}

#[derive(Clone)]
pub struct GpuContext {
    device: Arc<GpuDevice>,
    texture_pool: TexturePool,
    pixel_buffer_pool_manager: Arc<PixelBufferPoolManager>,
    lease_aware_pool_minted_frame_generations: Arc<LeaseAwarePoolMintedFrameGenerations>,
    /// Surface store for cross-process GPU surface sharing. Each loaded
    /// project's view holds a slot of its own, set as the project starts and
    /// cleared as it stops; the engine's own context holds the engine's.
    surface_store: Arc<Mutex<Option<SurfaceStore>>>,
    /// The engine's own surface store, owned by the runtime id for the
    /// engine's life and shared by every view: the pixel-buffer pools and the
    /// export stagings — engine-wide state every project reads — register
    /// through it, so a project's stop never takes their registrations.
    engines_own_surface_store: Arc<std::sync::OnceLock<SurfaceStore>>,
    /// Where kernels this view builds keep their on-disk pipeline caches: the
    /// project's own. `None` on the engine's own context.
    pipeline_cache_directory_of_its_project: Option<Arc<std::path::Path>>,
    /// The loaded project this view serves, which every shared pool entry it
    /// acquires is attributed to. `None` on the engine's own context.
    loaded_project_this_view_serves: Option<crate::core::runtime::LoadedProjectTag>,
    /// The node output pool slots of this view's torn-down helpers that a
    /// reader still held when its helper went, each kept registered until
    /// nothing holds it. Each project's view keeps its own: a slot is released
    /// through its project's surface store.
    slots_outliving_their_producers: Arc<SlotsOutlivingTheirProducers>,
    /// The textures the transients of this view's nodes share. Each project's
    /// view keeps its own.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    transient_textures: Arc<TransientTexturesOfOneProject>,
    /// How many frames with graphics work on the GPU each node of the project
    /// this view serves may have. Each project's view keeps its own; the
    /// engine's own context follows no project clock, so it drops frames past
    /// the budget.
    graphics_frames_in_flight_budget: Arc<GraphicsFramesInFlightBudgetOfOneProject>,
    /// GPU blitter for efficient buffer-to-buffer copies with texture caching.
    blitter: Arc<dyn RhiBlitter>,
    /// Same-process texture cache — maps surface_id to a registration
    /// record carrying the texture plus per-surface lifecycle metadata
    /// (e.g. last-known Vulkan image layout). Mirrors the per-surface
    /// state pattern used by `streamlib-adapter-vulkan::SurfaceState`,
    /// lifted to engine-wide scope so consumers reaching textures via
    /// `resolve_texture_registration_by_surface_id` get the same lifecycle metadata
    /// adapter consumers do.
    texture_cache: Arc<Mutex<HashMap<String, TextureRegistration>>>,
    /// Export stagings keyed by (surface_id, residency) — sibling of
    /// `texture_cache`, but spanning registration replacements: a
    /// rotating producer re-registers per frame, and the staging must
    /// survive that while its blit source is re-resolved per refill.
    /// Nested by residency because one surface can be exported to a GPU
    /// consumer and a CPU consumer at once, as two allocations — and
    /// because eviction takes the surface's whole inner map at once.
    /// Dropped with the context; evicted by `unregister_texture`.
    #[cfg(target_os = "linux")]
    pub(crate) surface_export_stagings: Arc<
        parking_lot::Mutex<
            HashMap<
                String,
                HashMap<super::SurfaceExportStagingResidency, Arc<super::SurfaceExportStaging>>,
            >,
        >,
    >,
    buffer_texture_cache: Arc<Mutex<HashMap<String, Texture>>>,
    /// Buffers a helper process acquired or created, keyed by pool slot — the
    /// parent-wide map a dispatch in any helper binds another helper's tensor
    /// surface from, and a draw pulls its vertices and indices from.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    buffer_registrations: Arc<Mutex<HashMap<String, BufferInTheParentWideMap>>>,
    /// Engine-wide cache of `(src, dst)`-keyed color converters. Per-frame
    /// `ResolvedColorInfo` lives in push constants, so a single cached
    /// converter handles every variation of source color description.
    /// Construction is rare; conversion is hot — RwLock with double-check
    /// on miss matches that read/write skew.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    color_converter_cache: Arc<
        RwLock<HashMap<(PixelFormat, PixelFormat), Arc<crate::core::rhi::RhiColorConverterInner>>>,
    >,
    /// Offscreen compositors keyed by attachment format — the graphics twin of
    /// `color_converter_cache`, and cached for the same reason: building one
    /// compiles two SPIR-V modules and a whole graphics pipeline, which is
    /// not per-call work.
    ///
    /// Each entry is behind its own lock because the draw, not just the
    /// build, is the shared resource: `compose_to_offscreen_texture` stages
    /// one descriptor-ring slot and then submits, so two concurrent draws
    /// through one compositor would overwrite each other's bindings.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    offscreen_compositor_cache: Arc<
        parking_lot::Mutex<
            HashMap<
                TextureFormat,
                Arc<parking_lot::Mutex<crate::vulkan::rhi::VulkanOffscreenCompositor>>,
            >,
        >,
    >,
    escalate_gate: Arc<super::escalate_gate::EscalateGate>,
    /// Compute kernels built for the `register_compute_kernel` escalate op,
    /// keyed so that re-creating an identical kernel is free of compilation.
    /// Compute dispatch is a capability every caller reaches, so this is
    /// always present — there is nothing to install and no absent case.
    ///
    /// Each entry counts the registrations that hold it, and goes once the
    /// last of them is released: a kernel every helper let go of frees its
    /// pipeline, and one another registration still holds lives on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    compute_kernel_cache: Arc<Mutex<HashMap<String, kernels::ComputeKernelHeldByItsRegistrations>>>,
    /// The engine's Slang compiler and the SPIR-V it has already produced.
    ///
    /// Slang text is the kernel source contract, so compilation happens here at
    /// kernel construction rather than in a build step the author has to own.
    /// Sits in front of `compute_kernel_cache`: this one spares the
    /// compilation, that one spares the pipeline.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slang_shader_source_compiler: Arc<crate::core::rhi::SlangShaderSourceCompiler>,
    /// Graphics kernels built for the `register_graphics_kernel` escalate op,
    /// keyed the same way `compute_kernel_cache` is and with the same
    /// lifetime.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    graphics_kernel_cache:
        Arc<Mutex<HashMap<String, Arc<crate::vulkan::rhi::VulkanGraphicsKernel>>>>,
    /// Ray-tracing kernels built for the `register_ray_tracing_kernel`
    /// escalate op, keyed the same way `compute_kernel_cache` is and with the
    /// same lifetime.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    ray_tracing_kernel_cache:
        Arc<Mutex<HashMap<String, Arc<crate::vulkan::rhi::VulkanRayTracingKernel>>>>,
    /// Recorders built for batches of passes and not in use by one.
    ///
    /// A batch takes one for itself and returns it once its submission is
    /// found complete, so a batch never begins its recording behind another
    /// batch's fence, and the pool grows to as many batches as are ever in
    /// flight together.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    idle_pass_list_recorders: Arc<pass_lists_on_the_compute_queue::IdlePassListRecorders>,
    /// The latest queue submission that recorded through each descriptor set
    /// of each graphics and compute kernel, keyed by the kernel and the set's
    /// index.
    ///
    /// One lock for every kernel, so batches mixing raster and compute passes
    /// take each surface's completion values in queue order. A batch holds it
    /// from picking its slots through publishing the layouts its passes land
    /// in, so submissions keep the order of their recordings, and releases it
    /// before it waits on its work. A batch records through a set whose
    /// submission named here has retired, picking another of the kernel's
    /// sets when one still runs, since a set is rewritten for the next pass
    /// through it. The pass lists of a compile reserve their sets under it,
    /// record outside it, and take it again to submit together.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    latest_submission_per_kernel_descriptor_set:
        Arc<batch_descriptor_sets::BatchDescriptorSetsInUse>,
    /// The pool slots whose registered texture a resolver is acquiring back
    /// after a checkout holder released it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    textures_acquired_back_in_flight:
        Arc<textures_acquired_back_in_flight::TexturesAcquiredBackInFlight>,
    /// What each batch of passes reads, held until its submission has
    /// completed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pass_list_holds: Arc<pass_lists_in_flight::PassListHolds>,
    /// Each batch handed off at its submit whose reader went away before
    /// reading its completion, read at each sweep of the holds.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pass_lists_whose_readers_went_away: Arc<pass_lists_in_flight::PassListsWhoseReadersWentAway>,
    /// The timeline value the next batch of graphics draws waits on before the GPU runs it, set
    /// by a test that holds the GPU back to see who reads a batch's pictures before it has drawn
    /// them.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pass_list_held_back_until: Arc<parking_lot::Mutex<Option<BatchHeldBackUntil>>>,
    /// Whether a test refuses noting what the next write outside a pass list writes.
    #[cfg(all(test, target_os = "linux"))]
    the_next_write_outside_a_pass_list_is_refused_its_noting: Arc<std::sync::atomic::AtomicBool>,
    /// The timeline value the next submission writing registered surfaces outside a pass list
    /// waits on before the GPU runs it, set by a test that holds the GPU back to see who reads
    /// the write before it has run.
    #[cfg(all(test, target_os = "linux"))]
    write_outside_a_pass_list_held_back_until: Arc<parking_lot::Mutex<Option<BatchHeldBackUntil>>>,
    /// The submission writing registered surfaces outside a pass list whose thread a test holds
    /// before and after it is made.
    #[cfg(all(test, target_os = "linux"))]
    write_outside_a_pass_list_whose_thread_is_held:
        Arc<parking_lot::Mutex<Option<WriteWhoseThreadIsHeld>>>,
    /// The pass lists running no compute pass this context has submitted, for a test that
    /// watches its own lists reach the queue of a device other tests in its process share.
    #[cfg(all(test, target_os = "linux"))]
    graphics_batches_submitted: Arc<std::sync::atomic::AtomicUsize>,
    /// The times a batch of passes of this context, of draws or dispatches, found a kernel it runs
    /// with no free slot and went to wait for one, for a test that holds a kernel's every slot.
    #[cfg(all(test, target_os = "linux"))]
    batches_waiting_for_a_free_slot: Arc<std::sync::atomic::AtomicUsize>,
    /// The render graphs this context compiled, and the compiles it reused.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    render_graph_compiles_counted: Arc<pass_list_planned::RenderGraphCompilesCounted>,
    /// The pass lists of a compile recorded again at their submit, having
    /// found an image in a layout it was no longer in.
    #[cfg(all(test, target_os = "linux"))]
    pass_lists_recorded_again: Arc<std::sync::atomic::AtomicUsize>,
    /// Whether the next submission of the pass lists of a compile together is
    /// refused, set by a test of what becomes of each list then.
    #[cfg(all(test, target_os = "linux"))]
    the_next_submission_of_lists_together_is_refused: Arc<std::sync::atomic::AtomicBool>,
    /// Whether the next recording of a pass list of a compile is refused, set
    /// by a test of what becomes of the list then.
    #[cfg(all(test, target_os = "linux"))]
    the_next_recording_of_a_list_of_a_compile_is_refused: Arc<std::sync::atomic::AtomicBool>,
    /// What a test has the next read of whether a batch completed find.
    #[cfg(all(test, target_os = "linux"))]
    the_next_batch_completion_read: Arc<
        parking_lot::Mutex<Option<whether_a_batch_completed::NextBatchCompletionReadUnderTest>>,
    >,
    /// What a test runs on the submitting thread once the next batch of
    /// passes is submitted, before it records its completion values.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pass_list_submitted_hook: Arc<parking_lot::Mutex<Option<Box<dyn FnOnce() + Send>>>>,
    /// The bound a test sets in place of the one every wait on a batch's
    /// submission takes, to see a wait it holds the GPU back from refused.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    longest_a_wait_on_a_batchs_submission_a_test_set:
        Arc<parking_lot::Mutex<Option<std::time::Duration>>>,
    /// The timeline value every later batch of compute dispatches waits on before the GPU runs
    /// it, set by a test that holds the GPU back to see what reaches the queue meanwhile.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    compute_batches_held_back_until: Arc<parking_lot::Mutex<Option<BatchHeldBackUntil>>>,
    /// Whether a tensor a helper acquires later carries no completion
    /// timeline, as on a device that exports none, set by a test of a tensor
    /// ordered by its batches' waits on a device that exports one.
    #[cfg(all(test, target_os = "linux"))]
    tensors_acquired_carry_no_completion_timeline: Arc<std::sync::atomic::AtomicBool>,
    /// The batches of compute dispatches this context has submitted, for a test that watches
    /// its own dispatches reach the queue of a device other tests in its process share.
    #[cfg(all(test, target_os = "linux"))]
    compute_batches_submitted: Arc<std::sync::atomic::AtomicUsize>,
    /// The recorder every escalate trace's input transition reuses, built on
    /// first use; its lock keeps two traces apart.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    ray_tracing_trace_input_transition_recorder:
        Arc<parking_lot::Mutex<Option<crate::vulkan::rhi::RhiCommandRecorder>>>,
    /// Acceleration structures built for the
    /// `register_acceleration_structure_blas` / `_tlas` escalate ops.
    ///
    /// A registry, not a cache: two builds of the same geometry are two
    /// structures under two ids, because an acceleration structure holds
    /// device memory proportional to its mesh and deduplicating them by
    /// content would retain every mesh any helper ever built.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    acceleration_structure_registry:
        Arc<Mutex<HashMap<String, Arc<crate::vulkan::rhi::VulkanAccelerationStructure>>>>,
}

impl GpuContext {
    /// Create a new GPU context with an RHI device.
    pub fn new(device: GpuDevice) -> Self {
        let device = Arc::new(device);
        let engines_own_surface_store = Arc::<std::sync::OnceLock<SurfaceStore>>::default();
        let texture_pool = TexturePool::new_seeing_the_engines_surface_store(
            Arc::clone(&device),
            Arc::clone(&engines_own_surface_store),
        );
        let blitter = Self::create_blitter(&device);
        let lease_aware_pool_minted_frame_generations =
            Arc::new(LeaseAwarePoolMintedFrameGenerations::default());
        let buffer_texture_cache = Arc::new(Mutex::new(HashMap::new()));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let pass_list_holds = Arc::new(pass_lists_in_flight::pass_list_holds(Arc::clone(&device)));
        Self {
            pixel_buffer_pool_manager: Arc::new(PixelBufferPoolManager::new(
                Arc::clone(&device),
                Arc::clone(&lease_aware_pool_minted_frame_generations),
                Arc::clone(&engines_own_surface_store),
                Arc::clone(&buffer_texture_cache),
            )),
            lease_aware_pool_minted_frame_generations,
            device,
            texture_pool,
            surface_store: Arc::new(Mutex::new(None)),
            engines_own_surface_store,
            pipeline_cache_directory_of_its_project: None,
            loaded_project_this_view_serves: None,
            slots_outliving_their_producers: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            transient_textures: Arc::default(),
            graphics_frames_in_flight_budget: Arc::new(
                GraphicsFramesInFlightBudgetOfOneProject::with_the_default_budget(),
            ),
            blitter,
            texture_cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(target_os = "linux")]
            surface_export_stagings: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            buffer_texture_cache,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            buffer_registrations: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            color_converter_cache: Arc::new(RwLock::new(HashMap::new())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            offscreen_compositor_cache: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            escalate_gate: Arc::new(super::escalate_gate::EscalateGate::new()),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            compute_kernel_cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            slang_shader_source_compiler: Arc::new(
                crate::core::rhi::SlangShaderSourceCompiler::new(),
            ),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            graphics_kernel_cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            ray_tracing_kernel_cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            idle_pass_list_recorders: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            latest_submission_per_kernel_descriptor_set: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            textures_acquired_back_in_flight: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            pass_list_holds,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            pass_lists_whose_readers_went_away: Arc::default(),
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            pass_list_held_back_until: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(all(test, target_os = "linux"))]
            the_next_write_outside_a_pass_list_is_refused_its_noting: Arc::new(
                std::sync::atomic::AtomicBool::new(false),
            ),
            #[cfg(all(test, target_os = "linux"))]
            write_outside_a_pass_list_held_back_until: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(all(test, target_os = "linux"))]
            write_outside_a_pass_list_whose_thread_is_held: Arc::default(),
            #[cfg(all(test, target_os = "linux"))]
            graphics_batches_submitted: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(all(test, target_os = "linux"))]
            batches_waiting_for_a_free_slot: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            render_graph_compiles_counted: Arc::default(),
            #[cfg(all(test, target_os = "linux"))]
            pass_lists_recorded_again: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(all(test, target_os = "linux"))]
            the_next_submission_of_lists_together_is_refused: Arc::default(),
            #[cfg(all(test, target_os = "linux"))]
            the_next_recording_of_a_list_of_a_compile_is_refused: Arc::default(),
            #[cfg(all(test, target_os = "linux"))]
            the_next_batch_completion_read: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            pass_list_submitted_hook: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            longest_a_wait_on_a_batchs_submission_a_test_set: Arc::new(parking_lot::Mutex::new(
                None,
            )),
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            compute_batches_held_back_until: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(all(test, target_os = "linux"))]
            tensors_acquired_carry_no_completion_timeline: Arc::new(
                std::sync::atomic::AtomicBool::new(false),
            ),
            #[cfg(all(test, target_os = "linux"))]
            compute_batches_submitted: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            ray_tracing_trace_input_transition_recorder: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            acceleration_structure_registry: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Borrow this context's escalate gate. The gate serializes
    /// [`GpuContextLimitedAccess::escalate`] scopes
    /// ([`super::escalate_gate::EscalateGate::enter_scoped`] gives
    /// RAII release).
    pub(crate) fn escalate_gate(&self) -> &super::escalate_gate::EscalateGate {
        &self.escalate_gate
    }

    pub fn limited_access(&self) -> GpuContextLimitedAccess {
        GpuContextLimitedAccess::new(self.clone())
    }

    /// The node output pool slots of this view's torn-down helpers that a
    /// reader still holds.
    pub(crate) fn slots_outliving_their_producers(&self) -> &SlotsOutlivingTheirProducers {
        &self.slots_outliving_their_producers
    }

    /// The textures the transients of this view's nodes share.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn transient_textures(&self) -> &TransientTexturesOfOneProject {
        &self.transient_textures
    }

    /// Release every node output pool slot this view's torn-down helpers left
    /// to their readers, held or not: called as the project stops, once every
    /// node — each reader among them — is gone, and before its surface store
    /// closes, which each release goes through.
    pub(crate) fn release_every_slot_outliving_its_producer(&self) {
        self.slots_outliving_their_producers
            .release_every_slot(&self.limited_access());
    }

    /// Wait for the GPU device to become idle. On Vulkan backends this calls
    /// `vkDeviceWaitIdle`; on other backends this is a no-op.
    pub fn wait_device_idle(&self) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            // `vkDeviceWaitIdle` is externally synchronized over every
            // `VkQueue` the device has — go through
            // `HostVulkanDevice::wait_idle()` so the queue mutexes are
            // taken and we don't race with active submits on other
            // threads.
            self.device.inner.wait_idle()?;
        }
        Ok(())
    }

    /// Create platform-specific blitter.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn create_blitter(device: &Arc<GpuDevice>) -> Arc<dyn RhiBlitter> {
        let vulkan_device = &device.inner;
        match crate::vulkan::rhi::VulkanBlitter::new(
            vulkan_device,
            vulkan_device.queue(),
            vulkan_device.queue_family_index(),
        ) {
            Ok(blitter) => Arc::new(blitter),
            Err(e) => {
                tracing::warn!(
                    "Failed to create VulkanBlitter: {}, falling back to no-op",
                    e
                );
                Arc::new(NoOpBlitter)
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn create_blitter(_device: &Arc<GpuDevice>) -> Arc<dyn RhiBlitter> {
        Arc::new(NoOpBlitter)
    }

    /// Get a reference to the RHI GPU device.
    pub fn device(&self) -> &Arc<GpuDevice> {
        &self.device
    }

    /// Get the texture pool for acquiring pooled textures.
    pub fn texture_pool(&self) -> &TexturePool {
        &self.texture_pool
    }

    pub fn command_queue(&self) -> &RhiCommandQueue {
        self.device.command_queue()
    }

    pub fn create_command_buffer(&self) -> Result<CommandBuffer> {
        self.command_queue().create_command_buffer()
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn create_command_recorder(
        &self,
        label: &str,
    ) -> Result<crate::vulkan::rhi::RhiCommandRecorder> {
        tracing::debug!(
            rhi_op = "create_command_recorder",
            label,
            "GpuContext::create_command_recorder"
        );
        let vulkan_device = &self.device.inner;
        crate::vulkan::rhi::RhiCommandRecorder::new(vulkan_device, label)
    }

    /// A timeline semaphore for this process alone — signaled by a recorder
    /// submit, waited on the host — that is never exported. Backs
    /// [`GpuContextFullAccess::create_timeline_semaphore`].
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tracing::instrument(
        level = "debug",
        skip(self),
        fields(rhi_op = "create_timeline_semaphore")
    )]
    pub fn create_timeline_semaphore(
        &self,
        initial_value: u64,
    ) -> Result<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>> {
        let device = self.device.inner.device();
        let semaphore =
            crate::vulkan::rhi::HostVulkanTimelineSemaphore::new(device, initial_value)?;
        Ok(Arc::new(semaphore))
    }

    /// Initialize GPU context for the current platform.
    pub fn init_for_platform() -> Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let device = GpuDevice::new()?;
            tracing::info!("GPU: Using Vulkan device");
            Ok(Self::new(device))
        }

        #[cfg(target_os = "windows")]
        {
            let device = GpuDevice::new()?;
            tracing::info!("GPU: Using DX12 device");
            Ok(Self::new(device))
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            Err(Error::GpuError(
                "Unsupported platform for GPU initialization".into(),
            ))
        }
    }

    /// Synchronous alias for init_for_platform (no async needed with native RHI).
    pub fn init_for_platform_sync() -> Result<Self> {
        Self::init_for_platform()
    }

    // =========================================================================
    // Surface Store (Cross-Process GPU Surface Sharing)
    // =========================================================================

    /// This context's view for one loaded project: it shares the device and
    /// every pool, cache and gate, owns a surface-store slot holding
    /// `surface_store`, the project's pipeline-cache directory and its budget
    /// of graphics frames in flight, and attributes the shared pool entries it
    /// acquires to `loaded_project`.
    pub(crate) fn view_for_one_loaded_project(
        &self,
        loaded_project: crate::core::runtime::LoadedProjectTag,
        surface_store: Option<SurfaceStore>,
        pipeline_cache_directory_of_the_project: &std::path::Path,
    ) -> Self {
        Self {
            surface_store: Arc::new(Mutex::new(surface_store)),
            pipeline_cache_directory_of_its_project: Some(Arc::from(
                pipeline_cache_directory_of_the_project,
            )),
            loaded_project_this_view_serves: Some(loaded_project),
            slots_outliving_their_producers: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            transient_textures: Arc::default(),
            graphics_frames_in_flight_budget: Arc::new(
                GraphicsFramesInFlightBudgetOfOneProject::with_the_default_budget(),
            ),
            ..self.clone()
        }
    }

    /// The budget of graphics frames in flight of the project this view
    /// serves.
    pub(crate) fn graphics_frames_in_flight_budget(
        &self,
    ) -> &GraphicsFramesInFlightBudgetOfOneProject {
        &self.graphics_frames_in_flight_budget
    }

    /// Where kernels this context builds keep their pipeline caches, when it is
    /// a project's view.
    pub fn pipeline_cache_directory_of_its_project(&self) -> Option<&std::path::Path> {
        self.pipeline_cache_directory_of_its_project.as_deref()
    }
}

impl std::fmt::Debug for GpuContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuContext")
            .field("device", &self.device)
            .finish()
    }
}

/// A kernel's output texture, registered in the texture cache under its id
/// until this drops.
pub struct OutputTextureRegisteredUntilDropped {
    texture: Texture,
    registered_under_id: String,
    gpu_the_texture_is_registered_with: GpuContext,
}

impl std::ops::Deref for OutputTextureRegisteredUntilDropped {
    type Target = Texture;

    fn deref(&self) -> &Texture {
        &self.texture
    }
}

impl Drop for OutputTextureRegisteredUntilDropped {
    fn drop(&mut self) {
        self.gpu_the_texture_is_registered_with
            .unregister_texture(&self.registered_under_id);
    }
}

impl std::fmt::Debug for OutputTextureRegisteredUntilDropped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OutputTextureRegisteredUntilDropped")
            .field("texture", &self.texture)
            .field("registered_under_id", &self.registered_under_id)
            .finish()
    }
}

/// Acquire a pixel buffer from `gpu`, counted against `one_offs_of_the_node`.
fn acquire_pixel_buffer_counted_against_the_node(
    gpu: &GpuContext,
    one_offs_of_the_node: Option<&Arc<OneOffAcquisitionsCountedForOneNativeNode>>,
    width: u32,
    height: u32,
    format: PixelFormat,
) -> Result<(
    PublishedPixelBufferFrameId,
    OneOffAcquisitionCountedForItsNode<PixelBuffer>,
)> {
    acquire_a_one_off_counted_against_its_node(
        one_offs_of_the_node,
        OneOffAcquisitionShape::PixelBuffer {
            width,
            height,
            format,
        },
        || gpu.acquire_pixel_buffer(width, height, format),
    )
    .map(OneOffAcquisitionCountedForItsNode::split_off_the_id_it_was_acquired_under)
}

/// Acquire a storage buffer from `gpu`, counted against `one_offs_of_the_node`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn acquire_storage_buffer_counted_against_the_node(
    gpu: &GpuContext,
    one_offs_of_the_node: Option<&Arc<OneOffAcquisitionsCountedForOneNativeNode>>,
    layout: &crate::core::rhi::TensorStorageBufferLayout,
) -> Result<OneOffAcquisitionCountedForItsNode<crate::core::rhi::Buffer>> {
    acquire_a_one_off_counted_against_its_node(
        one_offs_of_the_node,
        OneOffAcquisitionShape::StorageBuffer {
            tensor_layout: layout.clone(),
        },
        || gpu.acquire_storage_buffer(layout),
    )
}

/// Acquire a buffer for `usages` from `gpu`, counted against
/// `one_offs_of_the_node`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn acquire_buffer_counted_against_the_node(
    gpu: &GpuContext,
    one_offs_of_the_node: Option<&Arc<OneOffAcquisitionsCountedForOneNativeNode>>,
    byte_size: u64,
    usages: crate::core::rhi::BufferUsages,
) -> Result<OneOffAcquisitionCountedForItsNode<crate::core::rhi::Buffer>> {
    acquire_a_one_off_counted_against_its_node(
        one_offs_of_the_node,
        OneOffAcquisitionShape::Buffer { byte_size, usages },
        || gpu.acquire_buffer(byte_size, usages),
    )
}

/// Acquire a pooled texture from `gpu`, counted against `one_offs_of_the_node`.
fn acquire_texture_counted_against_the_node(
    gpu: &GpuContext,
    one_offs_of_the_node: Option<&Arc<OneOffAcquisitionsCountedForOneNativeNode>>,
    desc: &TexturePoolDescriptor,
) -> Result<OneOffAcquisitionCountedForItsNode<PooledTextureHandle>> {
    acquire_a_one_off_counted_against_its_node(
        one_offs_of_the_node,
        OneOffAcquisitionShape::of_texture_pool_descriptor(desc),
        || gpu.acquire_texture(desc),
    )
}

/// The usage set of a kernel's output texture.
fn output_texture_usages() -> TextureUsages {
    TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST
}

/// The usage set of a render-target image a consumer adapter wraps, on every
/// platform.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn render_target_texture_usages() -> TextureUsages {
    TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            // COPY_DST is required by Skia's `check_image_info`
            // gate (`GrVkGpu.cpp:1298-1302`): Skia mandates both
            // `VK_IMAGE_USAGE_TRANSFER_SRC_BIT` and
            // `VK_IMAGE_USAGE_TRANSFER_DST_BIT` on every
            // externally-allocated image it wraps as a Surface or
            // Image — without TRANSFER_DST, both
            // `wrap_backend_render_target` and `borrow_texture_from`
            // silently return `None`. The bit is also additive
            // for OpenGL / Vulkan compute / cpu-readback adapters,
            // so it lives at the canonical render-target
            // allocation point rather than per-adapter.
            | TextureUsages::COPY_DST
            // STORAGE_BINDING is on by default so subprocess Vulkan
            // adapters can bind the imported VkImage as a storage
            // image for compute writes (#531). Render-target +
            // sample-only adapters (OpenGL fragment shader, Skia)
            // still work — STORAGE is additive and tiled modifiers
            // for these formats reliably support it on every driver
            // streamlib runs on.
            | TextureUsages::STORAGE_BINDING
}

#[cfg(test)]
mod tests;
