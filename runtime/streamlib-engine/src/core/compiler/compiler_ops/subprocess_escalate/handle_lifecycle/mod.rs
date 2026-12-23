// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the parent holds on a helper process's behalf, and the release every
//! acquire owes — by explicit `release_handle` or at bridge teardown.

mod compute_kernel_registrations_of_one_helper;
#[cfg(test)]
mod failures_a_test_injects;
mod helper_buffers_read_or_written;
mod host_waits_on_gpu_work_of_one_helper;
mod index_bytes_kept_on_the_host;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod kernels_over_the_helpers_own_descriptor_rings;
mod node_output_pool_slots_kept_until_unheld;
mod node_output_pools_of_one_helper;
mod one_off_acquisition_count_reservation;
#[cfg(test)]
mod tests;
mod textures_the_pass_lists_let_go_of;

pub(crate) use compute_kernel_registrations_of_one_helper::ComputeKernelHold;
use compute_kernel_registrations_of_one_helper::ComputeKernelRegistrationsOfOneHelper;
pub(crate) use helper_buffers_read_or_written::{
    GeometryRefillGeneration, HelperBuffersReadOrWritten,
};
use host_waits_on_gpu_work_of_one_helper::HostWaitsOnGpuWorkOfOneHelper;
pub(crate) use index_bytes_kept_on_the_host::{IndexBytesKeptOnTheHost, IndexRangeChecked};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use kernels_over_the_helpers_own_descriptor_rings::KernelTheHelperRuns;
pub(crate) use node_output_pools_of_one_helper::{
    NodeOutputFrameHandOff, NodeOutputFramePublished, NodeOutputFreshSlotHandOff,
    NodeOutputPoolsOfOneHelper, NodeOutputSlotDescriptor, NodeOutputTextureDescriptor,
    ReleasedNodeOutputPoolSlot,
};
use one_off_acquisition_count_reservation::OneOffAcquisitionCountReservation;
pub(crate) use textures_the_pass_lists_let_go_of::{
    let_go_of_what_the_pass_lists_hold_under, release_each_handle_let_go_of,
};

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestReleaseHandle;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{
    GpuContextFullAccess, GpuContextLimitedAccess, OneOffAcquisitionShape,
    OneOffAcquisitionsHeldForOneNode, OneOffRegistration, PooledTextureHandle,
};
use crate::core::rhi::PixelBuffer;

use super::failure_the_node_reported_of_itself::FailureTheNodeReportedOfItself;

/// Resource kept alive on behalf of a subprocess by
/// [`EscalateHandleRegistry`]. The fields are only read via the `Drop`
/// side-effect that releases them back to the host pool when removed
/// from the registry — the map keeps the resource live, the resource's
/// destructor does the release on removal.
///
/// Post-#562: cpu-readback no longer registers per-acquire handles.
/// Staging buffers + timeline are pre-registered with surface-share
/// at startup and the subprocess imports them once via
/// `streamlib-consumer-rhi`; per-acquire IPC reduces to a thin
/// `run_cpu_readback_copy` trigger that returns a timeline value.
///
/// Timeline Arcs (when present) keep the per-edge single-writer
/// timelines alive for the registration's lifetime — surface-share
/// duplicates the FDs at register-time via SCM_RIGHTS, but the
/// host-side `Arc<HostVulkanTimelineSemaphore>` must outlive the
/// registration so the kernel objects backing the FDs aren't
/// destroyed.
pub(crate) enum RegisteredHandle {
    #[allow(
        dead_code,
        reason = "the handle is held only so dropping the entry releases it"
    )]
    PixelBuffer(PixelBuffer),
    #[allow(
        dead_code,
        reason = "the handle is held only so dropping the entry releases it"
    )]
    Texture {
        texture: PooledTextureHandle,
        #[cfg(target_os = "linux")]
        produce_done: Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
        #[cfg(target_os = "linux")]
        consume_done: Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
        #[cfg(target_os = "macos")]
        timeline_pair: Option<Arc<crate::apple::surface_share::CrossProcessTimelinePair>>,
        /// Whether the texture was never checked in with the surface-share
        /// service, as one no other process imports is not.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        never_checked_in_with_surface_share: bool,
    },
    /// A transient's texture, which the nodes of the project share, by the
    /// handle id it is registered under.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    TransientOfTheProject { handle_id: String },
    /// Render-target image handed out via `AcquireImage`. The texture
    /// itself returns to its pool when the variant drops; the
    /// timelines keep their FDs alive for surface-share consumers, and are
    /// absent on a device that exports no timeline semaphore.
    #[cfg(target_os = "linux")]
    #[allow(
        dead_code,
        reason = "the handle is held only so dropping the entry releases it"
    )]
    Image {
        texture: crate::core::rhi::Texture,
        produce_done: Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
        consume_done: Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
    },
    /// A buffer in the parent-wide buffer map: a tensor storage buffer from
    /// `AcquireStorageBuffer`, also registered with surface-share, or a
    /// geometry buffer from `CreateGeometryBuffer`, which only a draw reads.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    Buffer { buffer: crate::core::rhi::Buffer },
}

