// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of passes between its submit and its wait, and what it holds for
//! the GPU until its submission completes.
//!
//! A batch's caller hands it everything its submission reads once it is
//! submitted, and it is let go only once the submission has completed, without
//! blocking: after the batch's own wait, at each later batch and at a helper's
//! teardown. So whatever else lets go of those meanwhile, a node stopping or a
//! target resized, none is freed while the GPU still reads it.

mod gpu_times_of_a_pass_list;
mod passes_of_the_run_it_is_for;

pub(crate) use gpu_times_of_a_pass_list::{GpuTimeOfAPass, PassListGpuTimes};

use super::*;

use std::time::{Duration, Instant};

use super::batch_descriptor_sets::LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION;
use super::pass_list_submission::PassListSubmitted;
use super::pass_lowering::{LoweredBoundStorageBuffer, LoweredPass, LoweredPassNamed};
use super::render_graph_compile::RenderGraphCompilesKept;
use super::values_reserved_by_a_pass_list::ReservedAheadOfALoneSubmission;
use super::whether_a_batch_completed::BatchCompletionRead;
use crate::core::context::held_until_queue_submissions_complete::{
    HeldUntilItsQueueSubmissionsComplete, HeldUntilQueueSubmissionsComplete,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, SurfaceCompletionTimeline, a_value_signaled_is_reached,
};
use crate::core::performance_recording::{
    RunGraphicsWorkIsFor, SubmissionForARun, WhetherTheCardTimesASubmission,
};
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::vulkan::rhi::{
    RhiCommandRecorder, the_one_run_this_thread_submits_for,
    timing_this_threads_host_waits_on_gpu_work,
};

/// What one pass list holds, and the submission it waits on.
pub(super) struct PassListHold {
    submission: GpuQueueSubmissionsSnapshot,
    #[allow(
        dead_code,
        reason = "held only so letting go of the hold drops what the batch reads"
    )]
    held: Box<dyn Send>,
}

impl HeldUntilItsQueueSubmissionsComplete for PassListHold {
    fn queue_submissions_to_complete(
        &mut self,
        _device: &GpuDevice,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        Some(self.submission)
    }
}

/// A batch handed off at its submit whose reader went away before reading its
/// completion, read at each sweep of the holds until it completes.
pub(crate) struct PassListWhoseReaderWentAway {
    in_flight: PassListInFlight,
    name_of_the_batch: String,
    tell_its_node_it_failed: super::TellTheNodeItFailed,
}

/// Each batch whose reader went away before reading its completion.
pub(super) type PassListsWhoseReadersWentAway =
    parking_lot::Mutex<Vec<PassListWhoseReaderWentAway>>;

/// What batches of passes hold for the GPU, each until its batch's
/// submission has completed.
pub(super) type PassListHolds = HeldUntilQueueSubmissionsComplete<PassListHold>;

pub(super) fn pass_list_holds(device: Arc<GpuDevice>) -> PassListHolds {
    HeldUntilQueueSubmissionsComplete::new(
        "holds of batches of passes",
        LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION,
        device,
    )
}

/// The surfaces a batch of passes writes: its color and depth targets, the
/// storage images and storage buffers it binds and its copies' destinations;
/// and each storage buffer it binds that carries a completion timeline, read
/// or written, whose timeline the batch signals too, so a rewrite of it
/// outside the engine waits on that timeline for the batch's reads as well
/// as its writes. A surface-export staging copy notes the surface it copies
/// through the same rules, so its readers learn when it is done as a batch's
/// do.
pub(super) struct SurfacesAPassListWrites {
    /// Each written texture's completion timeline, and each bound storage
    /// buffer's, once, and the value the batch's submission signals on it.
    pub(super) completions_signaled: Vec<SurfaceCompletionSignaled>,
    /// Whether the batch writes a surface that carries no completion
    /// timeline, whose readers the engine orders after the write only by the
    /// batch's own wait: a texture that may cross a process on a device that
    /// exports none, a storage buffer carrying no completion timeline that a
    /// dispatch writes or that a draw binds where the buffer may cross a
    /// process and the draw's shaders do not declare it never written, or any
    /// pixel buffer a copy fills. A storage buffer a draw only reads needs no
    /// wait: what rewrites it waits for the batch's read; nor does a pixel
    /// buffer a copy reads, whose write through the helper's own mapping
    /// waits for the batch's read, nor a storage buffer carrying a completion
    /// timeline, whose readers wait on it. A
    /// texture whose memory was handed out as a raw handle is waited on too, as
    /// [`PassListInFlight`] reads once its values are recorded. Any other
    /// texture with a completion timeline needs no wait: a reader whose frame names the value waits for
    /// it, and every other reader checks the texture out, which the engine
    /// answers once the writes submitted to it have completed.
    pub(super) touches_a_surface_ordered_against_others_only_by_its_wait: bool,
    /// Whether a pass of the batch may write a storage buffer carrying a
    /// completion timeline.
    pub(super) writes_a_storage_buffer_carrying_a_completion_timeline: bool,
}

