// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of graphics draws between its submit and its wait, and what it
//! holds for the GPU until its submission completes.
//!
//! A batch's caller hands it everything its submission reads once it is
//! submitted, and it is let go only once the submission has completed, without
//! blocking: after the batch's own wait, at each later batch and at a helper's
//! teardown. So whatever else lets go of those meanwhile, a node stopping or a
//! target resized, none is freed while the GPU still reads it.

use super::*;

use std::time::{Duration, Instant};

use super::batch_descriptor_sets::LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION;
use super::graphics_draw_batches::GraphicsBatchSubmitted;
use crate::core::context::held_until_queue_submissions_complete::{
    HeldUntilItsQueueSubmissionsComplete, HeldUntilQueueSubmissionsComplete,
};
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionSignaled;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::vulkan::rhi::RhiCommandRecorder;

/// What one batch of graphics draws holds, and the submission it waits on.
pub(super) struct GraphicsBatchHold {
    submission: GpuQueueSubmissionsSnapshot,
    #[allow(
        dead_code,
        reason = "held only so letting go of the hold drops what the batch reads"
    )]
    held: Box<dyn Send>,
}

impl HeldUntilItsQueueSubmissionsComplete for GraphicsBatchHold {
    fn queue_submissions_to_complete(
        &mut self,
        _device: &GpuDevice,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        Some(self.submission)
    }
}

/// What batches of graphics draws hold for the GPU, each until its batch's
/// submission has completed.
pub(super) type GraphicsBatchHolds = HeldUntilQueueSubmissionsComplete<GraphicsBatchHold>;

pub(super) fn graphics_batch_holds(device: Arc<GpuDevice>) -> GraphicsBatchHolds {
    HeldUntilQueueSubmissionsComplete::new(
        "holds of batches of graphics draws",
        LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION,
        device,
    )
}

/// The surfaces a batch of graphics draws writes: its color targets, the
/// storage images and storage buffers it binds and its copies' destinations.
pub(super) struct SurfacesAGraphicsBatchWrites {
    /// Each written texture's completion timeline, once, and the value the
    /// batch's submission signals on it.
    pub(super) completions_signaled: Vec<SurfaceCompletionSignaled>,
    /// Whether the batch writes a surface another process may import that
    /// carries no completion timeline, whose readers the engine orders after
    /// the write only by the batch's own wait: a texture that may cross a
    /// process on a device that exports none, a storage buffer a draw binds
    /// that may cross a process, or any pixel buffer a copy fills. A texture
    /// whose memory was handed out as a raw handle is waited on too, as
    /// [`GraphicsBatchInFlight`] reads once its values are recorded. Any other
    /// texture with a completion timeline needs no wait: a reader whose frame names the value waits for
    /// it, and every other reader checks the texture out, which the engine
    /// answers once the writes submitted to it have completed.
    pub(super) writes_a_surface_another_process_reads_with_no_completion_timeline: bool,
}