impl RegisteredHandle {
    /// A pooled texture held with no timeline pair and never checked in with
    /// the surface-share service, as one no other process imports is.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn texture_no_other_process_reads(texture: PooledTextureHandle) -> Self {
        Self::Texture {
            texture,
            #[cfg(target_os = "linux")]
            produce_done: None,
            #[cfg(target_os = "linux")]
            consume_done: None,
            #[cfg(target_os = "macos")]
            timeline_pair: None,
            never_checked_in_with_surface_share: true,
        }
    }

    /// Whether releasing this handle owes the surface-share service a
    /// release of its id: every handle on Linux, where each acquire is checked
    /// in, and a texture or a buffer on macOS, where a pixel buffer's id names
    /// its pool slot's registration, which outlives the handle. A texture no
    /// other process imports was never checked in, and owes none on either.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn owes_a_surface_share_release(&self) -> bool {
        match self {
            Self::Texture {
                never_checked_in_with_surface_share,
                ..
            } => !never_checked_in_with_surface_share,
            Self::TransientOfTheProject { .. } => false,
            Self::PixelBuffer(_) => cfg!(target_os = "linux"),
            #[cfg(target_os = "linux")]
            Self::Image { .. } => true,
            Self::Buffer { .. } => true,
        }
    }

    /// Whether releasing this handle also owes the parent's texture-cache
    /// entry an eviction — textures and images enter it at acquire, pixel
    /// buffers never do. A transient's texture owes it once no node holds it.
    pub(crate) fn is_texture_backed(&self) -> bool {
        match self {
            Self::PixelBuffer(_) => false,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::TransientOfTheProject { .. } => false,
            Self::Texture { .. } => true,
            #[cfg(target_os = "linux")]
            Self::Image { .. } => true,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Buffer { .. } => false,
        }
    }

    /// Whether this is a pixel buffer.
    pub(crate) fn is_pixel_buffer(&self) -> bool {
        matches!(self, Self::PixelBuffer(_))
    }

    /// Whether this handle's resource is an entry of the shared texture or
    /// pixel buffer pools, which free an unheld entry only when swept.
    pub(crate) fn is_drawn_from_a_shared_pool(&self) -> bool {
        match self {
            Self::Texture { .. } | Self::PixelBuffer(_) => true,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::TransientOfTheProject { .. } => true,
            #[cfg(target_os = "linux")]
            Self::Image { .. } => false,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Buffer { .. } => false,
        }
    }

    /// Free this handle's shared pool entry as soon as nothing holds it,
    /// without waiting out the idle window — for a helper torn down.
    pub(crate) fn flag_its_shared_pool_entry_freed_as_soon_as_unheld(
        &self,
        sandbox: &GpuContextLimitedAccess,
    ) {
        match self {
            Self::Texture { texture, .. } => texture.flag_its_pool_slot_freed_as_soon_as_unheld(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::TransientOfTheProject { handle_id } => sandbox
                .host_inner()
                .transient_textures()
                .flag_freed_as_soon_as_unheld_where_one_node_holds_it(handle_id),
            Self::PixelBuffer(buffer) => sandbox
                .host_inner()
                .flag_the_pixel_buffer_pool_slot_of_the_buffer_freed_as_soon_as_unheld(buffer),
            // Neither is drawn from a shared pool; each is freed when its
            // last holder drops it.
            #[cfg(target_os = "linux")]
            Self::Image { .. } => {}
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Buffer { .. } => {}
        }
    }

    /// Whether this is a geometry buffer made to be bound as indices, which
    /// a host copy of is kept.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn is_index_buffer(&self) -> bool {
        matches!(self, Self::Buffer { buffer } if buffer.usages().contains(crate::core::rhi::BufferUsages::INDEX))
    }

    /// No geometry buffer is made off Linux and macOS.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn is_index_buffer(&self) -> bool {
        false
    }

    /// Whether this is a geometry buffer, made to be bound as vertices,
    /// indices or both.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn is_geometry_buffer(&self) -> bool {
        matches!(self, Self::Buffer { buffer } if buffer.is_bound_as_geometry())
    }

    /// No geometry buffer is made off Linux and macOS.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn is_geometry_buffer(&self) -> bool {
        false
    }

    /// The tensor storage buffer this is, where it is one another process
    /// may import: a buffer made to be bound as neither vertices nor indices.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn storage_buffer_another_process_may_import(
        &self,
    ) -> Option<&crate::core::rhi::Buffer> {
        match self {
            Self::Buffer { buffer } if buffer.is_a_tensor_another_process_may_import() => {
                Some(buffer)
            }
            _ => None,
        }
    }

    /// No tensor is acquired off Linux and macOS.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn storage_buffer_another_process_may_import(
        &self,
    ) -> Option<&crate::core::rhi::Buffer> {
        None
    }

    /// Whether releasing this handle also owes the parent-wide buffer map an
    /// eviction.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn is_buffer_backed(&self) -> bool {
        match self {
            Self::PixelBuffer(_) | Self::Texture { .. } | Self::TransientOfTheProject { .. } => {
                false
            }
            #[cfg(target_os = "linux")]
            Self::Image { .. } => false,
            Self::Buffer { .. } => true,
        }
    }
}