impl SurfacesAPassListWrites {
    /// Whether a value the batch signals on a surface it writes has been
    /// reached, read without blocking.
    pub(super) fn a_write_is_seen_complete(&self) -> Result<bool> {
        a_value_signaled_is_reached(&self.completions_signaled)
    }

    /// What `passes` write, taking the value each written texture's
    /// completion timeline is signaled at. Called under the lock the batch
    /// submits under, right before its submit.
    pub(super) fn of_the_passes(passes: &[LoweredPassNamed]) -> Result<Self> {
        let mut written_textures: Vec<&TextureRegistration> = Vec::new();
        let mut timelines_of_the_storage_buffers_bound: Vec<&Arc<SurfaceCompletionTimeline>> =
            Vec::new();
        let mut writes = Self::of_nothing_yet();
        for named in passes {
            match &named.pass {
                LoweredPass::Raster(raster) => {
                    written_textures.extend(
                        raster
                            .color_targets
                            .iter()
                            .map(|target| &target.registration)
                            .chain(
                                raster
                                    .depth_target
                                    .iter()
                                    .map(|target| &target.registration),
                            )
                            .chain(&raster.storage_images_written),
                    );
                    for bound in &raster.bound_storage_buffers {
                        writes.note_a_bound_storage_buffer(
                            &bound.buffer,
                            bound.written,
                            a_bound_storage_buffer_needs_the_batchs_wait(
                                bound,
                                A_BATCH_ONLY_READING_A_SHARED_STORAGE_BUFFER_RETURNS_AT_ITS_SUBMIT,
                            ),
                            &mut timelines_of_the_storage_buffers_bound,
                        );
                    }
                }
                LoweredPass::Compute(compute) => {
                    for bound in &compute.bindings {
                        match &bound.dispatch_binding.surface_bound_resource {
                            SurfaceBoundKernelBindingResource::StorageImage(registration)
                            | SurfaceBoundKernelBindingResource::SampledTexture(registration)
                                if bound.written =>
                            {
                                written_textures.push(registration);
                            }
                            SurfaceBoundKernelBindingResource::StorageImage(_)
                            | SurfaceBoundKernelBindingResource::SampledTexture(_)
                            | SurfaceBoundKernelBindingResource::AccelerationStructure(_) => {}
                            // A written storage buffer carrying no completion
                            // timeline is read by the CPU or a tensor's
                            // `__dlpack__` as soon as the batch returns; a
                            // geometry buffer only by what the queue runs later.
                            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => writes
                                .note_a_bound_storage_buffer(
                                    buffer,
                                    bound.written,
                                    bound.written && !buffer.is_bound_as_geometry(),
                                    &mut timelines_of_the_storage_buffers_bound,
                                ),
                        }
                    }
                }
                LoweredPass::MipChainFill(fill) => written_textures.push(&fill.registration),
                LoweredPass::Clear(clear) => written_textures.push(&clear.registration),
                // Read by nothing outside the engine's own queue.
                LoweredPass::MeshesBuiltAgain(_) => {}
                // A copy's destination that is no texture is a pixel buffer:
                // a copy refuses a storage buffer on either side when it is
                // resolved. A source pixel buffer is only read.
                LoweredPass::Copy(copy) => match copy.destination_texture() {
                    Some((_, registration)) => written_textures.push(registration),
                    None => {
                        writes.touches_a_surface_ordered_against_others_only_by_its_wait = true;
                    }
                },
            }
        }
        for completion_timeline in timelines_of_the_storage_buffers_bound {
            writes.signal_once(completion_timeline)?;
        }
        for registration in written_textures {
            writes.note_a_written_texture(registration)?;
        }
        Ok(writes)
    }

    /// What a submission touching nothing writes, before each surface it
    /// touches is noted.
    pub(super) fn of_nothing_yet() -> Self {
        Self {
            completions_signaled: Vec::new(),
            touches_a_surface_ordered_against_others_only_by_its_wait: false,
            writes_a_storage_buffer_carrying_a_completion_timeline: false,
        }
    }

    /// Note a texture the submission writes: one carrying a completion
    /// timeline is signaled once, and one another process may import that
    /// carries none is ordered against its readers only by the submission's
    /// wait. Called under the lock every batch submits under.
    pub(super) fn note_a_written_texture(
        &mut self,
        registration: &TextureRegistration,
    ) -> Result<()> {
        match registration.completion_timeline() {
            Some(completion_timeline) => self.signal_once(completion_timeline)?,
            None if registration.may_cross_a_process() => {
                self.touches_a_surface_ordered_against_others_only_by_its_wait = true;
            }
            None => {}
        }
        Ok(())
    }

