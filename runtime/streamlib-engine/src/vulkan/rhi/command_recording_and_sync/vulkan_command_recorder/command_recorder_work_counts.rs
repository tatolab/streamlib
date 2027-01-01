// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the GPU counted in each pass of a recorder's latest submission, read from a query around
//! each: how many vertices and triangles it drew and how often its shaders ran, and from its own
//! shader how many rays it traced.

use super::command_recorder_ray_counts::RayCountsOfARecorder;
use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;

/// What a query of the graphics queue counts, in the order its counts are read.
const COUNTED_ON_THE_GRAPHICS_QUEUE: [vk::QueryPipelineStatisticFlags; 6] = [
    vk::QueryPipelineStatisticFlags::INPUT_ASSEMBLY_VERTICES,
    vk::QueryPipelineStatisticFlags::INPUT_ASSEMBLY_PRIMITIVES,
    vk::QueryPipelineStatisticFlags::VERTEX_SHADER_INVOCATIONS,
    vk::QueryPipelineStatisticFlags::CLIPPING_PRIMITIVES,
    vk::QueryPipelineStatisticFlags::FRAGMENT_SHADER_INVOCATIONS,
    vk::QueryPipelineStatisticFlags::COMPUTE_SHADER_INVOCATIONS,
];

/// The one thing the compute queue counts.
const COUNTED_ON_THE_COMPUTE_QUEUE: [vk::QueryPipelineStatisticFlags; 1] =
    [vk::QueryPipelineStatisticFlags::COMPUTE_SHADER_INVOCATIONS];

/// The fewest passes a pool is made for.
const FEWEST_PASSES_A_POOL_IS_MADE_FOR: u32 = 64;

/// What a pass that draws was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawsOfAPass {
    pub(crate) draws: u64,
    /// Drawn by all of them together.
    pub(crate) instances: u64,
    pub(crate) picture_size: (u32, u32),
}

/// What a pass counted was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatAPassWasGiven {
    Draws(DrawsOfAPass),
    Workgroups(u64),
    /// Nothing the GPU counts, as a copy.
    NothingCounted,
}

/// A pass of a recording that is counted.
#[derive(Clone, Copy)]
struct PassCounted {
    given: WhatAPassWasGiven,
    counts_its_rays: bool,
}

/// A pass whose query is open.
#[must_use = "a query begun is ended before its recording is"]
pub(crate) struct PassBeingCounted {
    query_pool: vk::QueryPool,
    query: u32,
}

/// The queries around the passes of a recorder's recordings.
pub(super) struct WorkCountsOfARecorder {
    query_pool: vk::QueryPool,
    most_passes: u32,
    counts: &'static [vk::QueryPipelineStatisticFlags],
    /// Whether the recordings from the next on are counted.
    counts_the_next_recording: bool,
    counts_the_open_recording: bool,
    /// What each pass of the open recording was given, whose place is its query's.
    passes_of_the_open_recording: Vec<PassCounted>,
    /// Those of the latest submission the queue accepted.
    passes_of_the_latest_submission: Vec<PassCounted>,
    /// Whether the last pass of the open recording is still being counted.
    counts_a_pass: bool,
    /// `None` on the compute queue, where no pass that traces rays runs, and where there was no
    /// memory for them.
    ray_counts: Option<RayCountsOfARecorder>,
}