/// Tracks resources acquired on behalf of a subprocess so `release_handle` —
/// or subprocess death — can drop the host's strong reference. Resources stay
/// alive for the duration of the host pool; this map simply prevents the
/// resource from being immediately recycled while the subprocess still
/// references it by ID. Dropping a [`PooledTextureHandle`] releases the pool
/// slot; dropping an [`PixelBuffer`] releases its refcount.
///
/// It counts the node's one-offs per shape, refusing the next by name once
/// 16 of a shape are held.
#[derive(Default)]
pub(crate) struct EscalateHandleRegistry {
    /// Taken by a reservation's drop and by teardown, so it recovers rather
    /// than panics when poisoned, and is never held across an allocation.
    one_off_acquisitions_held_for_the_helper:
        Mutex<OneOffAcquisitionsHeldForOneNode<RegisteredHandle>>,
    node_output_pools: Arc<Mutex<NodeOutputPoolsOfOneHelper>>,
    /// The color conversions this helper asked for, and the sources they
    /// resolved, which go away with the helper.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    surface_color_conversion_session:
        Mutex<crate::core::context::surfaces_and_their_stores::surface_color_conversion::SurfaceColorConversionSession>,
    /// The ids of the acceleration structures this helper built and has not
    /// released; they live in `GpuContext`'s own registry, so this is how a
    /// torn-down helper's structures are found again.
    acceleration_structures_built_for_the_helper: Mutex<HashSet<String>>,
    /// How many registrations of each compute kernel this helper holds and has
    /// not released; the kernels live in `GpuContext`'s cache, which counts
    /// every helper's registrations, so this is how a torn-down helper's are
    /// let go of.
    compute_kernel_registrations_held_for_the_helper: Mutex<ComputeKernelRegistrationsOfOneHelper>,
    /// The helper's own kernel over each graphics kernel it registered and
    /// each compute kernel it holds a registration of: the pipeline the cache
    /// shares, with a descriptor ring of the helper's own. Taken before
    /// `compute_kernel_registrations_held_for_the_helper`, never after it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    kernels_over_the_helpers_own_descriptor_rings: Mutex<
        kernels_over_the_helpers_own_descriptor_rings::KernelsOverTheHelpersOwnDescriptorRings,
    >,
    /// Held by a batch of draws from its geometry check through its submit,
    /// and by a refill.
    helper_buffers_read_or_written: Mutex<HelperBuffersReadOrWritten>,
    /// The helper's batches of graphics draws answered at their submit and not
    /// yet found complete, their GPU times no reply carried yet, and its
    /// node's frames counted against its project's budget.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pass_lists_of_the_helper: Mutex<super::graphics::PassListsOfOneHelper>,
    /// The frame programs the helper declared under a name, each resolved
    /// once and run from a delta each frame; they go away with the helper.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    frame_programs_of_the_helper: super::pass_lists::FrameProgramsOfOneHelper,
    /// The shared-memory channel the helper's retained frame programs hand
    /// each tick's delta to the engine through, created at its first
    /// declaration of one where its bridge says how.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    frame_program_channel_of_the_helper: super::pass_lists::FrameProgramChannelOfOneHelper,
    /// How long the engine blocked on the GPU's work for this helper since
    /// the last tick that ran carried it.
    host_waits_on_gpu_work: HostWaitsOnGpuWorkOfOneHelper,
    /// Where a failure of the helper's GPU work, found after the reply that
    /// answered it, fails the node.
    failure_the_node_reported_of_itself: Arc<FailureTheNodeReportedOfItself>,
    /// The times a rewrite went to wait for a submission reading this helper's
    /// buffers, for a test that holds such a submission back.
    #[cfg(test)]
    rewrites_waiting_for_a_submission_reading_the_buffers: std::sync::atomic::AtomicUsize,
    /// Which escalate holding textures for the node's pass lists from now
    /// fails once it holds them, as one whose device wait fails does, for a
    /// test of what it let go of: the first at 1, the second at 2; none at 0.
    #[cfg(test)]
    the_escalate_holding_textures_for_the_pass_lists_that_fails_once_they_are_held:
        std::sync::atomic::AtomicUsize,
    /// Whether the next tick of the helper's lists fails once its submission
    /// is queued, as one whose hand-off or wait fails does.
    #[cfg(test)]
    the_next_tick_fails_once_submitted: std::sync::atomic::AtomicBool,
}

