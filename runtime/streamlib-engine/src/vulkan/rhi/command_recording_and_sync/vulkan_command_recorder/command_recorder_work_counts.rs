// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the GPU counted in each pass of a recorder's latest submission, read from a query around
//! each: how many vertices and triangles it drew and how often its shaders ran, and from its own
//! shader how many rays it traced, or the numbers its pixels told.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use super::command_recorder_shader_counts::ShaderCountsOfARecorder;
use super::*;
use crate::core::rhi::MeshesOfADraw;
use crate::vulkan::rhi::{
    DrawCountedByItsMeshes, StructureTracedThrough, VulkanGraphicsKernelInner,
};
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

/// The most queries a pool is made for: the meshes of a pass past them are counted as one.
const MOST_QUERIES_OF_A_POOL: u32 = 64 * 1024;

/// The passes of a recording to count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PassesToCount {
    pub(crate) passes: u32,
    /// Every pass once, and one whose meshes are counted apart once for each of its parts instead.
    pub(crate) parts: usize,
    /// Whether the numbers their shaders tell are added up too, which has those shaders do more.
    pub(crate) adds_up_what_shaders_tell: bool,
}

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
    Computes {
        workgroups: u64,
        /// The one structure it may trace rays through; `None` for none, and for several.
        traces_through: Option<StructureTracedThrough>,
    },
    /// Nothing the GPU counts, as a copy.
    NothingCounted,
}

/// A pass of a recording that is counted.
struct PassCounted {
    given: WhatAPassWasGiven,
    counted_in_its_shader: CountedInTheShader,
    /// Its queries: one, or one for each part of `meshes`.
    queries: Range<u32>,
    meshes: Option<Arc<MeshesOfADraw>>,
}

/// What the shader of a pass counts.
enum CountedInTheShader {
    Nothing,
    Rays,
    /// What its pixels tell, by these names.
    Numbers(Arc<[Arc<str>]>),
}

/// A number the pixels of one pass told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberToldInAPass {
    pub(crate) name: Arc<str>,
    /// How many times they told it.
    pub(crate) times: u64,
    /// All they told. `None` where it may be more than the card adds up to.
    pub(crate) added_up: Option<u64>,
    pub(crate) most: u64,
}

/// What the GPU counted of one mesh in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MeshCountedInAPass {
    /// `None` for a pass whose meshes were not counted apart: all it drew.
    pub(crate) name: Option<Arc<str>>,
    pub(crate) work: WorkOfAGraphicsPass,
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
    most_queries: u32,
    /// Those the open recording was made ready for.
    passes_to_count: u32,
    /// Whether the numbers the shaders of the recordings from the next on tell are added up.
    adds_up_what_shaders_tell: bool,
    counts: &'static [vk::QueryPipelineStatisticFlags],
    /// Whether the recordings from the next on are counted.
    counts_the_next_recording: bool,
    counts_the_open_recording: bool,
    /// What each pass of the open recording was given, in the order of their queries.
    passes_of_the_open_recording: Vec<PassCounted>,
    /// Those of the latest submission the queue accepted.
    passes_of_the_latest_submission: Vec<PassCounted>,
    /// Whether the last pass of the open recording is still being counted.
    counts_a_pass: bool,
    /// `None` on the compute queue, where no pass that traces rays runs, and where there was no
    /// memory for what shaders count.
    shader_counts: Option<ShaderCountsOfARecorder>,
}

