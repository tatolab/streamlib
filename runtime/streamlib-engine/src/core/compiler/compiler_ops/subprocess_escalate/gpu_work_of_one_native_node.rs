// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The GPU work of a node running in this process rather than behind a helper:
//! the textures it writes its frames in, the compute kernels it runs, and the
//! compute passes each of its frames submits, held and handed on as a helper's
//! are. A frame on the project's beat is prepared at the project's compile
//! point and submitted with the rest of its collection, so the node adds no
//! submission of its own, and the node never waits for the GPU to run it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::acquisition::hand_off_node_output_frame;
use super::failure_the_node_reported_of_itself::FailureTheNodeReportedOfItself;
use super::graphics::{GpuTimesKeptFor, PassListAdmission, PassListNumbered};
use super::handle_lifecycle::{
    EscalateHandleRegistry, NodeOutputFramePublished, NodeOutputSlotDescriptor,
    NodeOutputTextureDescriptor, release_everything_a_torn_down_helper_held,
};
use super::surface_bound_kernel_binding::publish_bound_surface_layouts_to_surface_share;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestNodeOutputPool;
use crate::core::context::texture_pools_and_rings::node_output_surface_pool::OutputFramesKeptByTheOutputLinksOfOneNode;
use crate::core::context::{
    AFramePastTheBudget, AnswersOnceItsValuesAreReserved, BatchedComputeKernelDispatch,
    FrameProgramTickAtTheCompilePoint, FrameProgramTickTurnToSubmit, FrameProgramWorkerNumber,
    GpuContextLimitedAccess, GraphicsFrameAdmission, GraphicsFrameReservation,
    PassListBoundForOneSubmission, PassListHandedOff, PassListSubmittedWithOthers,
    PassListToBeSubmitted, ProjectClock, TextureRegistration, WhenATickIsAnswered,
};
use crate::core::error::{Error, Result};
use crate::core::execution::continuous_schedule::beat_tick_of_the_run_in_progress;
use crate::core::graph::GraphicsTimeMeasuredOfANode;
use crate::core::rhi::{ComputeBindingDeclaration, TextureFormat, TextureUsages};
use crate::iceoryx2::GpuPoolSlotFrameDescriptorBody;
use crate::vulkan::rhi::VulkanComputeKernel;
use crate::vulkan::rhi::device::whose_work_a_queue_submission_carries::{
    naming_whose_work_this_thread_submits, record_the_frames_in_flight_of_this_threads_node,
    the_one_recorded_run_this_thread_submits_for,
};

/// How many frames a pool of the node's textures keeps in rotation before it
/// reuses one.
const FRAMES_A_POOL_OF_A_NATIVE_NODE_ROTATES_THROUGH: u32 = 4;

/// The one program a native node ticks at the compile point.
const THE_PROGRAM_OF_A_NATIVE_NODE: u64 = 0;

/// The GPU work of one node running in this process, from its setup to its
/// teardown.
pub(crate) struct GpuWorkOfOneNativeNode {
    node_run_id: String,
    sandbox: GpuContextLimitedAccess,
    registry: Arc<EscalateHandleRegistry>,
    failure_the_node_reported_of_itself: Arc<FailureTheNodeReportedOfItself>,
    project_clock: Arc<ProjectClock>,
    worker_number: FrameProgramWorkerNumber,
    frames_begun: AtomicU64,
}

/// A texture a native node's frame writes, from one of the node's pools.
pub(crate) struct TextureWrittenByANativeNode {
    pub(crate) registration: TextureRegistration,
    published: NodeOutputFramePublished,
}

/// What one frame of a native node submits.
pub(crate) struct WorkOfOneFrameOfANativeNode {
    pub(crate) dispatches: Vec<BatchedComputeKernelDispatch>,
    /// The texture the frame is published in.
    pub(crate) output: TextureWrittenByANativeNode,
    /// Each texture the dispatches read, by the surface id its frame is
    /// published under.
    pub(crate) textures_read: Vec<(String, TextureRegistration)>,
    /// Held until the GPU has run the dispatches: the claims that keep what
    /// they read from its producers' reuse.
    pub(crate) held_until_run: Box<dyn Send>,
}