impl EscalateHandleRegistry {
    /// Whether a draw or a rewrite holds this helper's buffers now.
    #[cfg(test)]
    pub(crate) fn helper_buffers_are_held(&self) -> bool {
        matches!(
            self.helper_buffers_read_or_written.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }

    /// Count a rewrite going to wait for a submission reading this helper's
    /// buffers.
    #[cfg(test)]
    pub(crate) fn count_a_rewrite_waiting_for_a_submission_reading_the_buffers(&self) {
        self.rewrites_waiting_for_a_submission_reading_the_buffers
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// How many times a rewrite went to wait for a submission reading this
    /// helper's buffers.
    #[cfg(test)]
    pub(crate) fn rewrites_waiting_for_a_submission_reading_the_buffers(&self) -> usize {
        self.rewrites_waiting_for_a_submission_reading_the_buffers
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The registry of a helper whose node's output links keep
    /// `output_frames_kept_by_its_output_links`, and whose node is failed
    /// through `failure_the_node_reported_of_itself`.
    pub(crate) fn for_a_helper_whose_output_links_keep(
        output_frames_kept_by_its_output_links: Arc<
            crate::core::context::texture_pools_and_rings::node_output_surface_pool::OutputFramesKeptByTheOutputLinksOfOneNode,
        >,
        failure_the_node_reported_of_itself: Arc<FailureTheNodeReportedOfItself>,
    ) -> Arc<Self> {
        Arc::new(Self {
            node_output_pools: Arc::new(Mutex::new(
                NodeOutputPoolsOfOneHelper::sized_for_what_its_output_links_keep(
                    output_frames_kept_by_its_output_links,
                ),
            )),
            failure_the_node_reported_of_itself,
            ..Self::default()
        })
    }

    /// The helper's batches of graphics draws; recovered rather than
    /// panicking when poisoned.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn pass_lists_of_the_helper(
        &self,
    ) -> MutexGuard<'_, super::graphics::PassListsOfOneHelper> {
        self.pass_lists_of_the_helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The frame programs the helper declared under a name.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn frame_programs_of_the_helper(
        &self,
    ) -> &super::pass_lists::FrameProgramsOfOneHelper {
        &self.frame_programs_of_the_helper
    }

    /// The channel the helper's retained frame programs hand their deltas
    /// to the engine through.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn frame_program_channel_of_the_helper(
        &self,
    ) -> &super::pass_lists::FrameProgramChannelOfOneHelper {
        &self.frame_program_channel_of_the_helper
    }

    /// The registration the one-off held under `handle_id` is held as; `None`
    /// where the helper holds none under it.
    pub(crate) fn one_off_registration_held_under(
        &self,
        handle_id: &str,
    ) -> Option<OneOffRegistration> {
        self.locked_one_off_acquisitions_held_for_the_helper()
            .registration_held_under(handle_id)
    }

    /// The hold the helper's registrations of the compute kernel `kernel_id`
    /// make; `None` where it holds none.
    pub(crate) fn compute_kernel_hold_of(&self, kernel_id: &str) -> Option<ComputeKernelHold> {
        self.locked_compute_kernel_registrations_held_for_the_helper()
            .hold_of(kernel_id)
    }

    /// Read, without blocking, whether each batch of graphics draws the helper
    /// handed off at its submit has completed, as
    /// [`super::graphics::PassListsOfOneHelper::read_the_completion_of_each_batch_handed_off`]
    /// does; one that failed on the GPU, or is taken for a hung GPU, fails the
    /// node, and is refused naming it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn read_the_completion_of_each_pass_list_handed_off(
        &self,
        gpu: &crate::core::context::GpuContext,
    ) -> crate::core::Result<()> {
        self.pass_lists_of_the_helper()
            .read_the_completion_of_each_batch_handed_off(gpu)
            .inspect_err(|failed_on_the_gpu| self.fail_the_node(failed_on_the_gpu.to_string()))
    }