impl RhiCommandRecorderInner {
    /// Count what the GPU does in each pass of every later recording, up to `to_count` of them, or
    /// count no more. A device that does not count records as it did before.
    pub(crate) fn count_the_work_of_each_pass(
        &mut self,
        to_count: Option<PassesToCount>,
    ) -> Result<()> {
        let Some(PassesToCount {
            passes,
            parts,
            adds_up_what_shaders_tell,
        }) = to_count.filter(|_| self.vulkan_device.counts_the_work_of_passes())
        else {
            if let Some(counts) = &mut self.work_counts {
                counts.counts_the_next_recording = false;
            }
            return Ok(());
        };
        let queries = u32::try_from(parts)
            .unwrap_or(u32::MAX)
            .min(MOST_QUERIES_OF_A_POOL)
            .max(passes);
        if let Some(counts) = &mut self.work_counts {
            if passes <= counts.most_passes && queries <= counts.most_queries {
                counts.counts_the_next_recording = true;
                counts.passes_to_count = passes;
                counts.adds_up_what_shaders_tell = adds_up_what_shaders_tell;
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
        let most_queries = queries.next_power_of_two().max(most_passes);
        let pool_info = vk::QueryPoolCreateInfo::builder()
            .query_type(vk::QueryType::PIPELINE_STATISTICS)
            .query_count(most_queries)
            .pipeline_statistics(counts.iter().copied().collect())
            .build();
        let shader_counts = if self.submits_to_the_compute_queue() {
            None
        } else {
            ShaderCountsOfARecorder::for_passes(&self.vulkan_device, most_passes)
                .inspect_err(|refusal| {
                    tracing::warn!(%refusal, "a recording lacks what the shaders of a list count");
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
            most_queries,
            passes_to_count: passes,
            adds_up_what_shaders_tell,
            counts,
            counts_the_next_recording: true,
            counts_the_open_recording: false,
            passes_of_the_open_recording: Vec::new(),
            passes_of_the_latest_submission: Vec::new(),
            counts_a_pass: false,
            shader_counts,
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
                    counts.most_queries,
                );
            }
            if let Some(shader_counts) = &counts.shader_counts {
                shader_counts.start_from_zero(self.command_buffer);
            }
        }
    }

    /// Called as the recording ends, its passes all recorded.
    pub(super) fn close_the_work_counts(&self) {
        if let Some(counts) = &self.work_counts
            && let Some(shader_counts) = &counts.shader_counts
        {
            let counting = (0..)
                .zip(&counts.passes_of_the_open_recording)
                .filter(|(_, counted)| {
                    !matches!(counted.counted_in_its_shader, CountedInTheShader::Nothing)
                })
                .map(|(pass, _)| pass);
            shader_counts.copy_to_where_the_processor_reads(self.command_buffer, counting);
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
        let query = counts.the_next_query();
        if query >= counts.most_queries || counts.passes_counted() >= counts.most_passes {
            return None;
        }
        counts.passes_of_the_open_recording.push(PassCounted {
            given: given(),
            counted_in_its_shader: CountedInTheShader::Nothing,
            queries: query..query + 1,
            meshes: None,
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

    /// Count each part of `meshes`, a pass given `given`, by a query of its own that the draw
    /// recorded next begins and ends. `None`, which counts nothing, where
    /// [`Self::begin_counting_a_pass`] counts none, and where the queries left would leave a pass
    /// after it without one.
    pub(super) fn count_a_draw_by_its_meshes(
        &mut self,
        given: DrawsOfAPass,
        meshes: &Arc<MeshesOfADraw>,
    ) -> Option<DrawCountedByItsMeshes> {
        let counts = self
            .work_counts
            .as_mut()
            .filter(|counts| counts.counts_the_open_recording)?;
        let first_query = counts.the_next_query();
        let after_it = first_query.checked_add(u32::try_from(meshes.parts.len()).ok()?)?;
        let passes_after_it = counts
            .passes_to_count
            .saturating_sub(counts.passes_counted() + 1);
        if counts.passes_counted() >= counts.most_passes
            || after_it.checked_add(passes_after_it)? > counts.most_queries
        {
            return None;
        }
        counts.passes_of_the_open_recording.push(PassCounted {
            given: WhatAPassWasGiven::Draws(given),
            counted_in_its_shader: CountedInTheShader::Nothing,
            queries: first_query..after_it,
            meshes: Some(Arc::clone(meshes)),
        });
        Some(DrawCountedByItsMeshes {
            query_pool: counts.query_pool,
            first_query,
            meshes: Arc::clone(meshes),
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
    ) -> Option<PassCountingInItsShader> {
        let counts = self
            .work_counts
            .as_mut()
            .filter(|counts| counts.counts_a_pass)?;
        let pass = counts.passes_of_the_open_recording.len() as u32 - 1;
        let counting = counts
            .shader_counts
            .as_ref()?
            .counting_the_rays_of(kernel, pass)?;
        counts
            .passes_of_the_open_recording
            .last_mut()?
            .counted_in_its_shader = CountedInTheShader::Rays;
        Some(counting)
    }

    /// `kernel` recorded so that the numbers its pixels tell are added up in the pass counted last.
    /// `None` where the recording does not ask for them, and for a kernel whose pixels tell none.
    pub(super) fn add_up_what_the_pass_counted_last_tells(
        &mut self,
        kernel: &VulkanGraphicsKernelInner,
    ) -> Option<PassCountingInItsShader> {
        let counts = self
            .work_counts
            .as_mut()
            .filter(|counts| counts.adds_up_what_shaders_tell)?;
        let pass = counts.passes_counted().checked_sub(1)?;
        let (counting, names) = counts
            .shader_counts
            .as_ref()?
            .adding_up_what_it_tells(kernel, pass)?;
        counts
            .passes_of_the_open_recording
            .last_mut()?
            .counted_in_its_shader = CountedInTheShader::Numbers(names);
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
        let Some((counts, read)) = self.counts_read_of_the_latest_submission() else {
            return Vec::new();
        };
        (0..)
            .zip(&counts.passes_of_the_latest_submission)
            .map(|(pass, recorded)| {
                let work = work_of_a_pass(recorded.given, &read.added_up(recorded.queries.clone()));
                match (&counts.shader_counts, &recorded.counted_in_its_shader) {
                    (Some(shader_counts), CountedInTheShader::Rays) => WorkOfAGraphicsPass {
                        rays_traced: Some(shader_counts.traced_by(pass)),
                        ..with_the_structure_of(recorded.given, work)
                    },
                    _ => work,
                }
            })
            .collect()
    }

    /// What the GPU counted of each mesh in each pass that draws of the latest submission, in the
    /// order recorded, one that draws nothing holding none. Empty where
    /// [`Self::work_counted_in_the_latest_submission`] is.
    pub(crate) fn meshes_counted_in_the_latest_submission(&self) -> Vec<Vec<MeshCountedInAPass>> {
        let Some((counts, read)) = self.counts_read_of_the_latest_submission() else {
            return Vec::new();
        };
        counts
            .passes_of_the_latest_submission
            .iter()
            .map(|pass| read.of_each_mesh_of(pass))
            .collect()
    }

    /// The numbers the pixels of each pass of the latest submission told, in the order recorded, a
    /// pass whose pixels told none holding none. Empty where
    /// [`Self::work_counted_in_the_latest_submission`] is, and where none were added up.
    pub(crate) fn numbers_told_in_the_latest_submission(&self) -> Vec<Vec<NumberToldInAPass>> {
        let Some(counts) = self
            .work_counts
            .as_ref()
            .filter(|_| self.the_latest_submission_has_completed())
        else {
            return Vec::new();
        };
        let Some(shader_counts) = counts.shader_counts.as_ref().filter(|_| {
            counts
                .passes_of_the_latest_submission
                .iter()
                .any(tells_numbers)
        }) else {
            return Vec::new();
        };
        (0..)
            .zip(&counts.passes_of_the_latest_submission)
            .map(|(pass, recorded)| match &recorded.counted_in_its_shader {
                CountedInTheShader::Numbers(names) => shader_counts.told_by(pass, names),
                CountedInTheShader::Nothing | CountedInTheShader::Rays => Vec::new(),
            })
            .collect()
    }

    /// The counts of the latest submission's queries; `None` where it was not counted or has not
    /// completed.
    fn counts_read_of_the_latest_submission(
        &self,
    ) -> Option<(&WorkCountsOfARecorder, CountsOfEachQuery)> {
        let counts = self
            .work_counts
            .as_ref()
            .filter(|_| self.the_latest_submission_has_completed())?;
        let queries = counts.passes_of_the_latest_submission.last()?.queries.end;
        let of_each_query = counts.counts.len();
        let read = self
            .vulkan_device
            .u64s_written_in(counts.query_pool, queries, of_each_query)?;
        Some((
            counts,
            CountsOfEachQuery {
                read,
                of_each_query,
            },
        ))
    }

    /// Free the queries, if there are any, once the recorder's work has drained.
    pub(super) fn destroy_the_work_counts(&mut self) {
        if let Some(counts) = self.work_counts.take() {
            unsafe { self.device.destroy_query_pool(counts.query_pool, None) };
        }
    }
}

impl WorkCountsOfARecorder {
    fn the_next_query(&self) -> u32 {
        self.passes_of_the_open_recording
            .last()
            .map_or(0, |pass| pass.queries.end)
    }

    fn passes_counted(&self) -> u32 {
        self.passes_of_the_open_recording.len() as u32
    }
}

/// What the GPU counted in each query of a submission, one after another.
struct CountsOfEachQuery {
    read: Vec<u64>,
    of_each_query: usize,
}

impl CountsOfEachQuery {
    fn of_the_query(&self, query: u32) -> &[u64] {
        let start = query as usize * self.of_each_query;
        &self.read[start..start + self.of_each_query]
    }

    /// Each count of `queries` added up.
    fn added_up(&self, queries: Range<u32>) -> Vec<u64> {
        let mut added_up = vec![0; self.of_each_query];
        for query in queries {
            add_to(&mut added_up, self.of_the_query(query));
        }
        added_up
    }

    /// What `pass` counted of each of its meshes, by their names: one laid out in several places
    /// under one name, as for its materials, is counted once.
    fn of_each_mesh_of(&self, pass: &PassCounted) -> Vec<MeshCountedInAPass> {
        let WhatAPassWasGiven::Draws(given) = pass.given else {
            return Vec::new();
        };
        let Some(meshes) = &pass.meshes else {
            return vec![MeshCountedInAPass {
                name: None,
                work: work_of_a_pass(pass.given, &self.added_up(pass.queries.clone())),
            }];
        };
        let mut of_each_mesh = BTreeMap::new();
        for (query, part) in pass.queries.clone().zip(&meshes.parts) {
            let (draws, counted) = of_each_mesh
                .entry(meshes.named.name_of(part.mesh))
                .or_insert_with(|| (0, vec![0; self.of_each_query]));
            *draws += 1;
            add_to(counted, self.of_the_query(query));
        }
        of_each_mesh
            .into_iter()
            .map(|(name, (draws, counted))| MeshCountedInAPass {
                name: Some(Arc::clone(name)),
                work: work_of_a_pass(
                    WhatAPassWasGiven::Draws(DrawsOfAPass {
                        draws,
                        // Every stretch of a draw is drawn for each of its instances.
                        instances: given.instances / given.draws.max(1),
                        ..given
                    }),
                    &counted,
                ),
            })
            .collect()
    }
}

fn tells_numbers(pass: &PassCounted) -> bool {
    matches!(pass.counted_in_its_shader, CountedInTheShader::Numbers(_))
}

fn add_to(added_up: &mut [u64], counted: &[u64]) {
    for (sum, count) in added_up.iter_mut().zip(counted) {
        *sum += count;
    }
}

/// `work`, of a pass `given` that and tracing rays, with the structure it traces them through.
fn with_the_structure_of(
    given: WhatAPassWasGiven,
    work: WorkOfAGraphicsPass,
) -> WorkOfAGraphicsPass {
    let WhatAPassWasGiven::Computes {
        traces_through: Some(structure),
        ..
    } = given
    else {
        return work;
    };
    WorkOfAGraphicsPass {
        structure_triangles: Some(structure.triangles),
        structure_placings: Some(structure.placed),
        structure_bytes: Some(structure.bytes),
        structure_boxes_around_1000_points: structure.overlap.around_a_thousand_points,
        structure_boxes_met_by_1000_rays: structure.overlap.met_by_a_thousand_rays,
        ..work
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
        (WhatAPassWasGiven::Computes { workgroups, .. }, &[.., compute_shader_runs]) => {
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
