// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a graphics kernel's shaders print, left out of its own pipeline, and its second pipeline,
//! which adds up the numbers its pixels tell, built beside the frames once a recording that asks for
//! them first records the kernel.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use vulkanalia::vk;

use crate::core::Result;
use crate::core::rhi::{
    GraphicsKernelDescriptor, GraphicsPipelineState, GraphicsPushConstants, GraphicsShaderStage,
    GraphicsStage, SpirvAddingUpWhatItTells, spirv_adding_up_what_it_tells,
    spirv_without_what_it_prints,
};
use crate::vulkan::rhi::HostVulkanDevice;
use crate::vulkan::rhi::kernels::kernel_pipeline_shared_by_its_descriptor_rings::KernelPipelineSharedByItsDescriptorRings;
use crate::vulkan::rhi::kernels::pipeline_counting_in_its_shader::{
    PassCountingInItsShader, PipelineCountingInItsShader,
};
use crate::vulkan::rhi::kernels::pipelines_built_beside_the_frames::build_beside_the_frames;

use super::VulkanGraphicsKernelInner;
use super::pipeline_creation::{
    create_graphics_pipeline_with_cache, create_pipeline_layout, create_shader_modules,
    destroy_shader_modules, spirv_words_of,
};

/// A kernel's stage, printing nothing.
pub(super) struct StagePrintingNothing<'a> {
    stage: GraphicsShaderStage,
    entry_point: &'a str,
    spv: Cow<'a, [u8]>,
}

impl<'a> StagePrintingNothing<'a> {
    pub(super) fn of(stage: &GraphicsStage<'a>) -> Self {
        let printing_nothing = spirv_without_what_it_prints(&spirv_words_of(stage.spv));
        Self {
            stage: stage.stage,
            entry_point: stage.entry_point,
            spv: printing_nothing.map_or(Cow::Borrowed(stage.spv), |spirv| {
                Cow::Owned(bytes_of(&spirv))
            }),
        }
    }

    pub(super) fn as_a_stage(&self) -> GraphicsStage<'_> {
        GraphicsStage {
            stage: self.stage,
            spv: &self.spv,
            entry_point: self.entry_point,
        }
    }

    fn printed(&self) -> bool {
        matches!(self.spv, Cow::Owned(_))
    }
}

/// What the pipeline adding up a kernel's numbers is built from, and that pipeline once it is.
/// Shared by every kernel over the kernel's own pipeline.
pub(super) struct PipelineAddingUpWhatItTellsOnceBuilt {
    device: Arc<HostVulkanDevice>,
    /// The kernel's own pipeline, whose set layout this one is built over.
    kernels_own: Arc<KernelPipelineSharedByItsDescriptorRings>,
    pipeline_state: GraphicsPipelineState,
    label: String,
    /// The kernel's stages as they came, by the bytes and the entry point of each.
    stages: Vec<(GraphicsShaderStage, Vec<u8>, String)>,
    push_constants: GraphicsPushConstants,
    pipeline_cache_directory_of_its_project: Option<PathBuf>,
    /// Whether it was asked for, and so is built, being built, or waiting to be.
    asked_for: AtomicBool,
    /// Empty until it is built; `None` within for a shader that tells nothing, or that can't be
    /// made to count.
    built: OnceLock<Option<PipelineAddingUpWhatItTells>>,
}

struct PipelineAddingUpWhatItTells {
    pipeline: PipelineCountingInItsShader,
    names: Arc<[Arc<str>]>,
}