    /// Hand each batch of graphics draws the helper handed off at its submit,
    /// and whose completion is still to be read, to `gpu` to read at each
    /// sweep of its holds, failing the node should one fail on the GPU or be
    /// taken for a hung GPU, as
    /// [`Self::read_the_completion_of_each_pass_list_handed_off`] does.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn keep_reading_the_completion_of_each_pass_list_still_running(
        &self,
        gpu: &crate::core::context::GpuContext,
    ) {
        let still_running = self
            .pass_lists_of_the_helper()
            .take_each_batch_handed_off_still_to_be_read();
        for (batch_number, in_flight) in still_running {
            gpu.keep_reading_the_completion_of_a_pass_list_whose_reader_went_away(
                in_flight,
                format!("batch {batch_number} of this node's graphics draws"),
                self.what_tells_the_node_it_failed(),
            );
        }
    }

    /// What fails the helper's node as [`Self::fail_the_node`] does, for the
    /// GPU context's own reads of the node's work.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn what_tells_the_node_it_failed(
        &self,
    ) -> crate::core::context::TellTheNodeItFailed {
        let failure_the_node_reported_of_itself =
            Arc::clone(&self.failure_the_node_reported_of_itself);
        Box::new(move |reason| {
            failure_the_node_reported_of_itself.record_its_failed_gpu_work(reason);
        })
    }

    /// Fail the helper's node for `reason`, as its own report of a failure
    /// does. The first reason is kept, but for a lost GPU, which replaces any
    /// other; the node's lifecycle loop logs it as it fails the node.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn fail_the_node(&self, reason: String) {
        self.failure_the_node_reported_of_itself
            .record_its_failed_gpu_work(reason);
    }

    /// Why the helper's node failed, once it has.
    #[cfg(test)]
    pub(crate) fn failure_the_node_reported_of_itself(&self) -> Option<String> {
        self.failure_the_node_reported_of_itself
            .failure()
            .map(|failure| failure.words)
    }

    /// This helper's color-conversion session, taken for one conversion or
    /// one eviction; recovered rather than panicking when poisoned.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn surface_color_conversion_session(
        &self,
    ) -> std::sync::MutexGuard<
        '_,
        crate::core::context::surfaces_and_their_stores::surface_color_conversion::SurfaceColorConversionSession,
    >{
        self.surface_color_conversion_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Acquire a one-off for the helper, counted against the node's one-offs
    /// of `shape` before `allocate` runs inside the escalate, and held under
    /// the id `allocate` answers until the helper releases it; refused by name
    /// once the node holds or has reserved as many of `shape` as one node may.
    pub(super) fn acquire_a_one_off_for_the_helper_counted_under_its_shape(
        &self,
        sandbox: &GpuContextLimitedAccess,
        shape: OneOffAcquisitionShape,
        allocate: impl FnOnce(
            &GpuContextFullAccess,
        ) -> crate::core::error::Result<(String, RegisteredHandle)>,
    ) -> crate::core::error::Result<String> {
        let reservation = self.reserve_one_off_acquisition_count(shape)?;
        sandbox.escalate(move |full| {
            let (handle_id, registered_handle) = allocate(full)?;
            // Held inside the escalate: its trailing device-idle wait can fail
            // after `allocate` registered the handle, which would drop it unheld.
            reservation.hold_until_the_helper_releases_it(handle_id.clone(), registered_handle);
            Ok(handle_id)
        })
    }

    /// Reserve one count of `shape` for a one-off acquisition about to be
    /// allocated, refused by name when the node already holds or has reserved
    /// as many of that shape as one node may. The registry's lock is released
    /// before this returns.
    fn reserve_one_off_acquisition_count(
        &self,
        shape: OneOffAcquisitionShape,
    ) -> crate::core::error::Result<OneOffAcquisitionCountReservation<'_>> {
        self.locked_one_off_acquisitions_held_for_the_helper()
            .reserve_one_more_of_shape(&shape)?;
        Ok(OneOffAcquisitionCountReservation::of_a_count_the_registry_counted(self, shape))
    }

    /// The one-off acquisitions this helper holds, recovered rather than
    /// panicked on when poisoned.
    pub(crate) fn locked_one_off_acquisitions_held_for_the_helper(
        &self,
    ) -> MutexGuard<'_, OneOffAcquisitionsHeldForOneNode<RegisteredHandle>> {
        self.one_off_acquisitions_held_for_the_helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn node_output_pools(&self) -> MutexGuard<'_, NodeOutputPoolsOfOneHelper> {
        self.node_output_pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Hold the id of an acceleration structure built for the helper, so its
    /// teardown releases the structure when the helper never did.
    pub(super) fn hold_acceleration_structure_built_for_the_helper(
        &self,
        acceleration_structure_id: String,
    ) {
        self.locked_acceleration_structures_built_for_the_helper()
            .insert(acceleration_structure_id);
    }

    /// Stop holding an acceleration structure the helper released itself.
    fn forget_acceleration_structure_the_helper_released(&self, acceleration_structure_id: &str) {
        self.locked_acceleration_structures_built_for_the_helper()
            .remove(acceleration_structure_id);
    }

    fn take_acceleration_structures_built_for_the_helper(&self) -> HashSet<String> {
        std::mem::take(&mut *self.locked_acceleration_structures_built_for_the_helper())
    }

    /// Hold one more registration of the compute kernel `kernel_id` for the
    /// helper, so its teardown releases the registration when the helper never
    /// did.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn hold_compute_kernel_registration_for_the_helper(&self, kernel_id: &str) {
        self.locked_compute_kernel_registrations_held_for_the_helper()
            .hold_one_more(kernel_id);
    }

    /// Stop holding one registration of the compute kernel `kernel_id`,
    /// answering whether the helper held one.
    fn forget_compute_kernel_registration_the_helper_released(&self, kernel_id: &str) -> bool {
        self.locked_compute_kernel_registrations_held_for_the_helper()
            .forget_one(kernel_id)
    }

    fn take_compute_kernel_registrations_held_for_the_helper(&self) -> HashMap<String, usize> {
        self.locked_compute_kernel_registrations_held_for_the_helper()
            .take_every_registration()
    }

    /// Taken for one insert, removal or drain, so it recovers rather than
    /// panics when poisoned.
    fn locked_compute_kernel_registrations_held_for_the_helper(
        &self,
    ) -> MutexGuard<'_, ComputeKernelRegistrationsOfOneHelper> {
        self.compute_kernel_registrations_held_for_the_helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Taken for one insert, removal or drain, so it recovers rather than
    /// panics when poisoned.
    fn locked_acceleration_structures_built_for_the_helper(
        &self,
    ) -> MutexGuard<'_, HashSet<String>> {
        self.acceleration_structures_built_for_the_helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Remove a handle by id, handing back what was held so the caller can
    /// pair its removal with the kind-specific cleanup, and its count back to
    /// the node. `None` when the id was unknown. Used by the escalate
    /// `release_handle` path.
    pub(crate) fn remove_handle(&self, handle_id: &str) -> Option<RegisteredHandle> {
        let removed = self
            .locked_one_off_acquisitions_held_for_the_helper()
            .release_held_acquisition(handle_id);
        if let Some(removed) = &removed {
            self.note_the_buffers_let_go_of([(handle_id, removed)]);
        }
        removed
    }

    /// Take every held handle, ids included, so a teardown path can run the
    /// same kind-specific cleanup the explicit release path does; every count
    /// they held goes back to the node.
    pub(crate) fn drain_handles(&self) -> Vec<(String, RegisteredHandle)> {
        let drained = self
            .locked_one_off_acquisitions_held_for_the_helper()
            .release_every_held_acquisition();
        self.note_the_buffers_let_go_of(
            drained
                .iter()
                .map(|(handle_id, handle)| (handle_id.as_str(), handle)),
        );
        drained
    }

    /// Number of currently-held handles; visible for tests.
    #[cfg(test)]
    pub(crate) fn handle_count(&self) -> usize {
        self.locked_one_off_acquisitions_held_for_the_helper()
            .held_count()
    }

    /// How many one-offs of `shape` this helper holds or has reserved.
    #[cfg(test)]
    pub(crate) fn one_off_acquisitions_held_or_reserved_of_shape(
        &self,
        shape: &OneOffAcquisitionShape,
    ) -> usize {
        self.locked_one_off_acquisitions_held_for_the_helper()
            .held_or_reserved_count_of_shape(shape)
    }

    /// Read the one-off held under `handle_id` with the registry's lock held.
    pub(crate) fn read_the_one_off_held_under<Answer>(
        &self,
        handle_id: &str,
        read: impl FnOnce(Option<&RegisteredHandle>) -> Answer,
    ) -> Answer {
        read(
            self.locked_one_off_acquisitions_held_for_the_helper()
                .held_acquisition(handle_id),
        )
    }
}