impl SurfacesAGraphicsBatchWrites {
    /// What `copies_before`, `batch` and `copies_after` write, taking the
    /// value each written texture's completion timeline is signaled at. Called
    /// under the lock the batch submits under, right before its submit.
    pub(super) fn of_the_batch(
        copies_before: &[ResolvedSurfaceCopy<'_>],
        batch: &[BatchedGraphicsKernelDraw],
        copies_after: &[ResolvedSurfaceCopy<'_>],
    ) -> Result<Self> {
        let written_by_the_draws = batch.iter().flat_map(|draw| {
            draw.color_targets
                .iter()
                .chain(&draw.depth_target)
                .map(|target| &target.registration)
                .chain(draw.bindings.iter().filter_map(|binding| {
                    match &binding.surface_bound_resource {
                        SurfaceBoundKernelBindingResource::StorageImage(registration) => {
                            Some(registration)
                        }
                        SurfaceBoundKernelBindingResource::SampledTexture(_)
                        | SurfaceBoundKernelBindingResource::StorageBuffer(_) => None,
                    }
                }))
        });
        let written_by_the_copies = copies_before
            .iter()
            .chain(copies_after)
            .filter_map(ResolvedSurfaceCopy::destination_texture)
            .map(|(_, registration)| registration);
        let writes_a_storage_buffer_another_process_reads = batch.iter().any(|draw| {
            draw.bindings.iter().any(|binding| {
                binding
                    .surface_bound_resource
                    .storage_buffer()
                    .is_some_and(crate::core::rhi::Buffer::may_cross_a_process)
            })
        });
        // A copy's destination that is no texture is a pixel buffer: a copy
        // refuses a storage buffer on either side when it is resolved.
        let copies_into_a_pixel_buffer = copies_before
            .iter()
            .chain(copies_after)
            .any(|copy| copy.destination_texture().is_none());
        let mut writes = Self {
            completions_signaled: Vec::new(),
            writes_a_surface_another_process_reads_with_no_completion_timeline:
                writes_a_storage_buffer_another_process_reads || copies_into_a_pixel_buffer,
        };
        for registration in written_by_the_draws.chain(written_by_the_copies) {
            match registration.completion_timeline() {
                Some(completion_timeline) => {
                    let already_signaled = writes.completions_signaled.iter().any(|signaled| {
                        Arc::ptr_eq(&signaled.completion_timeline, completion_timeline)
                    });
                    if !already_signaled {
                        writes.completions_signaled.push(SurfaceCompletionSignaled {
                            completion_timeline: Arc::clone(completion_timeline),
                            value: completion_timeline.value_for_a_write_being_submitted()?,
                        });
                    }
                }
                None if registration.may_cross_a_process() => {
                    writes.writes_a_surface_another_process_reads_with_no_completion_timeline =
                        true;
                }
                None => {}
            }
        }
        Ok(writes)
    }
}

/// A batch's recorder, its submission, and when it was handed to the queue.
struct GraphicsBatchSubmittedThroughARecorder {
    recorder: RhiCommandRecorder,
    submission: GpuQueueSubmissionsSnapshot,
    submitted: GraphicsBatchSubmitted,
}

/// A batch of graphics draws the queue has taken and nothing has waited on
/// yet, from [`GpuContext::submit_graphics_kernel_batch_with_copies`].
///
/// [`GpuContext::wait_for_the_graphics_batch`] waits on it, and
/// [`GpuContext::read_the_completion_of_a_graphics_batch`] finds it complete
/// without blocking; either hands its recorder back to the pool. Let go of
/// otherwise, its recorder is held until its submission completes, like what
/// the batch reads.
#[must_use = "a batch in flight is waited on or read complete, or its recorder is held until it completes"]
pub(crate) struct GraphicsBatchInFlight {
    /// `None` for a batch of nothing, which submits nothing.
    submitted_through: Option<GraphicsBatchSubmittedThroughARecorder>,
    started: Instant,
    draw_count: usize,
    holds: Arc<GraphicsBatchHolds>,
}

impl GraphicsBatchInFlight {
    /// The queue submission the batch made; `None` for a batch of nothing.
    pub(crate) fn submission(&self) -> Option<GpuQueueSubmissionsSnapshot> {
        self.submitted_through
            .as_ref()
            .map(|submitted_through| submitted_through.submission)
    }

    /// The value the batch's submission signals on `registration`'s
    /// completion timeline once its writes of it are done; `None` for a
    /// texture the batch does not write, or one with no completion timeline.
    pub(crate) fn completion_value_signaled_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        let completion_timeline = registration.completion_timeline()?;
        self.submitted_through
            .as_ref()?
            .submitted
            .writes
            .completions_signaled
            .iter()
            .find(|signaled| Arc::ptr_eq(&signaled.completion_timeline, completion_timeline))
            .map(|signaled| signaled.value)
    }

    /// The batch's submission, when a reader of every picture it writes can
    /// be told when it is done without the batch's own wait: each one another
    /// process may import carries a completion timeline the batch signals,
    /// and none was handed out as a raw handle. `None` for a batch that must
    /// be waited on, or a batch of nothing.
    fn submitted_with_every_picture_carrying_its_completion(
        &self,
    ) -> Option<&GraphicsBatchSubmitted> {
        // Read after the batch recorded its completion values under each
        // timeline's lock, which a raw-handle export takes to read the latest
        // value once it has marked the texture: an export marked before this
        // read is seen here, and one marked after it waits for this value.
        self.submitted_through
            .as_ref()
            .map(|submitted_through| &submitted_through.submitted)
            .filter(|submitted| {
                !submitted
                    .writes
                    .writes_a_surface_another_process_reads_with_no_completion_timeline
                    && !submitted
                        .writes
                        .completions_signaled
                        .iter()
                        .any(|signaled| signaled.completion_timeline.was_exported_as_a_raw_handle())
            })
    }

    /// Hold `what_it_reads` until the batch's submission has completed; a
    /// batch of nothing lets go of it at once.
    pub(crate) fn hold_until_its_submission_completes(&self, what_it_reads: Box<dyn Send>) {
        if let Some(submission) = self.submission() {
            self.holds.hold([GraphicsBatchHold {
                submission,
                held: what_it_reads,
            }]);
        }
    }
}

impl Drop for GraphicsBatchInFlight {
    fn drop(&mut self) {
        if let Some(submitted_through) = self.submitted_through.take() {
            self.holds.hold([GraphicsBatchHold {
                submission: submitted_through.submission,
                held: Box::new(submitted_through.recorder),
            }]);
        }
    }
}

/// How a batch of graphics draws was handed to its readers, from
/// [`GpuContext::hand_off_the_graphics_batch`].
pub(crate) enum GraphicsBatchHandedOff {
    /// At its submit: [`GpuContext::read_the_completion_of_a_graphics_batch`]
    /// reads its GPU times off `in_flight` once its submission completes.
    AtItsSubmit {
        times: GraphicsBatchTimes,
        in_flight: GraphicsBatchInFlight,
    },
    /// Once its submission completed, waited on because a surface it writes
    /// that another process may import carries no completion timeline.
    OnceItsSubmissionCompleted {
        times: GraphicsBatchTimes,
        gpu_times: GraphicsBatchGpuTimes,
    },
}

/// What reading a batch's completion found, from
/// [`GpuContext::read_the_completion_of_a_graphics_batch`].
pub(crate) enum GraphicsBatchCompletionRead {
    Completed(GraphicsBatchGpuTimes),
    StillRunning(GraphicsBatchInFlight),
}

/// How long the GPU spent on a completed batch of graphics draws.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GraphicsBatchGpuTimes {
    /// How long the GPU spent on each draw, in the batch's order, read from a
    /// timestamp the recording writes after each: from the previous draw
    /// finishing, or the recording starting, to this one finishing, so a
    /// draw's barriers count as its own. `None` when the queue writes no
    /// timestamps, or the batch holds more draws than a recording marks.
    pub(crate) gpu_time_of_each_draw: Option<Vec<Duration>>,
    /// How long the GPU spent on the batch's whole submission, from its
    /// recording's first timestamp to its last. `None` when the queue writes
    /// no timestamps.
    pub(crate) gpu_execution: Option<Duration>,
}