    /// Note a storage buffer a copy only reads: one carrying a completion
    /// timeline is signaled once, so a rewrite of it outside the engine waits
    /// for the read; any other is ordered against its rewrite only by the
    /// submission's wait, as nothing tracks the copy's read of it. Called under
    /// the lock every batch submits under.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn note_a_storage_buffer_a_copy_reads(
        &mut self,
        buffer: &crate::core::rhi::Buffer,
    ) -> Result<()> {
        match buffer.completion_timeline() {
            Some(completion_timeline) => self.signal_once(completion_timeline)?,
            None => self.touches_a_surface_ordered_against_others_only_by_its_wait = true,
        }
        Ok(())
    }

    /// Note a pixel buffer a copy reads or writes: its write through a
    /// helper's own mapping, and its readers, are ordered against the copy
    /// only by the submission's wait.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn note_a_pixel_buffer_a_copy_touches(&mut self) {
        self.touches_a_surface_ordered_against_others_only_by_its_wait = true;
    }

    /// Whether every reader of what the submission writes is told when it is
    /// done without the submission's own wait: each surface another process
    /// may import that it writes carries a completion timeline the submission
    /// signals, and none was handed out as a raw handle. Read once its values
    /// are recorded, under each timeline's lock, which a raw-handle export
    /// takes to read the latest value once it has marked the texture: an
    /// export marked before this read is seen here, and one marked after it
    /// waits for this value.
    pub(super) fn its_readers_learn_when_it_is_done_without_its_wait(&self) -> bool {
        !self.touches_a_surface_ordered_against_others_only_by_its_wait
            && !self
                .completions_signaled
                .iter()
                .any(|signaled| signaled.completion_timeline.was_exported_as_a_raw_handle())
    }

    /// The value the submission signals on `registration`'s completion
    /// timeline; `None` for a texture it does not signal, or one with no
    /// completion timeline.
    pub(super) fn completion_value_signaled_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        completion_value_among(
            &self.completions_signaled,
            registration.completion_timeline()?,
        )
    }

    /// Note a storage buffer `buffer` a pass binds, `written` where the pass
    /// may write it: one carrying a completion timeline goes to
    /// `timelines_of_the_storage_buffers_bound`, which the batch signals
    /// whether it reads or writes it; one carrying none makes the batch wait
    /// where `needs_the_batchs_wait_without_a_timeline`.
    fn note_a_bound_storage_buffer<'pass>(
        &mut self,
        buffer: &'pass crate::core::rhi::Buffer,
        written: bool,
        needs_the_batchs_wait_without_a_timeline: bool,
        timelines_of_the_storage_buffers_bound: &mut Vec<&'pass Arc<SurfaceCompletionTimeline>>,
    ) {
        match buffer.completion_timeline() {
            Some(completion_timeline) => {
                timelines_of_the_storage_buffers_bound.push(completion_timeline);
                self.writes_a_storage_buffer_carrying_a_completion_timeline |= written;
            }
            None => {
                self.touches_a_surface_ordered_against_others_only_by_its_wait |=
                    needs_the_batchs_wait_without_a_timeline;
            }
        }
    }

    /// Signal `completion_timeline` at the value a write being submitted
    /// takes, unless the batch already signals it.
    fn signal_once(&mut self, completion_timeline: &Arc<SurfaceCompletionTimeline>) -> Result<()> {
        let already_signaled = self
            .completions_signaled
            .iter()
            .any(|signaled| signaled.is_on(completion_timeline));
        if !already_signaled {
            self.completions_signaled.push(SurfaceCompletionSignaled {
                completion_timeline: Arc::clone(completion_timeline),
                value: completion_timeline.value_for_a_write_being_submitted()?,
            });
        }
        Ok(())
    }
}

/// Whether, on the platform `target_os` names as `std::env::consts::OS`
/// does, a batch only reading a storage buffer another process may import
/// is answered at its submit: on Linux and macOS, whose helpers order their
/// rewrites of a tensor after the reads of it.
pub(crate) const fn a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on(
    target_os: &str,
) -> bool {
    matches!(target_os.as_bytes(), b"linux" | b"macos")
}

/// [`a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on`]
/// this platform.
const A_BATCH_ONLY_READING_A_SHARED_STORAGE_BUFFER_RETURNS_AT_ITS_SUBMIT: bool =
    a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on(std::env::consts::OS);

/// Whether a raster pass binding `bound` makes its batch wait before its
/// reply: where the buffer may cross a process and the pass may write it, or
/// where `a_batch_only_reading_one_returns_at_its_submit` is false, as off
/// Linux and macOS.
fn a_bound_storage_buffer_needs_the_batchs_wait(
    bound: &LoweredBoundStorageBuffer,
    a_batch_only_reading_one_returns_at_its_submit: bool,
) -> bool {
    bound.buffer.may_cross_a_process()
        && (bound.written || !a_batch_only_reading_one_returns_at_its_submit)
}