/// Release one handle a helper process holds — a registry entry, an
/// acceleration structure registered against `GpuContext`, or one registration
/// of a compute kernel cached there.
pub(super) fn handle_release_handle(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestReleaseHandle,
) -> EscalateResponse {
    let EscalateRequestReleaseHandle {
        request_id: _,
        handle_id,
    } = request;
    let removed_handle = registry.remove_handle(&handle_id);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let forgot_a_color_conversion_surface = registry
        .surface_color_conversion_session()
        .forget_resolved_surface(&handle_id);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let forgot_a_color_conversion_surface = false;
    let removed = removed_handle.is_some() || forgot_a_color_conversion_surface;
    if let Some(removed_handle) = removed_handle {
        release_surface_share_and_parent_caches_for_handle(sandbox, &handle_id, &removed_handle);
    }
    // The kernel is asked first: the helper's own count answers it without an
    // escalate, where an acceleration structure is looked up through one.
    let released = removed
        || release_a_compute_kernel_registration_the_helper_holds(sandbox, registry, &handle_id)
        || release_an_acceleration_structure_the_helper_built(sandbox, registry, &handle_id);
    if released {
        EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id,
            ..Default::default()
        })
    } else {
        EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("handle_id '{handle_id}' not found in registry"),
        })
    }
}