impl RhiCommandRecorderInner {
    /// Count what the GPU does in each pass of every later recording, up to `passes` of them, or
    /// count no more. A device that does not count records as it did before.
    pub(crate) fn count_the_work_of_each_pass(&mut self, passes: Option<u32>) -> Result<()> {
        let Some(passes) = passes.filter(|_| self.vulkan_device.counts_the_work_of_passes()) else {
            if let Some(counts) = &mut self.work_counts {
                counts.counts_the_next_recording = false;
            }
            return Ok(());
        };
        if let Some(counts) = &mut self.work_counts {
            if passes <= counts.most_passes {
                counts.counts_the_next_recording = true;
                return Ok(());
            }
            if !counts.passes_of_the_open_recording.is_empty()
                || !self.the_latest_submission_has_completed()
            {
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{}': room to count {passes} passes is made only between \
                     recordings, once the latest submission has completed",
                    self.label
                )));
            }
        }
        let counts: &[_] = if self.submits_to_the_compute_queue() {
            &COUNTED_ON_THE_COMPUTE_QUEUE
        } else {
            &COUNTED_ON_THE_GRAPHICS_QUEUE
        };
        let most_passes = passes
            .max(FEWEST_PASSES_A_POOL_IS_MADE_FOR)
            .next_power_of_two();
        let pool_info = vk::QueryPoolCreateInfo::builder()
            .query_type(vk::QueryType::PIPELINE_STATISTICS)
            .query_count(most_passes)
            .pipeline_statistics(counts.iter().copied().collect())
            .build();
        let ray_counts = if self.submits_to_the_compute_queue() {
            None
        } else {
            RayCountsOfARecorder::for_passes(&self.vulkan_device, most_passes)
                .inspect_err(|refusal| {
                    tracing::warn!(%refusal, "a recording lacks the rays the passes of a list traced");
                })
                .ok()
        };
        let query_pool =
            unsafe { self.device.create_query_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!(
                    "RhiCommandRecorder '{}': vkCreateQueryPool for the work of passes: {e}",
                    self.label
                ))
            })?;
        self.destroy_the_work_counts();
        self.work_counts = Some(WorkCountsOfARecorder {
            query_pool,
            most_passes,
            counts,
            counts_the_next_recording: true,
            counts_the_open_recording: false,
            passes_of_the_open_recording: Vec::new(),
            passes_of_the_latest_submission: Vec::new(),
            counts_a_pass: false,
            ray_counts,
        });
        Ok(())
    }

    /// Get ready to count the passes of the recording just begun, where they are counted.
    pub(super) fn open_the_work_counts(&mut self) {
        let Some(counts) = &mut self.work_counts else {
            return;
        };
        counts.passes_of_the_open_recording.clear();
        counts.counts_a_pass = false;
        counts.counts_the_open_recording = counts.counts_the_next_recording;
        if counts.counts_the_open_recording {
            unsafe {
                self.device.cmd_reset_query_pool(
                    self.command_buffer,
                    counts.query_pool,
                    0,
                    counts.most_passes,
                );
            }
            if let Some(ray_counts) = &counts.ray_counts {
                ray_counts.start_from_zero(self.command_buffer);
            }
        }
    }

    /// Called as the recording ends, its passes all recorded.
    pub(super) fn close_the_work_counts(&self) {
        if let Some(counts) = &self.work_counts
            && let Some(ray_counts) = &counts.ray_counts
        {
            let counting_their_rays = (0..)
                .zip(&counts.passes_of_the_open_recording)
                .filter_map(|(pass, counted)| counted.counts_its_rays.then_some(pass));
            ray_counts.copy_to_where_the_processor_reads(self.command_buffer, counting_their_rays);
        }
    }

    /// Called as a recording is abandoned: no pass of it runs.
    pub(super) fn forget_the_passes_counted_in_the_recording(&mut self) {
        if let Some(counts) = &mut self.work_counts {
            counts.passes_of_the_open_recording.clear();
            counts.counts_a_pass = false;
        }
    }

    /// Count what the GPU does from here until [`Self::end_counting_a_pass`], for a pass given
    /// `given`. `None`, which counts nothing, where the open recording's passes are not counted,
    /// and for a pass past the room there is.
    pub(crate) fn begin_counting_a_pass(
        &mut self,
        given: impl FnOnce() -> WhatAPassWasGiven,
    ) -> Option<PassBeingCounted> {
        let counts = self
            .work_counts
            .as_mut()
            .filter(|counts| counts.counts_the_open_recording)?;
        let query = counts.passes_of_the_open_recording.len() as u32;
        if query >= counts.most_passes {
            return None;
        }
        counts.passes_of_the_open_recording.push(PassCounted {
            given: given(),
            counts_its_rays: false,
        });
        counts.counts_a_pass = true;
        unsafe {
            self.device.cmd_begin_query(
                self.command_buffer,
                counts.query_pool,
                query,
                vk::QueryControlFlags::empty(),
            );
        }
        Some(PassBeingCounted {
            query_pool: counts.query_pool,
            query,
        })
    }

    /// The pass begun last ends here.
    pub(crate) fn end_counting_a_pass(&mut self, counted: Option<PassBeingCounted>) {
        if let Some(PassBeingCounted { query_pool, query }) = counted {
            unsafe {
                self.device
                    .cmd_end_query(self.command_buffer, query_pool, query);
            }
            if let Some(counts) = &mut self.work_counts {
                counts.counts_a_pass = false;
            }
        }
    }

    /// `kernel` recorded so that the rays it traces are counted in the pass being counted. `None`
    /// where none is, and for a kernel whose rays are not counted.
    pub(super) fn count_the_rays_of_the_pass_being_counted(
        &mut self,
        kernel: &VulkanComputeKernel,
    ) -> Option<PassCountingItsRays> {
        let counts = self
            .work_counts
            .as_mut()
            .filter(|counts| counts.counts_a_pass)?;
        let pass = counts.passes_of_the_open_recording.len() as u32 - 1;
        let counting = counts
            .ray_counts
            .as_ref()?
            .counting_the_rays_of(kernel, pass)?;
        counts
            .passes_of_the_open_recording
            .last_mut()?
            .counts_its_rays = true;
        Some(counting)
    }

    /// Called once the queue has accepted a submission: the GPU counts each pass it recorded.
    pub(super) fn note_the_submission_counts_its_passes(&mut self) {
        if let Some(counts) = &mut self.work_counts {
            counts.passes_of_the_latest_submission =
                std::mem::take(&mut counts.passes_of_the_open_recording);
        }
    }

    /// What the GPU counted in each pass of the latest submission, in the order recorded, with
    /// what each was given. Empty where the submission was not counted or has not
    /// completed yet: this reads, it never waits.
    pub(super) fn work_counted_in_the_latest_submission(&self) -> Vec<WorkOfAGraphicsPass> {
        let Some(counts) = self
            .work_counts
            .as_ref()
            .filter(|counts| !counts.passes_of_the_latest_submission.is_empty())
            .filter(|_| self.the_latest_submission_has_completed())
        else {
            return Vec::new();
        };
        let passes = &counts.passes_of_the_latest_submission;
        let of_each_pass = counts.counts.len();
        let Some(read) = self.vulkan_device.u64s_written_in(
            counts.query_pool,
            passes.len() as u32,
            of_each_pass,
        ) else {
            return Vec::new();
        };
        (0..)
            .zip(passes)
            .zip(read.chunks_exact(of_each_pass))
            .map(|((pass, recorded), counted)| WorkOfAGraphicsPass {
                rays_traced: counts
                    .ray_counts
                    .as_ref()
                    .filter(|_| recorded.counts_its_rays)
                    .map(|ray_counts| ray_counts.traced_by(pass)),
                ..work_of_a_pass(recorded.given, counted)
            })
            .collect()
    }

    /// Free the queries, if there are any, once the recorder's work has drained.
    pub(super) fn destroy_the_work_counts(&mut self) {
        if let Some(counts) = self.work_counts.take() {
            unsafe { self.device.destroy_query_pool(counts.query_pool, None) };
        }
    }
}