/// The value `completions_signaled` signals on `completion_timeline`; `None`
/// where none of them names it.
fn completion_value_among(
    completions_signaled: &[SurfaceCompletionSignaled],
    completion_timeline: &Arc<SurfaceCompletionTimeline>,
) -> Option<u64> {
    completions_signaled
        .iter()
        .find(|signaled| signaled.is_on(completion_timeline))
        .map(|signaled| signaled.value)
}

/// A batch's recorder, its submission, and when it was handed to the queue.
struct PassListSubmittedThroughARecorder {
    recorder: RhiCommandRecorder,
    submission: GpuQueueSubmissionsSnapshot,
    submitted: PassListSubmitted,
}

/// A batch of passes the queue has taken and nothing has waited on
/// yet, from [`GpuContext::submit_the_lowered_passes`].
///
/// [`GpuContext::wait_for_the_pass_list`] waits on it, and
/// [`GpuContext::read_the_completion_of_a_pass_list`] finds it complete
/// without blocking; either hands its recorder back to the pool. Let go of
/// otherwise, its recorder is held until its submission completes, like what
/// the batch reads.
#[must_use = "a batch in flight is waited on or read complete, or its recorder is held until it completes"]
pub(crate) struct PassListInFlight {
    /// `None` for a batch of nothing, which submits nothing.
    submitted_through: Option<PassListSubmittedThroughARecorder>,
    started: Instant,
    /// The name of each pass the list recorded timed on its own, in its
    /// order.
    names_of_the_timed_passes: Vec<String>,
    /// What each of those draws, as its declaration states it.
    what_the_timed_passes_draw: Vec<Option<Arc<str>>>,
    /// The run the list was submitted for, by a node.
    submitted_for: Option<Box<SubmissionForARun>>,
    holds: Arc<PassListHolds>,
}

impl PassListInFlight {
    /// The queue submission the batch made; `None` for a batch of nothing.
    pub(crate) fn submission(&self) -> Option<GpuQueueSubmissionsSnapshot> {
        self.submitted_through
            .as_ref()
            .map(|submitted_through| submitted_through.submission)
    }

    /// Surface ids of the bound tensors a helper was rewriting when the batch
    /// was submitted; none for a batch of nothing.
    pub(crate) fn tensors_being_rewritten_at_its_submit(&self) -> &[Arc<str>] {
        self.submitted_through
            .as_ref()
            .map_or(&[], |submitted_through| {
                &submitted_through.submitted.tensors_being_rewritten
            })
    }

    /// The value the batch's submission signals on the completion timeline
    /// of each surface it writes; none for a batch of nothing.
    pub(crate) fn completions_signaled(&self) -> &[SurfaceCompletionSignaled] {
        self.submitted_through
            .as_ref()
            .map_or(&[], |submitted_through| {
                &submitted_through.submitted.writes.completions_signaled
            })
    }

    /// The value the batch's submission signals on `registration`'s
    /// completion timeline once its writes of it are done; `None` for a
    /// texture the batch does not write, or one with no completion timeline.
    pub(crate) fn completion_value_signaled_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        self.submitted_through
            .as_ref()?
            .submitted
            .writes
            .completion_value_signaled_for(registration)
    }

    /// Whether a pass of the batch may write a storage buffer carrying a
    /// completion timeline; `false` for a batch of nothing.
    pub(crate) fn writes_a_storage_buffer_carrying_a_completion_timeline(&self) -> bool {
        self.submitted_through
            .as_ref()
            .is_some_and(|submitted_through| {
                submitted_through
                    .submitted
                    .writes
                    .writes_a_storage_buffer_carrying_a_completion_timeline
            })
    }

    /// The value the batch's submission signals on `buffer`'s completion
    /// timeline once its reads and writes of it are done; `None` for a buffer
    /// the batch does not bind, or one with no completion timeline.
    pub(crate) fn completion_value_signaled_for_the_buffer(
        &self,
        buffer: &crate::core::rhi::Buffer,
    ) -> Option<u64> {
        completion_value_among(self.completions_signaled(), buffer.completion_timeline()?)
    }

    /// The batch's submission, when a reader of every picture it writes can
    /// be told when it is done without the batch's own wait: each one another
    /// process may import carries a completion timeline the batch signals,
    /// and none was handed out as a raw handle. `None` for a batch that must
    /// be waited on, or a batch of nothing.
    fn submitted_with_every_picture_carrying_its_completion(&self) -> Option<&PassListSubmitted> {
        self.submitted_through
            .as_ref()
            .map(|submitted_through| &submitted_through.submitted)
            .filter(|submitted| {
                submitted
                    .writes
                    .its_readers_learn_when_it_is_done_without_its_wait()
            })
    }

    /// Hold `what_it_reads` until the batch's submission has completed; a
    /// batch of nothing lets go of it at once.
    pub(crate) fn hold_until_its_submission_completes(&self, what_it_reads: Box<dyn Send>) {
        if let Some(submission) = self.submission() {
            self.holds.hold([PassListHold {
                submission,
                held: what_it_reads,
            }]);
        }
    }
}