/// An acceleration structure is registered against `GpuContext` rather than
/// against the per-subprocess handle registry, so its id reaches the same
/// release verb through the device gate.
fn release_an_acceleration_structure_the_helper_built(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    handle_id: &str,
) -> bool {
    let released_a_structure = release_acceleration_structure(sandbox, handle_id);
    if released_a_structure {
        registry.forget_acceleration_structure_the_helper_released(handle_id);
    }
    released_a_structure
}

/// A compute kernel's id is its cache key, so one id can name several
/// registrations: each release lets one of this helper's go, and its last has
/// each frame program running the kernel let go of the frames it read.
fn release_a_compute_kernel_registration_the_helper_holds(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
) -> bool {
    let released = registry.forget_compute_kernel_registration_the_helper_released(kernel_id)
        && release_compute_kernel_registration(sandbox, kernel_id);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if released {
        registry.let_go_of_the_helpers_own_compute_kernel_once_unregistered(
            sandbox.host_inner(),
            kernel_id,
        );
        if registry.compute_kernel_hold_of(kernel_id).is_none() {
            registry
                .frame_programs_of_the_helper()
                .invalidate_each_resolved_against_a_registration_released(registry);
        }
    }
    released
}

/// Drop `GpuContext`'s strong reference to an acceleration structure, answering
/// whether the id named one.
///
/// A structure the caller built and then let go of is the only escalate-minted
/// resource whose device memory is proportional to what the caller supplied, so
/// it is the one a long-running helper must be able to hand back. Off Linux
/// nothing can have built one, so nothing can be released.
///
/// Released outside an escalate, whose device-idle wait would hold every queue
/// until all the GPU's work ran: the structure is kept until the traces reading
/// it complete, and no other submission waits on its release.
pub(super) fn release_acceleration_structure(
    sandbox: &GpuContextLimitedAccess,
    handle_id: &str,
) -> bool {
    #[cfg(target_os = "linux")]
    {
        sandbox
            .host_inner()
            .release_acceleration_structure(handle_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (sandbox, handle_id);
        false
    }
}

/// Let one registration of the compute kernel `kernel_id` go in `GpuContext`'s
/// cache, answering whether one held it; the kernel's pipeline goes with the
/// last.
fn release_compute_kernel_registration(sandbox: &GpuContextLimitedAccess, kernel_id: &str) -> bool {
    release_compute_kernel_registrations(sandbox, [(kernel_id, 1)]) == 1
}

/// Let go of each `(kernel_id, registrations)`, answering how many
/// registrations were held.
///
/// Released outside an escalate, whose device-idle wait would hold every queue
/// until all the GPU's work ran: a kernel its last registration lets go of is
/// kept until the submissions that used it complete, and no other submission
/// waits on its release.
fn release_compute_kernel_registrations<'a>(
    sandbox: &GpuContextLimitedAccess,
    registrations_by_kernel_id: impl IntoIterator<Item = (&'a str, usize)>,
) -> usize {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let host = sandbox.host_inner();
        registrations_by_kernel_id
            .into_iter()
            .map(|(kernel_id, registrations)| {
                (0..registrations)
                    .filter(|_| host.release_compute_kernel(kernel_id))
                    .count()
            })
            .sum()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (sandbox, registrations_by_kernel_id.into_iter());
        0
    }
}

