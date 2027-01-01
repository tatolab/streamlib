// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The native evaluator of a shader node island: each kernel the split rule
//! cuts the island into, compiled from its members' Slang and run in this
//! process on each frame the island's leading Image input takes, writing one
//! Image frame in a texture of the evaluating node's own output pool. A frame
//! on the project's beat is submitted with the rest of the beat's GPU work.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::core::compiler::compiler_ops::shader_node_island::{
    ShaderNodeIslandHandedToItsEvaluator, ShaderNodeIslandHostedHereComponent,
    ShaderNodeIslandWithItsFusedGroup, numbers_of_a_shader_node_input,
};
use crate::core::compiler::compiler_ops::shader_node_island_program::{
    ShaderNodeIslandKernel, ShaderNodeIslandMemberInput, ShaderNodeIslandProgram,
    ShaderNodeKernelImageArgument,
};
use crate::core::compiler::compiler_ops::shader_node_program::{
    SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE, ShaderNodeImageInputBacking,
    ShaderNodeImageInputExtent, ShaderNodeInputValueType, ShaderNodeProgram,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_work_of_one_native_node::{
    FrameOfANativeNode, GpuWorkOfOneNativeNode, TextureWrittenByANativeNode,
    WorkOfOneFrameOfANativeNode,
};
use crate::core::context::{
    BatchedComputeKernelDispatch, BatchedComputeKernelDispatchBinding, RuntimeContextFullAccess,
    RuntimeContextLimitedAccess, SurfaceBoundKernelBindingResource, TextureRegistration,
};
use crate::core::descriptors::NodeDescriptor;
use crate::core::error::{Error, Result};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::{GraphNode, GraphNodeWithComponents, ShaderNodeFusedGroupOfAnIsland};
use crate::core::nodes::DynGeneratedNode;
use crate::core::rhi::{ShaderCompilationTargetStage, TextureFormat};
use crate::iceoryx2::{
    InputMailboxes, InputMailboxesInner, MessageGroupBoundary, OutputWriter, OutputWriterInner,
};
use streamlib_ipc_types::{
    ChannelsBlockDescriptorBody, ChannelsBlockSampleType, DataChannelPayloadDescriptor,
    DataChannelPayloadDescriptorKind, ImageFrameDescriptorBody,
};

mod image_input_of_one_evaluation;

#[cfg(test)]
use image_input_of_one_evaluation::refusal_of_an_image_a_shader_node_does_not_take;
use image_input_of_one_evaluation::{ImageInputResolvedForOneEvaluation, resolve_one_image_input};

/// The key of the pool the Image the island writes is taken from.
const POOL_OF_THE_IMAGE_THE_ISLAND_WRITES: &str = "output";

/// The numbers one input port of the evaluator reads, a Float, a Color or a
/// Vector, and the value type it reads them as.
struct NumbersReadAtAnInputPort {
    value_type: ShaderNodeInputValueType,
    numbers: Vec<f32>,
}

/// The newest Image frame one input port of the evaluator has taken.
#[derive(Clone, Copy)]
struct ImageFrameTakenAtAnInputPort {
    image: ImageFrameDescriptorBody,
    timestamp_ns: i64,
    group_boundary: MessageGroupBoundary,
}

pub(crate) struct ShaderNodeNativeEvaluator {
    node_name: String,
    descriptor: NodeDescriptor,
    island: ShaderNodeIslandProgram,
    fused_group: Option<Arc<ShaderNodeFusedGroupOfAnIsland>>,
    island_handed_over: Option<Arc<ShaderNodeIslandHandedToItsEvaluator>>,
    output_writer: Option<OutputWriter>,
    input_mailboxes: Option<InputMailboxes>,
    /// The node's GPU work, from its setup to its teardown.
    gpu_work: Option<Arc<GpuWorkOfOneNativeNode>>,
    kernels_by_slang_source: HashMap<String, Arc<crate::vulkan::rhi::VulkanComputeKernel>>,
    newest_image_frame_by_input_port: HashMap<String, ImageFrameTakenAtAnInputPort>,
    numbers_by_input_port: HashMap<String, NumbersReadAtAnInputPort>,
    /// The timestamp of the first frame the node drew, from which each frame's
    /// `ImageInput.time` counts.
    first_frame_timestamp_ns: Option<i64>,
    refusal_last_logged: Option<String>,
}

impl ShaderNodeNativeEvaluator {
    /// The evaluator of the island shader node `node` hosts, or of `node`
    /// alone running `program` when it hosts none; each input of numbers starts
    /// at its pin value, else its declared default, else zero.
    pub(crate) fn for_the_node(
        node: &GraphNode,
        descriptor: NodeDescriptor,
        program: ShaderNodeProgram,
    ) -> Self {
        let (island, fused_group, island_handed_over) =
            match node.get::<ShaderNodeIslandHostedHereComponent>() {
                Some(hosted) => (
                    hosted.island.clone(),
                    Some(Arc::clone(&hosted.fused_group)),
                    Some(Arc::clone(&hosted.handed_to_its_evaluator)),
                ),
                None => (
                    ShaderNodeIslandProgram::of_one_node(
                        node.display_name.clone(),
                        program,
                        |port, value_type| numbers_of_a_shader_node_input(node, port, value_type),
                    ),
                    None,
                    None,
                ),
            };
        let numbers_by_input_port =
            the_numbers_each_input_port_of_an_island_reads(&island, |_| None);
        Self {
            node_name: node.id.to_string(),
            descriptor,
            island,
            fused_group,
            island_handed_over,
            output_writer: None,
            input_mailboxes: None,
            gpu_work: None,
            kernels_by_slang_source: HashMap::new(),
            newest_image_frame_by_input_port: HashMap::new(),
            numbers_by_input_port,
            first_frame_timestamp_ns: None,
            refusal_last_logged: None,
        }
    }

    /// Take the island last handed to this evaluator, if one was, in place of the one it
    /// evaluates: each input of numbers both read goes on reading the value it reads now, a new
    /// one starts at the value the island was placed with, and the newest frame of an Image
    /// input the new island no longer reads is let go, as is each picture stored between the
    /// kernels of the old one.
    fn take_the_island_handed_over(&mut self) {
        let Some(ShaderNodeIslandWithItsFusedGroup {
            island,
            fused_group,
        }) = self
            .island_handed_over
            .as_ref()
            .and_then(|handed_over| handed_over.take())
        else {
            return;
        };
        let numbers_read_before = std::mem::take(&mut self.numbers_by_input_port);
        self.numbers_by_input_port =
            the_numbers_each_input_port_of_an_island_reads(&island, |input_port| {
                numbers_read_before
                    .get(input_port)
                    .map(|read| read.numbers.clone())
            });
        self.island = island;
        let image_input_ports_read: HashSet<String> = self
            .image_input_ports_read()
            .into_iter()
            .map(|(input_port, _, _)| input_port)
            .collect();
        self.newest_image_frame_by_input_port
            .retain(|input_port, _| image_input_ports_read.contains(input_port));
        self.fused_group = Some(fused_group);
        self.refusal_last_logged = None;
        if let Some(gpu_work) = &self.gpu_work {
            gpu_work.let_go_of_each_pool_but(POOL_OF_THE_IMAGE_THE_ISLAND_WRITES);
        }
    }

    /// The members of the island it evaluates now, by name.
    #[cfg(test)]
    pub(crate) fn the_members_it_evaluates(&self) -> Vec<String> {
        self.island.member_names()
    }

    /// The numbers input `input_port` of the island reads now.
    #[cfg(test)]
    pub(crate) fn the_numbers_an_input_reads(&self, input_port: &str) -> Option<&[f32]> {
        self.numbers_by_input_port
            .get(input_port)
            .map(|read| read.numbers.as_slice())
    }

    /// Each Image input port the island reads, with the member and its own
    /// port reading it.
    fn image_input_ports_read(&self) -> Vec<(String, String, String)> {
        self.island
            .members()
            .iter()
            .flat_map(|member| {
                member.inputs.iter().zip(&member.program.inputs).filter_map(
                    move |(input, signature_input)| match input {
                        ShaderNodeIslandMemberInput::ImageReadAt(input_port) => Some((
                            input_port.clone(),
                            member.node_name.clone(),
                            signature_input.port.clone(),
                        )),
                        _ => None,
                    },
                )
            })
            .collect()
    }

    /// Take every message waiting at the inputs, answering whether the input
    /// port each evaluation waits on took a new frame.
    fn take_every_waiting_message(&mut self) -> Result<bool> {
        let Some(input_mailboxes) = self.input_mailboxes.as_ref() else {
            return Ok(false);
        };
        let the_input_port_each_evaluation_waits_on = self
            .island
            .the_input_port_each_evaluation_waits_on()
            .to_string();
        let mut the_waited_on_port_took_a_frame = false;
        for (input_port, _, _) in self.image_input_ports_read() {
            if !input_mailboxes.has_port(&input_port) {
                continue;
            }
            while let Some(message) = input_mailboxes.read_raw(&input_port)? {
                if message.payload_descriptor.kind
                    != DataChannelPayloadDescriptorKind::ImageFrame as u32
                {
                    continue;
                }
                self.newest_image_frame_by_input_port.insert(
                    input_port.clone(),
                    ImageFrameTakenAtAnInputPort {
                        image: ImageFrameDescriptorBody::from_descriptor_body(
                            &message.payload_descriptor.body,
                        ),
                        timestamp_ns: message.timestamp_ns,
                        group_boundary: message.group_boundary,
                    },
                );
                the_waited_on_port_took_a_frame |=
                    input_port == the_input_port_each_evaluation_waits_on;
            }
        }
        for (input_port, read) in &mut self.numbers_by_input_port {
            if !input_mailboxes.has_port(input_port) {
                continue;
            }
            while let Some(message) = input_mailboxes.read_raw(input_port)? {
                if let Some(numbers) =
                    last_sample_of_each_channel(message.payload_descriptor, message.payload.bytes())
                        .and_then(|channel_values| {
                            read.value_type
                                .numbers_a_control_message_carries(&channel_values)
                        })
                {
                    read.numbers = numbers;
                }
            }
        }
        Ok(the_waited_on_port_took_a_frame)
    }

    /// Draw the newest frame at each Image input port and write the Image
    /// drawn, stamped with the frame each evaluation waits on; nothing while
    /// an Image input has taken no frame.
    fn evaluate_the_newest_frames(&mut self) -> Result<()> {
        let gpu_work = self.gpu_work.clone().ok_or_else(|| {
            Error::Runtime(format!(
                "shader node `{}` ran before its setup",
                self.node_name
            ))
        })?;
        let output_writer = self.output_writer.clone().ok_or_else(|| {
            Error::Runtime(format!(
                "shader node `{}` has no output writer",
                self.node_name
            ))
        })?;
        let output_port = self.island.output_member().program.output_port.clone();
        let input_mailboxes = self.input_mailboxes.clone();
        let the_input_port_each_evaluation_waits_on = self
            .island
            .the_input_port_each_evaluation_waits_on()
            .to_string();
        gpu_work.run_a_frame(
            || {
                input_mailboxes.as_ref().is_some_and(|input_mailboxes| {
                    input_mailboxes.has_data(&the_input_port_each_evaluation_waits_on)
                })
            },
            |frame| {
                self.draw_the_newest_frames(frame, |waited_on_frame, drawn| {
                    output_writer.write_bytes_described_by(
                        &output_port,
                        &[],
                        waited_on_frame.timestamp_ns,
                        waited_on_frame.group_boundary,
                        DataChannelPayloadDescriptor::image_frame(drawn),
                    )
                })
            },
        )
    }

    /// Run every kernel of the island over the newest frame at each Image
    /// input port as the work of `frame`, handing the Image drawn, with the
    /// frame it waited on, to `write_the_image`; nothing while an input has
    /// taken no frame, or every texture of a pool is held.
    fn draw_the_newest_frames(
        &mut self,
        frame: FrameOfANativeNode<'_>,
        write_the_image: impl FnOnce(
            ImageFrameTakenAtAnInputPort,
            ImageFrameDescriptorBody,
        ) -> Result<()>,
    ) -> Result<()> {
        let gpu = frame.node().gpu();
        let mut resolved_inputs: HashMap<String, ImageInputResolvedForOneEvaluation> =
            HashMap::new();
        for (input_port, member_name, member_port) in self.image_input_ports_read() {
            let Some(image_frame) = self.newest_image_frame_by_input_port.get(&input_port) else {
                return Ok(());
            };
            let resolved =
                resolve_one_image_input(gpu, &member_name, &member_port, &image_frame.image)?;
            resolved_inputs.insert(input_port, resolved);
        }
        let waited_on_frame = *self
            .newest_image_frame_by_input_port
            .get(self.island.the_input_port_each_evaluation_waits_on())
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "shader node `{}` evaluated with no frame",
                    self.node_name
                ))
            })?;
        let frame_time_seconds = self.seconds_from_the_first_frame_to(waited_on_frame.timestamp_ns);
        let output_extent_of_each_member = self.island.output_extent_of_each_member(|input_port| {
            resolved_inputs.get(input_port).map_or((0, 0), |resolved| {
                (resolved.extent.width, resolved.extent.height)
            })
        });
        let kernels = self
            .island
            .kernels_under_the_split_rule(&output_extent_of_each_member);
        let output_format_of_each_member = self.island.output_format_of_each_member(|input_port| {
            resolved_inputs
                .get(input_port)
                .map_or(TextureFormat::Rgba8Unorm, |resolved| resolved.format)
        });

        let island_output_member = self.island.members().len() - 1;
        let mut texture_written_by_member: HashMap<usize, TextureWrittenByANativeNode> =
            HashMap::new();
        for kernel in &kernels {
            let member = kernel.output_member();
            let pool_key = if member == island_output_member {
                POOL_OF_THE_IMAGE_THE_ISLAND_WRITES.to_string()
            } else {
                format!("stored-member-{member}")
            };
            let Some(texture) = frame.node().the_next_texture_of_the_pool(
                &pool_key,
                output_extent_of_each_member[member],
                output_format_of_each_member[member],
            )?
            else {
                return Ok(());
            };
            texture_written_by_member.insert(member, texture);
        }

        let mut dispatches = Vec::with_capacity(kernels.len());
        for (kernel_index, kernel) in kernels.iter().enumerate() {
            dispatches.push(self.dispatch_of_one_kernel(
                frame.node(),
                kernel_index,
                kernel,
                &resolved_inputs,
                &texture_written_by_member,
                &output_extent_of_each_member,
                &output_format_of_each_member,
                frame_time_seconds,
            )?);
        }
        if let Some(fused_group) = &self.fused_group {
            fused_group.note_an_evaluation_of_the_kernels(
                kernels
                    .iter()
                    .map(|kernel| {
                        kernel
                            .members
                            .iter()
                            .map(|&member| self.island.members()[member].node_name.clone())
                            .collect()
                    })
                    .collect(),
            );
        }
        let output = texture_written_by_member
            .remove(&island_output_member)
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "shader node `{}`: no kernel wrote the island's output",
                    self.node_name
                ))
            })?;
        let (width, height) = output_extent_of_each_member[island_output_member];
        let format = output_format_of_each_member[island_output_member];
        let textures_read: Vec<(String, TextureRegistration)> = resolved_inputs
            .values()
            .filter_map(|input| match &input.surface_bound_resource {
                SurfaceBoundKernelBindingResource::SampledTexture(registration) => {
                    Some((input.surface_id.clone(), registration.clone()))
                }
                _ => None,
            })
            .collect();
        let claims_against_producer_reuse: Vec<_> = resolved_inputs
            .into_values()
            .map(|input| input.claim_against_producer_reuse)
            .collect();
        frame.submit(
            WorkOfOneFrameOfANativeNode {
                dispatches,
                output,
                textures_read,
                held_until_run: Box::new(claims_against_producer_reuse),
            },
            |slot| {
                write_the_image(
                    waited_on_frame,
                    ImageFrameDescriptorBody {
                        slot,
                        width,
                        height,
                        format: format as u32,
                        color: waited_on_frame.image.color,
                        color_space: waited_on_frame.image.color_space,
                    },
                )
            },
        )
    }

    fn dispatch_of_one_kernel(
        &mut self,
        gpu_work: &GpuWorkOfOneNativeNode,
        kernel_index: usize,
        kernel: &ShaderNodeIslandKernel,
        resolved_inputs: &HashMap<String, ImageInputResolvedForOneEvaluation>,
        texture_written_by_member: &HashMap<usize, TextureWrittenByANativeNode>,
        output_extent_of_each_member: &[(u32, u32)],
        output_format_of_each_member: &[TextureFormat],
        frame_time_seconds: f32,
    ) -> Result<BatchedComputeKernelDispatch> {
        let texture_written_by = |member: usize| {
            texture_written_by_member
                .get(&member)
                .map(|texture| texture.registration.clone())
                .ok_or_else(|| {
                    Error::Runtime(format!(
                        "shader node `{}`: member {member} has no texture to write",
                        self.node_name
                    ))
                })
        };
        let mut backings = Vec::with_capacity(kernel.image_arguments.len());
        let mut extents = Vec::with_capacity(kernel.image_arguments.len());
        let mut bindings = vec![BatchedComputeKernelDispatchBinding {
            binding: 0,
            surface_bound_resource: SurfaceBoundKernelBindingResource::StorageImage(
                texture_written_by(kernel.output_member())?,
            ),
        }];
        for (image_argument_index, image_argument) in kernel.image_arguments.iter().enumerate() {
            let (backing, extent, surface_bound_resource) = match image_argument {
                ShaderNodeKernelImageArgument::ReadAt(input_port) => {
                    let resolved = resolved_inputs.get(input_port).ok_or_else(|| {
                        Error::Runtime(format!(
                            "shader node `{}`: input port `{input_port}` has no frame",
                            self.node_name
                        ))
                    })?;
                    (
                        resolved.backing,
                        resolved.extent,
                        resolved.surface_bound_resource.clone(),
                    )
                }
                ShaderNodeKernelImageArgument::StoredOutputOf(member) => {
                    let (width, height) = output_extent_of_each_member[*member];
                    let stored_format = output_format_of_each_member[*member];
                    let backing =
                        ShaderNodeImageInputBacking::of_a_registered_texture_of(stored_format)
                            .ok_or_else(|| {
                                Error::Runtime(format!(
                                    "shader node `{}`: member {member} stored a {} Image, which no \
                                 shader node reads",
                                    self.node_name,
                                    stored_format.wire_name()
                                ))
                            })?;
                    (
                        backing,
                        ShaderNodeImageInputExtent {
                            width,
                            height,
                            row_pitch_in_pixels: width,
                        },
                        SurfaceBoundKernelBindingResource::SampledTexture(texture_written_by(
                            *member,
                        )?),
                    )
                }
            };
            backings.push(backing);
            extents.push(extent);
            bindings.push(BatchedComputeKernelDispatchBinding {
                binding: image_argument_index as u32 + 1,
                surface_bound_resource,
            });
        }
        let numbers: Vec<f32> = kernel
            .number_arguments()
            .iter()
            .flat_map(|argument| {
                let numbers_read =
                    match &self.island.members()[argument.member].inputs[argument.input_index] {
                        ShaderNodeIslandMemberInput::NumbersReadAt { input_port, .. } => self
                            .numbers_by_input_port
                            .get(input_port)
                            .map(|read| read.numbers.as_slice()),
                        _ => None,
                    }
                    .unwrap_or_default();
                (0..argument.number_count)
                    .map(move |part| numbers_read.get(part).copied().unwrap_or_default())
            })
            .collect();
        let (output_width, output_height) = output_extent_of_each_member[kernel.output_member()];
        let compiled_kernel = self.kernel_for(
            gpu_work,
            kernel_index,
            kernel,
            &backings,
            output_format_of_each_member[kernel.output_member()],
        )?;
        bindings.retain(|binding| {
            compiled_kernel
                .bindings()
                .iter()
                .any(|kept| kept.binding == binding.binding)
        });
        let shaders_it_evaluates: Vec<&str> = kernel
            .members
            .iter()
            .map(|&member| self.island.members()[member].node_name.as_str())
            .collect();
        Ok(BatchedComputeKernelDispatch {
            name: Some(shaders_it_evaluates.join(", ")),
            kernel: compiled_kernel,
            bindings,
            push_constants: kernel.push_constants(
                (output_width, output_height),
                frame_time_seconds,
                &extents,
                &numbers,
            ),
            group_count_x: output_width.div_ceil(SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE),
            group_count_y: output_height.div_ceil(SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE),
            group_count_z: 1,
        })
    }

    /// The seconds of project time from the first frame the node drew to the
    /// frame stamped `timestamp_ns`: every frame's own time, counted from the
    /// node's start so it stays precise as a 32-bit float.
    fn seconds_from_the_first_frame_to(&mut self, timestamp_ns: i64) -> f32 {
        let first = *self.first_frame_timestamp_ns.get_or_insert(timestamp_ns);
        (timestamp_ns.saturating_sub(first).max(0) as f64 * 1e-9) as f32
    }

    fn kernel_for(
        &mut self,
        gpu_work: &GpuWorkOfOneNativeNode,
        kernel_index: usize,
        kernel: &ShaderNodeIslandKernel,
        image_argument_backings: &[ShaderNodeImageInputBacking],
        output_format: TextureFormat,
    ) -> Result<Arc<crate::vulkan::rhi::VulkanComputeKernel>> {
        let slang_source = kernel.compute_kernel_slang_source(
            &self.island,
            kernel_index,
            image_argument_backings,
            output_format,
        );
        if let Some(compiled) = self.kernels_by_slang_source.get(&slang_source) {
            return Ok(Arc::clone(compiled));
        }
        let entry_point = ShaderNodeIslandKernel::entry_point(kernel_index);
        let member_names: Vec<&str> = kernel
            .members
            .iter()
            .map(|&member| self.island.members()[member].node_name.as_str())
            .collect();
        let spirv = gpu_work
            .gpu()
            .compile_slang_shader_source_to_spirv(
                &slang_source,
                ShaderCompilationTargetStage::Compute,
                &entry_point,
                &entry_point,
            )
            .map_err(|refusal| {
                Error::GpuError(format!(
                    "shader node `{}`: the Slang source of {} does not compile: {refusal}",
                    self.node_name,
                    member_names.join(", ")
                ))
            })?;
        let compiled = gpu_work.compute_kernel(
            &spirv,
            kernel.push_constant_byte_len() as u32,
            &ShaderNodeIslandKernel::declared_bindings_the_compiled_kernel_kept(
                image_argument_backings,
                &crate::core::rhi::derive_bindings_from_spirv(&spirv)?.0,
            ),
            &entry_point,
        )?;
        self.kernels_by_slang_source
            .insert(slang_source, Arc::clone(&compiled));
        Ok(compiled)
    }

    fn log_a_refusal_once_until_it_changes(&mut self, refusal: &Error) {
        let refusal = refusal.to_string();
        if self.refusal_last_logged.as_deref() != Some(refusal.as_str()) {
            tracing::warn!(node = %self.node_name, %refusal, "shader node wrote no frame");
            self.refusal_last_logged = Some(refusal);
        }
    }
}