/// One frame of a native node, admitted by the project's budget of frames in
/// flight, with its turn to submit.
pub(crate) struct FrameOfANativeNode<'frame> {
    node: &'frame GpuWorkOfOneNativeNode,
    turn: FrameProgramTickTurnToSubmit<'frame>,
    numbered: PassListNumbered,
    reservations: Vec<GraphicsFrameReservation>,
}

impl GpuWorkOfOneNativeNode {
    /// The GPU work of the node `node_run_id` on `project_clock`, its pools
    /// sized for what `output_frames_kept_by_its_output_links` records, and how
    /// long the GPU took over it noted on `graphics_time_of_the_node`.
    pub(crate) fn of_the_node(
        node_run_id: String,
        sandbox: GpuContextLimitedAccess,
        project_clock: Arc<ProjectClock>,
        output_frames_kept_by_its_output_links: Arc<OutputFramesKeptByTheOutputLinksOfOneNode>,
        graphics_time_of_the_node: Arc<GraphicsTimeMeasuredOfANode>,
    ) -> Self {
        let failure_the_node_reported_of_itself = Arc::default();
        let worker_number = project_clock
            .frame_program_compile_point()
            .number_a_new_worker();
        Self {
            node_run_id,
            sandbox,
            registry: EscalateHandleRegistry::for_a_helper_whose_output_links_keep(
                output_frames_kept_by_its_output_links,
                Arc::clone(&failure_the_node_reported_of_itself),
                graphics_time_of_the_node,
            ),
            failure_the_node_reported_of_itself,
            project_clock,
            worker_number,
            frames_begun: AtomicU64::new(0),
        }
    }

    /// The context the node's work runs on.
    pub(crate) fn gpu(&self) -> &crate::core::context::GpuContext {
        self.sandbox.host_inner()
    }

    /// Why the node failed, once GPU work of it did.
    pub(crate) fn refuse_once_its_gpu_work_failed(&self) -> Result<()> {
        match self.failure_the_node_reported_of_itself.failure() {
            Some(failure) => Err(Error::Runtime(failure.words)),
            None => Ok(()),
        }
    }

    /// Run the node's next frame on this thread through `draw`, in the
    /// collection of the project's beat tick this run is on while the node is
    /// on the beat, else alone. `the_next_frame_waits` says whether another
    /// frame of the node waits already, which has the collection submitted. A
    /// frame past the project's budget of frames in flight is dropped:
    /// `draw` is not run.
    pub(crate) fn run_a_frame(
        &self,
        the_next_frame_waits: impl Fn() -> bool,
        draw: impl FnOnce(FrameOfANativeNode<'_>) -> Result<()>,
    ) -> Result<()> {
        // Numbered from 1: 0 is a tick that names no frame.
        let frame_number = self.frames_begun.fetch_add(1, Ordering::Relaxed) + 1;
        let beat_tick = beat_tick_of_the_run_in_progress();
        let mut draw = Some(draw);
        let mut run_in = |turn: FrameProgramTickTurnToSubmit<'_>| match draw.take() {
            Some(draw) => match self.admit_the_frame(frame_number, turn)? {
                Some(frame) => draw(frame),
                None => Ok(()),
            },
            None => Ok(()),
        };
        naming_whose_work_this_thread_submits(
            self.gpu().recorder_of_its_project_while_recorded(),
            || vec![(self.node_run_id.clone(), beat_tick)],
            || {
                let at_the_compile_point = self
                    .project_clock
                    .frame_program_compile_point()
                    .run_in_its_compile(
                        &self.node_run_id,
                        self.worker_number,
                        (THE_PROGRAM_OF_A_NATIVE_NODE, frame_number, beat_tick),
                        || {
                            self.project_clock
                                .how_a_collection_of_frame_program_ticks_compiles()
                        },
                        the_next_frame_waits,
                        &mut run_in,
                    );
                match at_the_compile_point {
                    FrameProgramTickAtTheCompilePoint::Answered(ran) => *ran,
                    FrameProgramTickAtTheCompilePoint::NotAMember => {
                        run_in(FrameProgramTickTurnToSubmit::of_a_tick_run_alone())
                    }
                    // The node was torn down, so nobody reads the frame.
                    FrameProgramTickAtTheCompilePoint::Withdrawn => Ok(()),
                }
            },
        )
    }