/// The cleanup a registry eviction owes outside the registry, shared by the
/// explicit `release_handle` op and bridge teardown so a crashed helper's
/// acquires release exactly what an explicit release would (#1901).
pub(crate) fn release_surface_share_and_parent_caches_for_handle(
    sandbox: &GpuContextLimitedAccess,
    handle_id: &str,
    removed_handle: &RegisteredHandle,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let RegisteredHandle::TransientOfTheProject { handle_id } = removed_handle {
        if let Some(unheld) = sandbox
            .host_inner()
            .transient_textures()
            .let_go_for_a_node(handle_id)
        {
            sandbox.unregister_texture(handle_id);
            drop(unheld);
        }
        return;
    }
    release_surface_share_surface(sandbox, handle_id, removed_handle);
    // Texture and image acquires also entered the parent's same-process
    // texture cache; `unregister_texture` removes that entry and tears
    // down the surface's export stagings with it. Scoped to
    // texture-backed handles so a pixel buffer release keeps its staging
    // lifetime unchanged; a storage buffer's stagings go with it below.
    if removed_handle.is_texture_backed() {
        sandbox.unregister_texture(handle_id);
    }
    if removed_handle.is_pixel_buffer() {
        sandbox
            .host_inner()
            .forget_pixel_buffer_looked_up_through_the_surface_store(handle_id);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if removed_handle.is_buffer_backed() {
        sandbox
            .host_inner()
            .unregister_buffer_from_the_parent_wide_map(handle_id);
    }
}

pub(crate) fn release_everything_a_torn_down_helper_held(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) {
    for (handle_id, removed_handle) in registry.drain_handles() {
        removed_handle.flag_its_shared_pool_entry_freed_as_soon_as_unheld(sandbox);
        release_surface_share_and_parent_caches_for_handle(sandbox, &handle_id, &removed_handle);
    }
    let (unheld_node_output_pool_slots, node_output_pool_slots_a_reader_holds) = registry
        .node_output_pools()
        .drain_at_the_helpers_teardown(sandbox.host_inner());
    for released_slot in unheld_node_output_pool_slots {
        release_node_output_pool_slot_freed_as_soon_as_unheld(sandbox, released_slot);
    }
    // A node downstream may bind the last frame it read into each draw until
    // a new one comes, from the node's rebuilt helper or none; taking that
    // frame's registration now would fail every draw after this teardown.
    if !node_output_pool_slots_a_reader_holds.is_empty() {
        node_output_pool_slots_a_reader_holds
            .flag_each_shared_pool_entry_freed_as_soon_as_unheld(sandbox);
        sandbox
            .host_inner()
            .slots_outliving_their_producers()
            .keep_until_their_readers_let_go(Box::new(node_output_pool_slots_a_reader_holds));
    }
    release_the_kernels_and_structures_a_torn_down_helper_held(sandbox, registry);
    // A batch answered at its submit and found failed only now, with no later
    // request of the helper to fail, fails the node here. One still running is
    // read at each sweep of the holds until it completes, and fails the node
    // should it fail then.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let _ = registry.read_the_completion_of_each_pass_list_handed_off(sandbox.host_inner());
        registry.keep_reading_the_completion_of_each_pass_list_still_running(sandbox.host_inner());
        *registry.pass_lists_of_the_helper() = super::graphics::PassListsOfOneHelper::default();
        registry
            .frame_programs_of_the_helper()
            .let_go_of_every_program();
    }
    // What the helper's batches of graphics draws read is let go of as soon as
    // their submissions complete, so its slots are not kept for some later batch.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    sandbox
        .host_inner()
        .let_go_of_pass_list_holds_whose_submission_completed();
}

/// Release the acceleration structures, the kernels over its own descriptor
/// rings and the compute kernel registrations a torn-down helper held, without
/// waiting on the GPU: each one that GPU work still running may use is kept
/// until the submissions that used it complete, and let go of then.
fn release_the_kernels_and_structures_a_torn_down_helper_held(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) {
    for acceleration_structure_id in registry.take_acceleration_structures_built_for_the_helper() {
        release_acceleration_structure(sandbox, &acceleration_structure_id);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    registry.let_go_of_every_kernel_over_the_helpers_own_descriptor_rings(sandbox.host_inner());
    let kernel_registrations = registry.take_compute_kernel_registrations_held_for_the_helper();
    release_compute_kernel_registrations(
        sandbox,
        kernel_registrations
            .iter()
            .map(|(kernel_id, registrations)| (kernel_id.as_str(), *registrations)),
    );
}

/// Release a node output pool slot no producer will publish into again,
/// flagging its shared pool entry freed as soon as nothing holds it rather
/// than handed back for reuse.
pub(crate) fn release_node_output_pool_slot_freed_as_soon_as_unheld(
    sandbox: &GpuContextLimitedAccess,
    released_slot: ReleasedNodeOutputPoolSlot,
) {
    released_slot
        .registered_handle
        .flag_its_shared_pool_entry_freed_as_soon_as_unheld(sandbox);
    release_node_output_pool_slot(sandbox, released_slot);
}

pub(crate) fn release_node_output_pool_slot(
    sandbox: &GpuContextLimitedAccess,
    ReleasedNodeOutputPoolSlot {
        pool_slot_key,
        registered_handle,
    }: ReleasedNodeOutputPoolSlot,
) {
    release_surface_share_and_parent_caches_for_handle(sandbox, &pool_slot_key, &registered_handle);
    sandbox.forget_lease_aware_pool_slot(&pool_slot_key);
}

/// Best-effort surface-share release paired with registry eviction, for the
/// handles [`RegisteredHandle::owes_a_surface_share_release`] names.
///
/// The registry drop alone releases the host's strong refcount on the
/// underlying resource, but the surface-share service still holds the
/// surface's handle until `release`. Errors are logged, not returned — the
/// subprocess is not waiting on the service at this point.
#[allow(
    unused_variables,
    reason = "only the Linux and macOS builds release through the surface-share service"
)]
pub(super) fn release_surface_share_surface(
    sandbox: &GpuContextLimitedAccess,
    handle_id: &str,
    removed_handle: &RegisteredHandle,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if removed_handle.owes_a_surface_share_release()
        && let Some(store) = sandbox.surface_store()
        && let Err(e) = store.release(handle_id)
    {
        tracing::debug!(
            "[escalate] surface-share service release for '{}' returned error: {}",
            handle_id,
            e
        );
    }
}