/// The numbers each input port of `island` that takes numbers reads: what `reading_now` gives
/// for its port, else the value the island starts it at.
fn the_numbers_each_input_port_of_an_island_reads(
    island: &ShaderNodeIslandProgram,
    reading_now: impl Fn(&str) -> Option<Vec<f32>>,
) -> HashMap<String, NumbersReadAtAnInputPort> {
    island
        .members()
        .iter()
        .flat_map(|member| member.inputs.iter().zip(&member.program.inputs))
        .filter_map(|(input, signature_input)| match input {
            ShaderNodeIslandMemberInput::NumbersReadAt {
                input_port,
                numbers_until_one_is_read,
            } => Some((
                input_port.clone(),
                NumbersReadAtAnInputPort {
                    value_type: signature_input.value_type.clone(),
                    numbers: reading_now(input_port)
                        .unwrap_or_else(|| numbers_until_one_is_read.clone()),
                },
            )),
            _ => None,
        })
        .collect()
}

/// The last sample of each channel of the Channels block a message carries,
/// channel after channel; `None` for any other message, or a block of no
/// samples.
fn last_sample_of_each_channel(
    payload_descriptor: DataChannelPayloadDescriptor,
    payload: &[u8],
) -> Option<Vec<f64>> {
    if payload_descriptor.kind != DataChannelPayloadDescriptorKind::ChannelsBlock as u32 {
        return None;
    }
    let body = ChannelsBlockDescriptorBody::from_descriptor_body(&payload_descriptor.body);
    let sample_type = ChannelsBlockSampleType::from_wire(body.sample_type)?;
    let sample_byte_len = sample_type.sample_byte_len();
    let samples_per_channel = body.samples_per_channel as usize;
    if samples_per_channel == 0 || body.channel_count == 0 {
        return None;
    }
    (0..body.channel_count as usize)
        .map(|channel| {
            let last_sample_start =
                (channel * samples_per_channel + samples_per_channel - 1) * sample_byte_len;
            let last_sample =
                payload.get(last_sample_start..last_sample_start + sample_byte_len)?;
            match sample_type {
                ChannelsBlockSampleType::F32 => {
                    Some(f64::from(f32::from_le_bytes(last_sample.try_into().ok()?)))
                }
                ChannelsBlockSampleType::F64 => {
                    Some(f64::from_le_bytes(last_sample.try_into().ok()?))
                }
            }
        })
        .collect()
}