    /// The frame `frame_number`, submitting in `turn`, where the project's
    /// budget of frames in flight takes it; `None` for one dropped.
    fn admit_the_frame<'frame>(
        &'frame self,
        frame_number: u64,
        turn: FrameProgramTickTurnToSubmit<'frame>,
    ) -> Result<Option<FrameOfANativeNode<'frame>>> {
        let gpu = self.gpu();
        self.registry
            .read_the_completion_of_each_pass_list_handed_off(gpu)?;
        let budget = gpu.graphics_frames_in_flight_budget();
        // Asked before the node's lists are locked: it waits for another
        // member of the tick where that one is asking.
        let admission_of_its_tick = turn
            .tick_of_the_beat()
            .map(|tick_of_the_beat| budget.admit_a_member_of(gpu, tick_of_the_beat, false))
            .transpose()
            .inspect_err(|gpu_failure| self.registry.fail_the_node(gpu_failure.to_string()))?;
        let mut reservations = Vec::with_capacity(2);
        let past_the_budget = match admission_of_its_tick {
            Some(GraphicsFrameAdmission::DroppedAtTheFramesInFlightBudget { .. }) => {
                return Ok(None);
            }
            Some(GraphicsFrameAdmission::Admitted(reservation)) => {
                reservations.push(reservation);
                AFramePastTheBudget::GoesWithItsTickOfTheBeat
            }
            None => AFramePastTheBudget::IsDropped,
        };
        let mut pass_lists = self.registry.pass_lists_of_the_helper();
        let numbered = pass_lists.number_the_next_batch(Some(frame_number));
        let admission = pass_lists.admit(gpu, numbered, past_the_budget, || {
            self.registry.what_tells_the_node_it_failed()
        });
        drop(pass_lists);
        match admission
            .inspect_err(|gpu_failure| self.registry.fail_the_node(gpu_failure.to_string()))?
        {
            PassListAdmission::Admitted(reservation) => {
                reservations.extend(reservation);
                Ok(Some(FrameOfANativeNode {
                    node: self,
                    turn,
                    numbered,
                    reservations,
                }))
            }
            PassListAdmission::DroppedAtTheFramesInFlightBudget { .. } => Ok(None),
        }
    }

    /// The next texture of the pool `pool_key`, `width` by `height` of
    /// `format`, for a frame to write and its readers to sample; `None` while
    /// every texture the pool may grow to is held.
    pub(crate) fn the_next_texture_of_the_pool(
        &self,
        pool_key: &str,
        (width, height): (u32, u32),
        format: TextureFormat,
    ) -> Result<Option<TextureWrittenByANativeNode>> {
        let handed_off = hand_off_node_output_frame(
            &self.sandbox,
            &self.registry,
            EscalateRequestNodeOutputPool {
                pool_key: pool_key.to_owned(),
                rotation_depth: FRAMES_A_POOL_OF_A_NATIVE_NODE_ROTATES_THROUGH,
            },
            &NodeOutputSlotDescriptor::Texture(NodeOutputTextureDescriptor {
                width,
                height,
                format,
                usage: TextureUsages::STORAGE_BINDING
                    | TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST,
            }),
        );
        let published = match handed_off {
            Ok(published) => published,
            Err(every_texture_is_held @ Error::EverySlotInTheNodeOutputPoolIsInUse { .. }) => {
                tracing::debug!(
                    node = self.node_run_id,
                    %every_texture_is_held,
                    "a frame of a node in this process is dropped"
                );
                return Ok(None);
            }
            Err(refusal) => return Err(refusal),
        };
        let registration = self
            .gpu()
            .producer_registered_texture_for_surface_id(&published.published_frame_id)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "node `{}`: the texture {} of its pool `{pool_key}` is registered nowhere",
                    self.node_run_id, published.published_frame_id
                ))
            })?;
        Ok(Some(TextureWrittenByANativeNode {
            registration,
            published,
        }))
    }

    /// Let go of the pool of each picture the node stores between its passes,
    /// each texture once nothing holds it: the node now runs other passes, so
    /// it may never ask for that picture again.
    pub(crate) fn let_go_of_each_pool_but(&self, pool_key: &str) {
        self.registry
            .node_output_pools()
            .retire_each_pool_but(pool_key);
    }

    /// The key of each pool the node takes textures from.
    #[cfg(test)]
    pub(crate) fn pool_keys(&self) -> Vec<String> {
        self.registry.node_output_pools().pool_keys()
    }

    /// The node's graphics time, as `graph` shows it.
    #[cfg(test)]
    pub(crate) fn graphics_time(&self) -> Option<crate::core::graph::GraphicsTimeOfANode> {
        self.registry
            .pass_lists_of_the_helper()
            .graphics_time_of_the_node()
    }

    /// The compute kernel over `spirv`, with a descriptor ring of the node's
    /// own, so no other node's passes take its slots.
    pub(crate) fn compute_kernel(
        &self,
        spirv: &[u8],
        push_constant_byte_len: u32,
        declared_bindings: &[ComputeBindingDeclaration],
        entry_point: &str,
    ) -> Result<Arc<VulkanComputeKernel>> {
        let (kernel_id, cached) = self.gpu().create_or_reuse_compute_kernel(
            spirv,
            push_constant_byte_len,
            declared_bindings,
            entry_point,
            &[],
        )?;
        self.registry
            .hold_a_compute_kernel_registration_over_the_helpers_own_kernel(&kernel_id, &cached)
            .inspect_err(|_| {
                self.gpu().release_compute_kernel(&kernel_id);
            })?;
        Ok(self
            .registry
            .the_helpers_own_compute_kernel(&kernel_id)
            .unwrap_or(cached))
    }

    /// Let go of all of it without waiting for the GPU: what a submission
    /// still running uses is kept until it completes, and a texture a reader
    /// holds until it lets go. The node hands no frame in after this.
    pub(crate) fn tear_down(&self) {
        self.project_clock
            .frame_program_compile_point()
            .a_member_leaves(&self.node_run_id, self.worker_number);
        release_everything_a_torn_down_helper_held(&self.sandbox, &self.registry);
    }
}