/// The work of a pass `given` that, in which the GPU `counted` those, in its queue's order.
fn work_of_a_pass(given: WhatAPassWasGiven, counted: &[u64]) -> WorkOfAGraphicsPass {
    let nothing_counted = WorkOfAGraphicsPass::default();
    match (given, counted) {
        (
            WhatAPassWasGiven::Draws(given),
            &[
                vertices,
                triangles,
                vertex_shader_runs,
                triangles_after_clipping,
                pixel_shader_runs,
                _,
            ],
        ) => WorkOfAGraphicsPass {
            draws: Some(given.draws),
            instances: Some(given.instances),
            picture_width: Some(given.picture_size.0.into()),
            picture_height: Some(given.picture_size.1.into()),
            vertices: Some(vertices),
            vertex_shader_runs: Some(vertex_shader_runs),
            triangles: Some(triangles),
            triangles_after_clipping: Some(triangles_after_clipping),
            pixel_shader_runs: Some(pixel_shader_runs),
            ..nothing_counted
        },
        (WhatAPassWasGiven::Workgroups(workgroups), &[.., compute_shader_runs]) => {
            WorkOfAGraphicsPass {
                dispatches: Some(1),
                workgroups: Some(workgroups),
                compute_shader_runs: Some(compute_shader_runs),
                ..nothing_counted
            }
        }
        _ => nothing_counted,
    }
}