impl DynGeneratedNode for ShaderNodeNativeEvaluator {
    fn __generated_setup(&mut self, ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        let output_frames_kept_by_its_output_links = self
            .iceoryx2_output_writer_inner()
            .map(|output_writer| Arc::clone(output_writer.output_frames_kept_by_its_output_links()))
            .unwrap_or_default();
        self.gpu_work = Some(Arc::new(GpuWorkOfOneNativeNode::of_the_node(
            self.node_name.clone(),
            ctx.gpu_limited_access().clone(),
            Arc::clone(&ctx.host_base().project_clock),
            output_frames_kept_by_its_output_links,
            ctx.host_base().graphics_time_of_the_node(),
        )));
        Ok(())
    }

    fn __generated_teardown(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        self.kernels_by_slang_source.clear();
        if let Some(gpu_work) = self.gpu_work.take() {
            gpu_work.tear_down();
        }
        Ok(())
    }

    fn process(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        if let Some(gpu_work) = &self.gpu_work {
            gpu_work.refuse_once_its_gpu_work_failed()?;
        }
        self.take_the_island_handed_over();
        if !self.take_every_waiting_message()? {
            return Ok(());
        }
        match self.evaluate_the_newest_frames() {
            Ok(()) => {
                self.refusal_last_logged = None;
                Ok(())
            }
            Err(refusal) => {
                self.log_a_refusal_once_until_it_changes(&refusal);
                Ok(())
            }
        }
    }