impl PipelineAddingUpWhatItTellsOnceBuilt {
    /// What `descriptor`'s kernel adds its numbers up by, where its pixels print anything, as
    /// `printing_nothing` tells, and `device` can add them up.
    pub(super) fn of(
        device: &Arc<HostVulkanDevice>,
        kernels_own: &Arc<KernelPipelineSharedByItsDescriptorRings>,
        descriptor: &GraphicsKernelDescriptor<'_>,
        printing_nothing: &[StagePrintingNothing<'_>],
        pipeline_cache_directory_of_its_project: Option<&Path>,
    ) -> Option<Arc<Self>> {
        let pixels_print = printing_nothing
            .iter()
            .any(|stage| stage.stage == GraphicsShaderStage::Fragment && stage.printed());
        if !pixels_print || !device.pixels_write_to_buffers() {
            return None;
        }
        Some(Arc::new(Self {
            device: Arc::clone(device),
            kernels_own: Arc::clone(kernels_own),
            pipeline_state: descriptor.pipeline_state.clone(),
            label: format!("{}, adding up what it tells", descriptor.label),
            stages: descriptor
                .stages
                .iter()
                .map(|stage| {
                    (
                        stage.stage,
                        stage.spv.to_vec(),
                        stage.entry_point.to_owned(),
                    )
                })
                .collect(),
            push_constants: descriptor.push_constants,
            pipeline_cache_directory_of_its_project: pipeline_cache_directory_of_its_project
                .map(Path::to_owned),
            asked_for: AtomicBool::new(false),
            built: OnceLock::new(),
        }))
    }

    /// The pipeline, once it is built; asks for it the first time, and never waits for it.
    fn built_or_asked_for(self: &Arc<Self>) -> Option<&PipelineAddingUpWhatItTells> {
        if let Some(built) = self.built.get() {
            return built.as_ref();
        }
        if !self.asked_for.swap(true, Ordering::Relaxed) {
            tracing::info!(
                pipeline = %self.label,
                "a recording adds up what this shader tells once the pipeline that does is built"
            );
            let weakly_held = Arc::downgrade(self);
            build_beside_the_frames(move || {
                // Nothing draws with a kernel let go of before its turn came.
                if let Some(once_built) = weakly_held.upgrade() {
                    once_built.build_it_once();
                }
            });
        }
        None
    }

    fn build_it_once(&self) {
        let began = Instant::now();
        let built = self.build().unwrap_or_else(|refusal| {
            tracing::warn!(pipeline = %self.label, %refusal, "a recording lacks the numbers a kernel tells");
            None
        });
        if built.is_some() {
            tracing::info!(
                pipeline = %self.label,
                took_ms = began.elapsed().as_millis() as u64,
                "a recording adds up what this shader tells from here on"
            );
        }
        // Empty until here, as only the first to ask has it built.
        let _ = self.built.set(built);
    }

    fn build(&self) -> Result<Option<PipelineAddingUpWhatItTells>> {
        let state = &self.pipeline_state;
        let writes_depth = state.depth_stencil.writes_depth();
        let mut names = None;
        let stages: Vec<_> = self
            .stages
            .iter()
            .map(|(stage, spv, entry_point)| {
                let words = spirv_words_of(spv);
                let rewritten = match stage {
                    GraphicsShaderStage::Fragment => {
                        spirv_adding_up_what_it_tells(&words, writes_depth).map(
                            |SpirvAddingUpWhatItTells { spirv, names: told }| {
                                names = Some(told);
                                spirv
                            },
                        )
                    }
                    GraphicsShaderStage::Vertex => spirv_without_what_it_prints(&words),
                };
                (*stage, bytes_of(&rewritten.unwrap_or(words)), entry_point)
            })
            .collect();
        let Some(names) = names else {
            return Ok(None);
        };
        let stages: Vec<_> = stages
            .iter()
            .map(|(stage, spv, entry_point)| GraphicsStage {
                stage: *stage,
                spv,
                entry_point,
            })
            .collect();
        let device = self.device.device();
        let pipeline = PipelineCountingInItsShader::build(
            &self.device,
            self.kernels_own.descriptor_set_layout,
            |set_layouts| create_pipeline_layout(device, set_layouts, self.push_constants),
            |pipeline_layout| {
                let shader_modules = create_shader_modules(device, &stages, &self.label)?;
                let pipeline = create_graphics_pipeline_with_cache(
                    device,
                    &shader_modules,
                    &stages,
                    pipeline_layout,
                    state,
                    &self.label,
                    self.pipeline_cache_directory_of_its_project.as_deref(),
                    self.device.shades_tiles_at_rates_of_their_own(),
                );
                destroy_shader_modules(device, &shader_modules);
                pipeline
            },
        )?;
        Ok(Some(PipelineAddingUpWhatItTells { pipeline, names }))
    }
}

impl VulkanGraphicsKernelInner {
    /// The kernel recorded so that it adds up the numbers its pixels tell from
    /// `byte_offset_of_its_counts` into the buffer of `descriptor_set`, and their names, in the
    /// order they are kept there. `None` for a kernel whose pixels tell none, or whose shader can't
    /// be made to count, and until the pipeline that counts is built, which the first call asks for.
    pub(crate) fn adding_up_what_it_tells_in(
        &self,
        descriptor_set: vk::DescriptorSet,
        byte_offset_of_its_counts: u32,
    ) -> Option<(PassCountingInItsShader, Arc<[Arc<str>]>)> {
        let PipelineAddingUpWhatItTells { pipeline, names } = self
            .adding_up_what_it_tells
            .as_ref()?
            .built_or_asked_for()?;
        Some((
            pipeline.counting_in(descriptor_set, byte_offset_of_its_counts),
            Arc::clone(names),
        ))
    }
}

fn bytes_of(spirv: &[u32]) -> Vec<u8> {
    spirv.iter().flat_map(|word| word.to_le_bytes()).collect()
}