impl FrameOfANativeNode<'_> {
    pub(crate) fn node(&self) -> &GpuWorkOfOneNativeNode {
        self.node
    }

    /// Submit `work`, with the rest of the frame's collection where it is in
    /// one, and hand the frame it writes to `write_the_frame`, once: with the
    /// value its submission signals and the layout it is left in, before the
    /// submission where the value is reserved ahead of it, so what reads the
    /// frame joins the same collection. Never waits for the GPU to run it,
    /// unless nothing else would tell its readers when it ran.
    pub(crate) fn submit(
        self,
        work: WorkOfOneFrameOfANativeNode,
        write_the_frame: impl FnOnce(GpuPoolSlotFrameDescriptorBody) -> Result<()>,
    ) -> Result<()> {
        let Self {
            node,
            turn,
            numbered,
            reservations,
        } = self;
        let WorkOfOneFrameOfANativeNode {
            dispatches,
            output,
            textures_read,
            held_until_run,
        } = work;
        let (gpu, registry) = (node.gpu(), &node.registry);
        let frame = output.published.gpu_pool_slot_frame.ok_or_else(|| {
            Error::GpuError(format!(
                "node `{}`: its output texture {} leases no claim-table row, so no reader could \
                 claim it",
                node.node_run_id, output.published.published_frame_id
            ))
        })?;
        let mut write_the_frame = Some(write_the_frame);
        let mut written_ahead_of_the_submission = Ok(());
        let bound = PassListBoundForOneSubmission::of_a_compute_batch(&dispatches)?;
        let passes = gpu.lower_the_pass_list(&bound)?;
        let (passes, in_flight) = if turn.submits_with_the_rest_of_its_compile() {
            let mut answers = |to_be_submitted: &PassListToBeSubmitted<'_>| {
                let timeline_value =
                    to_be_submitted.completion_value_reserved_for(&output.registration)?;
                let image_layout = to_be_submitted.layout_left(&output.registration)?.0;
                written_ahead_of_the_submission =
                    write_the_frame.take()?(GpuPoolSlotFrameDescriptorBody {
                        timeline_value,
                        image_layout,
                        ..frame
                    });
                Some(registry.what_retires_frames_whose_pixels_never_come(
                    gpu,
                    vec![output.published.published_frame_id.clone()],
                ))
            };
            // Off Linux a reader is told a write is done by the engine's own
            // wait, so nothing is handed on before it is submitted.
            let answers = cfg!(target_os = "linux")
                .then_some(&mut answers as AnswersOnceItsValuesAreReserved<'_>);
            let prepared = gpu.prepare_the_lowered_passes_answered_once_reserved(
                passes,
                None,
                &turn.what_submits_its_compile(),
                answers,
            );
            let is_answered = if write_the_frame.is_none() {
                WhenATickIsAnswered::Already
            } else {
                WhenATickIsAnswered::OnceSubmitted
            };
            let PassListSubmittedWithOthers { passes, in_flight } = turn
                .submitting_with_the_rest_of_its_compile(prepared, is_answered, |prepared| {
                    gpu.submit_the_pass_lists_prepared_together(prepared)
                });
            (passes, in_flight?)
        } else {
            let in_flight = gpu.submit_the_lowered_passes(&passes, None)?;
            (passes, in_flight)
        };
        if let Some(submission) = in_flight.submission() {
            for reservation in reservations {
                reservation
                    .note_the_submission(submission, in_flight.completions_signaled().to_vec());
            }
        }
        let mut textures_left_in_a_layout = textures_read;
        textures_left_in_a_layout.push((
            output.published.published_frame_id.clone(),
            output.registration.clone(),
        ));
        let layouts_left = publish_bound_surface_layouts_to_surface_share(
            gpu.surface_store(),
            &textures_left_in_a_layout,
            |registration| in_flight.completion_value_signaled_for(registration),
        );
        let frame_left = GpuPoolSlotFrameDescriptorBody {
            timeline_value: in_flight
                .completion_value_signaled_for(&output.registration)
                .unwrap_or(0),
            image_layout: layouts_left
                .iter()
                .find(|left| left.surface_id == output.published.published_frame_id)
                .map_or(0, |left| left.image_layout),
            ..frame
        };
        in_flight.hold_until_its_submission_completes(Box::new((
            passes,
            bound,
            dispatches,
            held_until_run,
        )));
        match gpu.hand_off_the_pass_list(in_flight)? {
            PassListHandedOff::AtItsSubmit { in_flight, .. } => registry
                .pass_lists_of_the_helper()
                .keep_until_it_completes(numbered, in_flight, GpuTimesKeptFor::NoOne),
            PassListHandedOff::OnceItsSubmissionCompleted { gpu_times, .. } => {
                registry.read_the_completion_of_each_pass_list_handed_off(gpu)?;
                registry.pass_lists_of_the_helper().keep_the_gpu_times(
                    numbered,
                    gpu_times,
                    GpuTimesKeptFor::NoOne,
                );
            }
        }
        if the_one_recorded_run_this_thread_submits_for().is_some() {
            match registry.pass_lists_of_the_helper().frames_in_flight(gpu) {
                Ok(frames_in_flight) => record_the_frames_in_flight_of_this_threads_node(
                    u32::try_from(frames_in_flight).unwrap_or(u32::MAX),
                ),
                Err(failure) => {
                    tracing::warn!(%failure, "the frames in flight were not read");
                }
            }
        }
        match write_the_frame {
            Some(write_the_frame) => write_the_frame(frame_left),
            None => written_ahead_of_the_submission,
        }
    }
}