impl GraphicsBatchGpuTimes {
    fn of_a_batch_of_nothing() -> Self {
        Self {
            gpu_time_of_each_draw: Some(Vec::new()),
            gpu_execution: Some(Duration::ZERO),
        }
    }

    /// The times the completed recording of `submitted` wrote on `recorder`.
    fn read_off_the_recorder(
        recorder: &mut RhiCommandRecorder,
        submitted: &GraphicsBatchSubmitted,
        draw_count: usize,
    ) -> Self {
        Self {
            gpu_time_of_each_draw: recorder
                .gpu_times_between_the_latest_submissions_marks()
                .map(|mut times| {
                    if submitted.copies_before_are_timed_apart && !times.is_empty() {
                        times.remove(0);
                    }
                    times
                })
                .filter(|times| times.len() == draw_count),
            gpu_execution: recorder.gpu_time_of_the_latest_submission(),
        }
    }
}

impl GpuContext {
    /// Record `copies_before`, every draw in `batch` and `copies_after` into
    /// one command buffer and submit it once, without waiting on it: the
    /// caller hands the batch what its submission reads through
    /// [`GraphicsBatchInFlight::hold_until_its_submission_completes`], then
    /// waits through [`Self::wait_for_the_graphics_batch`]. A draw reads what
    /// a copy before it wrote, and a copy after the draws reads what they
    /// left. Lets go first of every earlier batch's holds whose submission has
    /// completed, without blocking.
    ///
    /// Each draw's bound textures are barriered into the layout their
    /// descriptors require, and each attachment enters its pass behind a
    /// barrier on every prior stage and write. Layouts are tracked by image as
    /// the recording proceeds, so two draws over one image must hold that one
    /// image: a surface imported from another process is resolved once per
    /// batch, since each import is a fresh image.
    ///
    /// A graphics kernel stages each draw's bindings on itself, in a slot of
    /// its descriptor-set ring, and the kernel cache hands one kernel to every
    /// helper registering the same shaders. So a batch stages, records and
    /// submits under one lock, and draws each draw through a slot of its kernel
    /// no running submission draws through and no earlier draw of the batch
    /// took, waiting with the lock let go when its kernel has none. Each draw
    /// names a distinct `frame_index` below its kernel's ring; a batch drawing
    /// one kernel twice under one `frame_index`, or past its ring, is refused
    /// by name.
    #[tracing::instrument(level = "trace", skip_all, fields(draws = batch.len()))]
    pub(crate) fn submit_graphics_kernel_batch_with_copies(
        &self,
        copies_before: &[ResolvedSurfaceCopy<'_>],
        batch: &[BatchedGraphicsKernelDraw],
        copies_after: &[ResolvedSurfaceCopy<'_>],
    ) -> Result<GraphicsBatchInFlight> {
        self.let_go_of_graphics_batch_holds_whose_submission_completed();
        let started = Instant::now();
        let in_flight = |submitted_through| GraphicsBatchInFlight {
            submitted_through,
            started,
            draw_count: batch.len(),
            holds: Arc::clone(&self.graphics_batch_holds),
        };
        if copies_before.is_empty() && batch.is_empty() && copies_after.is_empty() {
            return Ok(in_flight(None));
        }
        Self::refuse_a_kernel_drawn_twice_through_one_slot(batch)?;

        let idle_recorder = self.idle_graphics_draw_recorders.lock().pop();
        let mut recorder = match idle_recorder {
            Some(recorder) => recorder,
            None => {
                let mut recorder = self.create_command_recorder("batched_graphics_draw")?;
                recorder.time_each_recording_on_the_gpu()?;
                recorder
            }
        };
        match self.record_and_submit_graphics_kernel_batch(
            &mut recorder,
            copies_before,
            batch,
            copies_after,
        ) {
            Ok(submitted) => {
                let submission = GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(
                    recorder.latest_submission(),
                );
                Ok(in_flight(Some(GraphicsBatchSubmittedThroughARecorder {
                    recorder,
                    submission,
                    submitted,
                })))
            }
            // Nothing was submitted, so the recorder is free for the next batch.
            Err(refusal) => {
                self.idle_graphics_draw_recorders.lock().push(recorder);
                Err(refusal)
            }
        }
    }

    /// Wait at most [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`] for
    /// `in_flight`'s submission to complete, then read its GPU times, hand its
    /// recorder back to the pool and let go of every hold whose submission has
    /// completed, its own among them. A wait that runs out is refused by name,
    /// and the recorder is held until the submission completes.
    ///
    /// Answers how long the CPU took up to the submission and how long it then
    /// waited on the GPU, as [`GraphicsBatchTimes`] says, and how long the GPU
    /// spent on the batch, as [`GraphicsBatchGpuTimes`] says.
    #[tracing::instrument(level = "trace", skip_all, fields(draws = in_flight.draw_count))]
    pub(crate) fn wait_for_the_graphics_batch(
        &self,
        mut in_flight: GraphicsBatchInFlight,
    ) -> Result<(GraphicsBatchTimes, GraphicsBatchGpuTimes)> {
        let Some(submitted_through) = in_flight.submitted_through.take() else {
            return Ok((
                GraphicsBatchTimes {
                    cpu_time_until_the_submit: Duration::ZERO,
                    gpu_wait: Duration::ZERO,
                },
                GraphicsBatchGpuTimes::of_a_batch_of_nothing(),
            ));
        };
        if let Err(refusal) = self.wait_for_a_batchs_submission_before(
            &submitted_through.submission,
            "a batch of graphics draws",
            Instant::now(),
        ) {
            // Handed back, so the recorder is held until the submission completes.
            in_flight.submitted_through = Some(submitted_through);
            return Err(refusal);
        }
        let GraphicsBatchSubmittedThroughARecorder {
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
        let gpu_times = GraphicsBatchGpuTimes::read_off_the_recorder(
            &mut recorder,
            &submitted,
            in_flight.draw_count,
        );
        let times = GraphicsBatchTimes {
            cpu_time_until_the_submit: submitted.submitting.duration_since(in_flight.started),
            gpu_wait: submitted.submitting.elapsed(),
        };
        self.idle_graphics_draw_recorders.lock().push(recorder);
        self.let_go_of_graphics_batch_holds_whose_submission_completed();
        tracing::debug!(
            rhi_op = "wait_for_the_graphics_batch",
            draws = in_flight.draw_count,
            before_the_wait_ms = times.cpu_time_until_the_submit.as_secs_f64() * 1000.0,
            waited_ms = times.gpu_wait.as_secs_f64() * 1000.0,
            gpu_execution_ms = gpu_times
                .gpu_execution
                .map(|gpu| gpu.as_secs_f64() * 1000.0),
            "GpuContext::wait_for_the_graphics_batch — one submission, one wait"
        );
        Ok((times, gpu_times))
    }

    /// Hand off the pictures `in_flight` draws to their readers.
    ///
    /// Where every picture another process may import carries a completion
    /// timeline the batch signals, this returns at the batch's submit without
    /// waiting on the GPU, and the batch's GPU times are read once its
    /// submission completes, through
    /// [`Self::read_the_completion_of_a_graphics_batch`]; on macOS it still
    /// waits on the host, at most [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`], for
    /// every write submitted to each picture. A batch is waited on, as
    /// [`Self::wait_for_the_graphics_batch`] does, where nothing else tells its
    /// readers when it is drawn: it binds a storage buffer another process may
    /// import, copies into a pixel buffer, writes a texture another process may
    /// import that carries no completion timeline, as on a device that exports
    /// none, or writes a texture whose memory was handed out as a raw handle.
    #[tracing::instrument(level = "trace", skip_all, fields(draws = in_flight.draw_count))]
    pub(crate) fn hand_off_the_graphics_batch(
        &self,
        in_flight: GraphicsBatchInFlight,
    ) -> Result<GraphicsBatchHandedOff> {
        let Some(submitted) = in_flight.submitted_with_every_picture_carrying_its_completion()
        else {
            return self
                .wait_for_the_graphics_batch(in_flight)
                .map(
                    |(times, gpu_times)| GraphicsBatchHandedOff::OnceItsSubmissionCompleted {
                        times,
                        gpu_times,
                    },
                );
        };
        let handing_off = Instant::now();
        #[cfg(target_os = "macos")]
        for signaled in &submitted.writes.completions_signaled {
            signaled
                .completion_timeline
                .wait_for_every_submitted_write_at_most(LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION)?;
        }
        let times = GraphicsBatchTimes {
            cpu_time_until_the_submit: submitted.submitting.duration_since(in_flight.started),
            gpu_wait: handing_off.elapsed(),
        };
        tracing::debug!(
            rhi_op = "hand_off_the_graphics_batch",
            draws = in_flight.draw_count,
            completions_signaled = submitted.writes.completions_signaled.len(),
            "GpuContext::hand_off_the_graphics_batch — handed off at its submit"
        );
        Ok(GraphicsBatchHandedOff::AtItsSubmit { times, in_flight })
    }

    /// Whether `in_flight`'s submission has completed, read without blocking:
    /// once it has, its GPU times, with its recorder handed back to the pool
    /// and every hold whose submission completed let go of; until then, the
    /// batch handed back. A read that fails, as on a lost device, and a
    /// submission still running [`Self::longest_a_wait_on_a_batchs_submission`]
    /// after its submit, which is taken for a hung GPU, are each refused by
    /// name, and the batch's recorder is held until its submission completes.
    #[tracing::instrument(level = "trace", skip_all, fields(draws = in_flight.draw_count))]
    pub(crate) fn read_the_completion_of_a_graphics_batch(
        &self,
        mut in_flight: GraphicsBatchInFlight,
    ) -> Result<GraphicsBatchCompletionRead> {
        let Some(submitted_through) = in_flight.submitted_through.take() else {
            return Ok(GraphicsBatchCompletionRead::Completed(
                GraphicsBatchGpuTimes::of_a_batch_of_nothing(),
            ));
        };
        let completed = self.whether_a_graphics_batch_completed(&submitted_through);
        let GraphicsBatchSubmittedThroughARecorder {
            mut recorder,
            submitted,
            ..
        } = match completed {
            Ok(true) => submitted_through,
            Ok(false) => {
                in_flight.submitted_through = Some(submitted_through);
                return Ok(GraphicsBatchCompletionRead::StillRunning(in_flight));
            }
            Err(refusal) => {
                // Handed back, so the recorder is held until the submission completes.
                in_flight.submitted_through = Some(submitted_through);
                return Err(refusal);
            }
        };
        let gpu_times = GraphicsBatchGpuTimes::read_off_the_recorder(
            &mut recorder,
            &submitted,
            in_flight.draw_count,
        );
        self.idle_graphics_draw_recorders.lock().push(recorder);
        self.let_go_of_graphics_batch_holds_whose_submission_completed();
        Ok(GraphicsBatchCompletionRead::Completed(gpu_times))
    }

    /// Whether the submission of `submitted_through` has completed, read
    /// without blocking; refused by name when the read fails, or when it still
    /// runs [`Self::longest_a_wait_on_a_batchs_submission`] after its submit.
    fn whether_a_graphics_batch_completed(
        &self,
        submitted_through: &GraphicsBatchSubmittedThroughARecorder,
    ) -> Result<bool> {
        #[cfg(all(test, target_os = "linux"))]
        if self
            .the_next_graphics_batch_completion_read_fails
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Error::GpuError(
                "reading whether a batch of graphics draws completed failed: a test failed the \
                 read, as a lost device fails it"
                    .to_string(),
            ));
        }
        let completed = self
            .device
            .every_queue_submission_in_snapshot_has_completed(&submitted_through.submission)
            .map_err(|read_failure| {
                Error::GpuError(format!(
                    "reading whether a batch of graphics draws completed failed: {read_failure}"
                ))
            })?;
        let longest_a_wait = self.longest_a_wait_on_a_batchs_submission();
        if !completed && submitted_through.submitted.submitting.elapsed() >= longest_a_wait {
            return Err(Error::GpuError(format!(
                "a batch of graphics draws had not completed {longest_a_wait:?} after its \
                 submit; the GPU is taken for hung"
            )));
        }
        Ok(completed)
    }

    /// Run `run_once_submitted` on the submitting thread once the next batch
    /// of graphics draws is submitted, before it records its completion
    /// values and the layouts it leaves.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn run_once_the_next_graphics_batch_is_submitted(
        &self,
        run_once_submitted: impl FnOnce() + Send + 'static,
    ) {
        *self.graphics_batch_submitted_hook.lock() = Some(Box::new(run_once_submitted));
    }

    /// Have the next read of a graphics batch's completion fail, as a lost
    /// device fails it.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fail_the_next_graphics_batch_completion_read(&self) {
        self.the_next_graphics_batch_completion_read_fails
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Let go of every hold of a batch of graphics draws whose submission has
    /// completed, without blocking.
    pub(crate) fn let_go_of_graphics_batch_holds_whose_submission_completed(&self) {
        self.graphics_batch_holds
            .let_go_of_the_completed(usize::MAX);
    }

    /// How many holds of batches of graphics draws wait for their submission
    /// to complete.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn graphics_batch_holds_awaiting_their_submissions(&self) -> usize {
        self.graphics_batch_holds.count()
    }
}