impl Drop for PassListInFlight {
    fn drop(&mut self) {
        if let Some(submitted_through) = self.submitted_through.take() {
            self.holds.hold([PassListHold {
                submission: submitted_through.submission,
                held: Box::new(submitted_through.recorder),
            }]);
        }
    }
}

/// How a pass list was handed to its readers, from
/// [`GpuContext::hand_off_the_pass_list`].
pub(crate) enum PassListHandedOff {
    /// At its submit: [`GpuContext::read_the_completion_of_a_pass_list`]
    /// reads its GPU times off `in_flight` once its submission completes.
    AtItsSubmit {
        times: PassListTimes,
        in_flight: PassListInFlight,
    },
    /// Once its submission completed, waited on because a surface it writes
    /// that another process may import carries no completion timeline.
    OnceItsSubmissionCompleted {
        times: PassListTimes,
        gpu_times: PassListGpuTimes,
    },
}

/// What reading a batch's completion found, from
/// [`GpuContext::read_the_completion_of_a_pass_list`].
pub(crate) enum PassListCompletionRead {
    Completed(PassListGpuTimes),
    StillRunning(PassListInFlight),
}

impl GpuContext {
    /// Record every pass of `passes` into one command buffer and submit it
    /// once, without waiting on it: the caller hands the batch what its
    /// submission reads through
    /// [`PassListInFlight::hold_until_its_submission_completes`], then
    /// waits through [`Self::wait_for_the_pass_list`]. A pass reads what
    /// a pass before it wrote. Lets go first of every earlier batch's holds
    /// whose submission has completed, without blocking.
    ///
    /// Each raster and compute pass's bound textures and buffers are
    /// barriered into the layout their descriptors require, and each
    /// attachment enters its pass behind a barrier on every prior stage and
    /// write. Layouts are tracked by image as the recording proceeds, so two
    /// passes over one image must hold that one image: a surface imported from
    /// another process is bound once per pass list, since each import is a
    /// fresh image.
    ///
    /// A raster or compute pass's bindings are staged on its own lowered
    /// value, and the kernel cache hands one kernel to every caller
    /// registering the same shaders, so each such pass records through a slot
    /// of its kernel's descriptor ring no running submission records through
    /// and no earlier pass of the list took, picked, recorded and submitted
    /// under one lock shared by every kernel, and waited for with the lock let
    /// go when its kernel has none. A list running one kernel in more passes
    /// than its ring holds is refused, naming the pass. A list of a retained
    /// program is planned through the compiles it keeps, `compiles_kept`.
    #[tracing::instrument(level = "trace", skip_all, fields(passes = passes.len()))]
    pub(crate) fn submit_the_lowered_passes(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> Result<PassListInFlight> {
        self.submit_the_lowered_passes_past_what_is_reserved(
            passes,
            compiles_kept,
            the_one_run_this_thread_submits_for().map(RunGraphicsWorkIsFor::about_to_submit),
            ReservedAheadOfALoneSubmission::default(),
        )
    }

    /// [`Self::submit_the_lowered_passes`] of a list left out of its
    /// compile's submission, made for the run `submitted_for`, whose compile
    /// and itself reserved `reserved`.
    pub(super) fn submit_the_lowered_passes_past_what_is_reserved(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        submitted_for: Option<SubmissionForARun>,
        reserved: ReservedAheadOfALoneSubmission<'_>,
    ) -> Result<PassListInFlight> {
        self.let_go_of_pass_list_holds_whose_submission_completed();
        let started = Instant::now();
        if passes.is_empty() {
            return Ok(self.pass_list_in_flight(passes, started, None, None));
        }
        Self::refuse_a_kernel_run_past_its_ring(passes)?;

        let graphics_work = submitted_for
            .as_ref()
            .map(SubmissionForARun::graphics_work)
            .unwrap_or_default();
        let mut recorder =
            self.an_idle_recorder_for_a_pass_list_submitted_alone(passes, graphics_work)?;
        match self.record_and_submit_the_passes(&mut recorder, passes, compiles_kept, reserved) {
            Ok(submitted) => Ok(self.pass_list_in_flight(
                passes,
                started,
                submitted_for,
                Some((recorder, submitted)),
            )),
            // Nothing was submitted, so the recorder is free for the next batch.
            Err(refusal) => {
                self.hand_a_pass_list_recorder_that_submitted_nothing_back(recorder);
                Err(refusal)
            }
        }
    }

    /// The list of `passes`, started at `started` for the run `submitted_for`, in flight: submitted
    /// through `submitted_through`'s recorder, as it says, or a list of
    /// nothing where it is `None`.
    pub(super) fn pass_list_in_flight(
        &self,
        passes: &[LoweredPassNamed],
        started: Instant,
        submitted_for: Option<SubmissionForARun>,
        submitted_through: Option<(RhiCommandRecorder, PassListSubmitted)>,
    ) -> PassListInFlight {
        let the_card_times_it = match &submitted_through {
            Some((recorder, submitted))
                if !submitted.timed_passes_in_the_order_marked.is_empty() =>
            {
                if recorder
                    .host_inner()
                    .tells_when_its_submissions_ran_on_the_machines_clock()
                {
                    WhetherTheCardTimesASubmission::ItDoes
                } else {
                    WhetherTheCardTimesASubmission::ItCannot
                }
            }
            _ => WhetherTheCardTimesASubmission::ThereIsNothingToTime,
        };
        PassListInFlight {
            submitted_through: submitted_through.map(|(mut recorder, submitted)| {
                let submission = GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(
                    recorder.latest_submission(),
                );
                PassListSubmittedThroughARecorder {
                    recorder,
                    submission,
                    submitted,
                }
            }),
            started,
            names_of_the_timed_passes: passes
                .iter()
                .filter(|named| named.pass.is_timed_on_its_own())
                .map(|named| named.name.clone())
                .collect(),
            what_the_timed_passes_draw: passes
                .iter()
                .filter(|named| named.pass.is_timed_on_its_own())
                .map(|named| named.draws.clone())
                .collect(),
            submitted_for: submitted_for.map(|run| Box::new(run.submitted(the_card_times_it))),
            holds: Arc::clone(&self.pass_list_holds),
        }
    }

    /// Wait at most [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`] for
    /// `in_flight`'s submission to complete, then read its GPU times, hand its
    /// recorder back to the pool and let go of every hold whose submission has
    /// completed, its own among them. A wait that runs out is refused by name,
    /// and the recorder is held until the submission completes.
    ///
    /// Answers how long the CPU took up to the submission and how long it then
    /// waited on the GPU, as [`PassListTimes`] says, and how long the GPU
    /// spent on the batch, as [`PassListGpuTimes`] says.
    #[tracing::instrument(level = "trace", skip_all, fields(timed_passes = in_flight.names_of_the_timed_passes.len()))]
    pub(crate) fn wait_for_the_pass_list(
        &self,
        mut in_flight: PassListInFlight,
    ) -> Result<(PassListTimes, PassListGpuTimes)> {
        let Some(submitted_through) = in_flight.submitted_through.take() else {
            return Ok((
                PassListTimes {
                    cpu_time_until_the_submit: Duration::ZERO,
                    gpu_wait: Duration::ZERO,
                    blocked_on_the_gpu: Duration::ZERO,
                },
                PassListGpuTimes::of_a_batch_of_nothing(),
            ));
        };
        let (waited, blocked_on_the_gpu) = timing_this_threads_host_waits_on_gpu_work(|| {
            self.wait_for_a_batchs_submission_before(
                &submitted_through.submission,
                "a batch of passes",
                &self.begin_a_wait_on_a_batchs_submission(),
            )
        });
        if let Err(refusal) = waited {
            // Handed back, so the recorder is held until the submission completes.
            in_flight.submitted_through = Some(submitted_through);
            return Err(refusal);
        }
        let PassListSubmittedThroughARecorder {
            mut recorder,
            submitted,
            ..
        } = submitted_through;
        // Up to the submit is the CPU's own cost of the batch. The wait is the
        // GPU's own execution plus whatever is not: the submit, the queue ahead
        // of it and waking this thread. The GPU's part is read from the
        // recording's own timestamps, so the three are reported apart. An idle
        // GPU clocks down, so a short batch's execution stretches with the
        // clock and not with what it draws; a wait close to its execution is
        // that, not a stall.
        let gpu_times = in_flight.gpu_times_read_off(&mut recorder, &submitted);
        let times = PassListTimes {
            cpu_time_until_the_submit: submitted.submitting.duration_since(in_flight.started),
            gpu_wait: submitted.submitting.elapsed(),
            blocked_on_the_gpu,
        };
        self.hand_a_pass_list_recorder_whose_submission_completed_back(recorder);
        self.let_go_of_pass_list_holds_whose_submission_completed();
        tracing::debug!(
            rhi_op = "wait_for_the_pass_list",
            timed_passes = in_flight.names_of_the_timed_passes.len(),
            before_the_wait_ms = times.cpu_time_until_the_submit.as_secs_f64() * 1000.0,
            waited_ms = times.gpu_wait.as_secs_f64() * 1000.0,
            gpu_execution_ms = gpu_times
                .gpu_execution
                .map(|gpu| gpu.as_secs_f64() * 1000.0),
            "GpuContext::wait_for_the_pass_list — one submission, one wait"
        );
        Ok((times, gpu_times))
    }

    /// Hand off what `in_flight` writes to its readers.
    ///
    /// Where every surface another process may import that it writes carries a
    /// completion timeline the batch signals, this returns at the batch's submit
    /// without waiting on the GPU, and the batch's GPU times are read once its
    /// submission completes, through [`Self::read_the_completion_of_a_pass_list`];
    /// on macOS it still waits on the host, at most
    /// [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`], for every write submitted to each
    /// picture. A batch is waited on, as [`Self::wait_for_the_pass_list`] does,
    /// where nothing else tells its readers when it ran: a draw of it binds a
    /// storage buffer another process may import that carries no completion
    /// timeline and that its shaders do not declare never written, a dispatch
    /// of it writes a storage buffer carrying no completion timeline, it copies
    /// into a pixel buffer, writes a texture another process may import that
    /// carries no completion timeline, as on a device that exports none, or
    /// writes a texture whose memory was handed out as a raw handle.
    #[tracing::instrument(level = "trace", skip_all, fields(timed_passes = in_flight.names_of_the_timed_passes.len()))]
    pub(crate) fn hand_off_the_pass_list(
        &self,
        in_flight: PassListInFlight,
    ) -> Result<PassListHandedOff> {
        let Some(submitted) = in_flight.submitted_with_every_picture_carrying_its_completion()
        else {
            return self
                .wait_for_the_pass_list(in_flight)
                .map(
                    |(times, gpu_times)| PassListHandedOff::OnceItsSubmissionCompleted {
                        times,
                        gpu_times,
                    },
                );
        };
        let (waited, blocked_on_the_gpu) =
            timing_this_threads_host_waits_on_gpu_work(|| -> Result<()> {
                #[cfg(target_os = "macos")]
                for signaled in &submitted.writes.completions_signaled {
                    signaled
                        .completion_timeline
                        .wait_for_every_submitted_write_at_most(
                            LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION,
                        )?;
                }
                Ok(())
            });
        waited?;
        let times = PassListTimes {
            cpu_time_until_the_submit: submitted.submitting.duration_since(in_flight.started),
            gpu_wait: submitted.submitting.elapsed(),
            blocked_on_the_gpu,
        };
        tracing::debug!(
            rhi_op = "hand_off_the_pass_list",
            timed_passes = in_flight.names_of_the_timed_passes.len(),
            completions_signaled = submitted.writes.completions_signaled.len(),
            "GpuContext::hand_off_the_pass_list — handed off at its submit"
        );
        Ok(PassListHandedOff::AtItsSubmit { times, in_flight })
    }

    /// Whether `in_flight`'s submission has completed, read without blocking
    /// as [`Self::whether_a_pass_list_completed`] reads it: once it has, its
    /// GPU times, with its recorder handed back to the pool and every hold
    /// whose submission completed let go of; until then, the batch handed
    /// back. A read that fails, as on a lost device, and a batch taken for a
    /// hung GPU are each refused by name, and the batch's recorder is held
    /// until its submission completes.
    #[tracing::instrument(level = "trace", skip_all, fields(timed_passes = in_flight.names_of_the_timed_passes.len()))]
    pub(crate) fn read_the_completion_of_a_pass_list(
        &self,
        mut in_flight: PassListInFlight,
    ) -> Result<PassListCompletionRead> {
        let Some(submitted_through) = in_flight.submitted_through.take() else {
            return Ok(PassListCompletionRead::Completed(
                PassListGpuTimes::of_a_batch_of_nothing(),
            ));
        };
        let completed = self.whether_a_pass_list_completed(&submitted_through);
        let PassListSubmittedThroughARecorder {
            mut recorder,
            submitted,
            ..
        } = match completed {
            Ok(true) => submitted_through,
            Ok(false) => {
                in_flight.submitted_through = Some(submitted_through);
                return Ok(PassListCompletionRead::StillRunning(in_flight));
            }
            Err(refusal) => {
                // Handed back, so the recorder is held until the submission completes.
                in_flight.submitted_through = Some(submitted_through);
                return Err(refusal);
            }
        };
        let gpu_times = in_flight.gpu_times_read_off(&mut recorder, &submitted);
        self.hand_a_pass_list_recorder_whose_submission_completed_back(recorder);
        self.let_go_of_pass_list_holds_whose_submission_completed();
        Ok(PassListCompletionRead::Completed(gpu_times))
    }

    /// Whether the submission of `submitted_through` has completed, read
    /// without blocking as [`Self::whether_a_batch_completed`] reads it: only
    /// once its queue value is reached, since its recorder and its GPU times
    /// are read off and let go of then. A batch whose writes are seen
    /// complete while its queue value lands is not yet completed, and is not
    /// taken for hung. Refused by name when a read fails, or when it is taken
    /// for a hung GPU.
    fn whether_a_pass_list_completed(
        &self,
        submitted_through: &PassListSubmittedThroughARecorder,
    ) -> Result<bool> {
        let submitted = &submitted_through.submitted;
        let read = self.whether_a_batch_completed(
            &submitted_through.submission,
            submitted.submitting,
            || submitted.writes.a_write_is_seen_complete(),
            || "a pass list".to_string(),
        )?;
        Ok(read == BatchCompletionRead::Completed)
    }

    /// Run `run_once_submitted` on the submitting thread once the next batch
    /// of graphics draws is submitted, before it records its completion
    /// values and the layouts it leaves.
    #[cfg(test)]
    pub(crate) fn run_once_the_next_pass_list_is_submitted(
        &self,
        run_once_submitted: impl FnOnce() + Send + 'static,
    ) {
        *self.pass_list_submitted_hook.lock() = Some(Box::new(run_once_submitted));
    }

    /// Hold `held_until_it_completes`, what a submission reads or writes,
    /// until `submission` has completed, among the holds of batches of passes,
    /// so it is let go of as theirs are.
    pub(crate) fn hold_until_the_submission_completes(
        &self,
        submission: GpuQueueSubmissionsSnapshot,
        held_until_it_completes: Box<dyn Send>,
    ) {
        self.pass_list_holds.hold([PassListHold {
            submission,
            held: held_until_it_completes,
        }]);
    }

    /// Let go of every hold of a batch of passes whose submission has
    /// completed, without blocking, reading first the completion of each batch
    /// whose reader went away.
    pub(crate) fn let_go_of_pass_list_holds_whose_submission_completed(&self) {
        self.read_the_completion_of_each_pass_list_whose_reader_went_away();
        self.pass_list_holds.let_go_of_the_completed(usize::MAX);
    }

    /// Keep reading whether `in_flight`, named `name_of_the_batch`, has
    /// completed once its reader went away, at each sweep of the holds and
    /// without blocking, as [`Self::read_the_completion_of_a_pass_list`] reads
    /// it: a batch that fails on the GPU, or is taken for a hung GPU, is told
    /// to `tell_its_node_it_failed`, once.
    pub(crate) fn keep_reading_the_completion_of_a_pass_list_whose_reader_went_away(
        &self,
        in_flight: PassListInFlight,
        name_of_the_batch: String,
        tell_its_node_it_failed: super::TellTheNodeItFailed,
    ) {
        if in_flight.submitted_through.is_none() {
            return;
        }
        self.pass_lists_whose_readers_went_away
            .lock()
            .push(PassListWhoseReaderWentAway {
                in_flight,
                name_of_the_batch,
                tell_its_node_it_failed,
            });
    }

    /// Read, without blocking, whether each batch whose reader went away has
    /// completed; one that has, or that failed and is told to its node, is
    /// let go of, its recorder held until its submission completes.
    fn read_the_completion_of_each_pass_list_whose_reader_went_away(&self) {
        let read_now = std::mem::take(&mut *self.pass_lists_whose_readers_went_away.lock());
        if read_now.is_empty() {
            return;
        }
        let mut still_running = Vec::with_capacity(read_now.len());
        for mut whose_reader_went_away in read_now {
            let Some(submitted_through) = &whose_reader_went_away.in_flight.submitted_through
            else {
                continue;
            };
            match self.whether_a_pass_list_completed(submitted_through) {
                Ok(true) => {
                    if let Some(submitted_for) =
                        whose_reader_went_away.in_flight.submitted_for.take()
                    {
                        passes_of_the_run_it_is_for::record_the_passes_of_a_list(
                            *submitted_for,
                            &whose_reader_went_away.in_flight.names_of_the_timed_passes,
                            &whose_reader_went_away.in_flight.what_the_timed_passes_draw,
                            &submitted_through.recorder,
                            &submitted_through.submitted,
                        );
                    }
                }
                Ok(false) => still_running.push(whose_reader_went_away),
                Err(failed_on_the_gpu) => {
                    (whose_reader_went_away.tell_its_node_it_failed)(format!(
                        "{}, answered once the GPU had it, did not complete: {failed_on_the_gpu}",
                        whose_reader_went_away.name_of_the_batch
                    ))
                }
            }
        }
        self.pass_lists_whose_readers_went_away
            .lock()
            .extend(still_running);
    }

    /// How many batches whose reader went away are still read at each sweep.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn pass_lists_whose_readers_went_away_still_read(&self) -> usize {
        self.pass_lists_whose_readers_went_away.lock().len()
    }

    /// How many holds of batches of passes wait for their submission
    /// to complete.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn pass_list_holds_awaiting_their_submissions(&self) -> usize {
        self.pass_list_holds.count()
    }

    /// Block at most `longest_wait` for the submissions naming every hold of
    /// this context's batches, none of another context's, then let go of the
    /// completed ones; answers how many are still held.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn let_go_of_the_pass_list_holds_once_their_submissions_complete(
        &self,
        longest_wait: std::time::Duration,
    ) -> usize {
        self.pass_list_holds
            .wait_at_most_for_every_one(longest_wait);
        self.let_go_of_pass_list_holds_whose_submission_completed();
        self.pass_list_holds.count()
    }
}

#[cfg(test)]
mod tests;