    fn start(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Err(Error::Runtime(
            "a shader node is reactive, so it is never started by hand".into(),
        ))
    }

    fn stop(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Err(Error::Runtime(
            "a shader node is reactive, so it is never stopped by hand".into(),
        ))
    }

    fn name(&self) -> &str {
        &self.node_name
    }

    fn descriptor(&self) -> Option<NodeDescriptor> {
        Some(self.descriptor.clone())
    }

    fn execution_config(&self) -> ExecutionConfig {
        ExecutionConfig::new(ProcessExecution::Reactive)
    }

    fn has_iceoryx2_outputs(&self) -> bool {
        true
    }

    fn has_iceoryx2_inputs(&self) -> bool {
        true
    }

    fn set_iceoryx2_resources(
        &mut self,
        output_writer: Option<OutputWriter>,
        input_mailboxes: Option<InputMailboxes>,
    ) -> Result<()> {
        if output_writer.is_some() {
            self.output_writer = output_writer;
        }
        if input_mailboxes.is_some() {
            self.input_mailboxes = input_mailboxes;
        }
        Ok(())
    }

    fn iceoryx2_output_writer_inner(&self) -> Option<Arc<OutputWriterInner>> {
        self.output_writer
            .as_ref()
            .and_then(OutputWriter::inner_arc)
    }

    fn iceoryx2_input_mailboxes_inner(&self) -> Option<Arc<InputMailboxesInner>> {
        self.input_mailboxes
            .as_ref()
            .and_then(InputMailboxes::inner_arc)
    }

    /// Read each input of numbers of the island no link feeds as its value in `input_values`,
    /// keyed by the input port it is read at, and one `input_values` holds no value of its type
    /// for as 0, as a freshly built island reads it; a linked input goes on reading its link. An
    /// island handed over and not yet taken is taken first, so the values reach the island it
    /// evaluates from then on.
    fn set_unlinked_input_values(
        &mut self,
        input_values: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<()> {
        self.take_the_island_handed_over();
        let input_mailboxes = self.input_mailboxes.as_ref();
        for (input_port, read) in &mut self.numbers_by_input_port {
            if input_mailboxes
                .is_some_and(|input_mailboxes| input_mailboxes.is_fed_by_a_link(input_port))
            {
                continue;
            }
            read.numbers = read
                .value_type
                .numbers_a_stored_value_holds(input_values.get(input_port));
        }
        Ok(())
    }

    fn to_runtime_json(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(all(test, unix))]
mod tests;
