// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shader node island's program: the shader nodes one evaluator runs, the
//! kernels the split rule cuts them into, and the Slang of each kernel.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::shader_node_island::ImageAShaderNodeReads;
use super::shader_node_program::{
    SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE, SHADER_NODE_OUTPUT_BINDING_NAME,
    SHADER_NODE_PUSH_CONSTANT_BYTES_AT_MOST, SHADER_NODE_PUSH_CONSTANT_HEADER_WORDS,
    ShaderNodeImageInputBacking, ShaderNodeImageInputExtent, ShaderNodeInputValueType,
    ShaderNodeProgram, output_format_of_a_shader_node_reading,
};
use crate::core::rhi::{
    ComputeBindingDeclaration, ComputeBindingKind, ComputeBindingSpec, TextureFormat,
};

/// Where one input of an island member takes its value from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ShaderNodeIslandMemberInput {
    /// The Image the island member at this index computes.
    ImageFromTheMember(usize),
    /// The Image frames arriving at this input port of the evaluator.
    ImageReadAt(String),
    /// The values of numbers, a Float, a Color or a Vector, arriving at this
    /// input port of the evaluator, its parts these until the first arrives.
    NumbersReadAt {
        input_port: String,
        numbers_until_one_is_read: Vec<f32>,
    },
}

/// One shader node of an island: its program, and where each of its inputs,
/// in signature order, takes its value from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShaderNodeIslandMember {
    pub(crate) node_name: String,
    pub(crate) program: ShaderNodeProgram,
    pub(crate) inputs: Vec<ShaderNodeIslandMemberInput>,
}

/// The shader nodes one evaluator runs, in evaluation order: each member is
/// read by exactly one later member, and the last writes the island's output.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShaderNodeIslandProgram {
    members: Vec<ShaderNodeIslandMember>,
}

/// Where one Image argument of a kernel is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShaderNodeKernelImageArgument {
    /// The newest frame at this input port of the evaluator.
    ReadAt(String),
    /// The Image an earlier kernel of the same evaluation stored for the
    /// member at this index.
    StoredOutputOf(usize),
}

/// One kernel of an island's evaluation: the members it fuses, in evaluation
/// order, the last writing its output, and the arguments it binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderNodeIslandKernel {
    pub(crate) members: Vec<usize>,
    pub(crate) image_arguments: Vec<ShaderNodeKernelImageArgument>,
    number_arguments: Vec<ShaderNodeKernelNumbersArgument>,
}

/// What one kernel is compiled from, for the Images it reads and the one it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderNodeKernelSource {
    pub(crate) slang_source: String,
    pub(crate) entry_point: String,
    pub(crate) push_constant_byte_len: u32,
    pub(crate) image_argument_backings: Vec<ShaderNodeImageInputBacking>,
    /// The shader nodes it evaluates, by name, for a refusal to name.
    pub(crate) member_names: Vec<String>,
}

/// One argument of numbers of a kernel: the input at `input_index`, in
/// signature order, of the member at `member`, carrying `number_count`
/// numbers, one push constant apiece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShaderNodeKernelNumbersArgument {
    pub(crate) member: usize,
    pub(crate) input_index: usize,
    pub(crate) number_count: usize,
}

impl ShaderNodeIslandProgram {
    /// The island of one shader node, every input read at the port of its own
    /// name, each value of numbers starting at what `numbers_until_one_is_read`
    /// gives for its port and value type.
    pub(crate) fn of_one_node(
        node_name: String,
        program: ShaderNodeProgram,
        numbers_until_one_is_read: impl Fn(&str, &ShaderNodeInputValueType) -> Vec<f32>,
    ) -> Self {
        let inputs = program
            .inputs
            .iter()
            .map(|input| match input.value_type {
                ShaderNodeInputValueType::ImageFrame => {
                    ShaderNodeIslandMemberInput::ImageReadAt(input.port.clone())
                }
                ShaderNodeInputValueType::Numbers(_) => {
                    ShaderNodeIslandMemberInput::NumbersReadAt {
                        input_port: input.port.clone(),
                        numbers_until_one_is_read: numbers_until_one_is_read(
                            &input.port,
                            &input.value_type,
                        ),
                    }
                }
            })
            .collect();
        Self {
            members: vec![ShaderNodeIslandMember {
                node_name,
                program,
                inputs,
            }],
        }
    }

    /// The island of `members` in evaluation order, refusing one where a
    /// member reads a later one, an input's value type or count of numbers
    /// differs from its signature's, or a member other than the last is not
    /// read exactly once.
    pub(crate) fn of_the_members(
        members: Vec<ShaderNodeIslandMember>,
    ) -> std::result::Result<Self, String> {
        if members.is_empty() {
            return Err("a shader node island has at least one member".into());
        }
        let mut times_each_member_is_read = vec![0usize; members.len()];
        for (member_index, member) in members.iter().enumerate() {
            if member.inputs.len() != member.program.inputs.len() {
                return Err(format!(
                    "shader node `{}` takes {} inputs, and its island names {}",
                    member.node_name,
                    member.program.inputs.len(),
                    member.inputs.len()
                ));
            }
            for (input, signature_input) in member.inputs.iter().zip(&member.program.inputs) {
                let numbers_read = match input {
                    ShaderNodeIslandMemberInput::NumbersReadAt {
                        numbers_until_one_is_read,
                        ..
                    } => numbers_until_one_is_read.len(),
                    _ => 0,
                };
                let input_is_an_image =
                    !matches!(input, ShaderNodeIslandMemberInput::NumbersReadAt { .. });
                if input_is_an_image
                    != (signature_input.value_type == ShaderNodeInputValueType::ImageFrame)
                    || numbers_read != signature_input.value_type.number_count()
                {
                    return Err(format!(
                        "shader node `{}`: its island reads input `{}` as the wrong value type",
                        member.node_name, signature_input.port
                    ));
                }
                if let ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) = input {
                    if *read_member >= member_index {
                        return Err(format!(
                            "shader node `{}` reads a member evaluated after it",
                            member.node_name
                        ));
                    }
                    times_each_member_is_read[*read_member] += 1;
                }
            }
        }
        let output_member_index = members.len() - 1;
        if let Some(member_index) =
            times_each_member_is_read
                .iter()
                .enumerate()
                .position(|(member_index, &times_read)| {
                    (member_index == output_member_index) != (times_read == 0) || times_read > 1
                })
        {
            return Err(format!(
                "shader node `{}` is read {} times inside its island; every member but the \
                 island's output is read exactly once",
                members[member_index].node_name, times_each_member_is_read[member_index]
            ));
        }
        Ok(Self { members })
    }

    /// The members in evaluation order.
    pub(crate) fn members(&self) -> &[ShaderNodeIslandMember] {
        &self.members
    }

    /// The name of each member, in the order they are evaluated.
    #[cfg(test)]
    pub(crate) fn member_names(&self) -> Vec<String> {
        self.members
            .iter()
            .map(|member| member.node_name.clone())
            .collect()
    }

    /// The member that writes the island's output.
    pub(crate) fn output_member(&self) -> &ShaderNodeIslandMember {
        &self.members[self.members.len() - 1]
    }

    /// The input port whose new frame starts an evaluation: reached from the
    /// output member through each member's first Image input.
    pub(crate) fn the_input_port_each_evaluation_waits_on(&self) -> &str {
        let mut member_index = self.members.len() - 1;
        loop {
            match self.first_image_input_of(member_index) {
                ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) => {
                    member_index = *read_member;
                }
                ShaderNodeIslandMemberInput::ImageReadAt(input_port) => return input_port,
                ShaderNodeIslandMemberInput::NumbersReadAt { .. } => {
                    unreachable!("a member's first Image input is an Image")
                }
            }
        }
    }

    fn first_image_input_of(&self, member_index: usize) -> &ShaderNodeIslandMemberInput {
        let member = &self.members[member_index];
        member
            .inputs
            .iter()
            .find(|input| !matches!(input, ShaderNodeIslandMemberInput::NumbersReadAt { .. }))
            .unwrap_or_else(|| unreachable!("a shader node takes at least one Image"))
    }

    /// The extent of the Image each member computes: that of its first Image
    /// input, where `extent_read_at` gives the extent of a frame at an input port.
    pub(crate) fn output_extent_of_each_member(
        &self,
        extent_read_at: impl Fn(&str) -> (u32, u32),
    ) -> Vec<(u32, u32)> {
        let mut output_extents: Vec<(u32, u32)> = Vec::with_capacity(self.members.len());
        for member_index in 0..self.members.len() {
            let extent = match self.first_image_input_of(member_index) {
                ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) => {
                    output_extents[*read_member]
                }
                ShaderNodeIslandMemberInput::ImageReadAt(input_port) => extent_read_at(input_port),
                ShaderNodeIslandMemberInput::NumbersReadAt { .. } => unreachable!(),
            };
            output_extents.push(extent);
        }
        output_extents
    }

    /// The texture format of the Image each member computes: the one its first Image input
    /// sets, where `format_read_at` gives the format of a frame at an input port.
    pub(crate) fn output_format_of_each_member(
        &self,
        format_read_at: impl Fn(&str) -> TextureFormat,
    ) -> Vec<TextureFormat> {
        let mut output_formats: Vec<TextureFormat> = Vec::with_capacity(self.members.len());
        for member_index in 0..self.members.len() {
            let first_image_format = match self.first_image_input_of(member_index) {
                ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) => {
                    output_formats[*read_member]
                }
                ShaderNodeIslandMemberInput::ImageReadAt(input_port) => format_read_at(input_port),
                ShaderNodeIslandMemberInput::NumbersReadAt { .. } => unreachable!(),
            };
            output_formats.push(output_format_of_a_shader_node_reading(first_image_format));
        }
        output_formats
    }

    /// The kernels one evaluation runs, in order. A member is fused into the
    /// kernel of the member reading it unless that member samples beyond its
    /// own pixel, the two extents differ, or the fused push constants would
    /// pass [`SHADER_NODE_PUSH_CONSTANT_BYTES_AT_MOST`]; a member not fused
    /// has its Image stored for the kernel reading it.
    pub(crate) fn kernels_under_the_split_rule(
        &self,
        output_extent_of_each_member: &[(u32, u32)],
    ) -> Vec<ShaderNodeIslandKernel> {
        let mut kernel_output_member_of_each_member: Vec<usize> = (0..self.members.len()).collect();
        for (reading_member, member) in self.members.iter().enumerate() {
            for input in &member.inputs {
                let ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) = *input else {
                    continue;
                };
                if member.program.samples_beyond_its_own_pixel()
                    || output_extent_of_each_member[read_member]
                        != output_extent_of_each_member[reading_member]
                {
                    continue;
                }
                let fused: Vec<usize> = (0..self.members.len())
                    .filter(|&candidate| {
                        let kernel_output = kernel_output_member_of_each_member[candidate];
                        kernel_output == read_member || kernel_output == reading_member
                    })
                    .collect();
                if self
                    .kernel_of(reading_member, fused)
                    .push_constant_byte_len()
                    > SHADER_NODE_PUSH_CONSTANT_BYTES_AT_MOST
                {
                    continue;
                }
                for kernel_output in &mut kernel_output_member_of_each_member {
                    if *kernel_output == read_member {
                        *kernel_output = reading_member;
                    }
                }
            }
        }
        let mut kernel_output_members: Vec<usize> = kernel_output_member_of_each_member.clone();
        kernel_output_members.sort_unstable();
        kernel_output_members.dedup();
        kernel_output_members
            .into_iter()
            .map(|kernel_output| {
                let members = (0..self.members.len())
                    .filter(|&member| kernel_output_member_of_each_member[member] == kernel_output)
                    .collect();
                self.kernel_of(kernel_output, members)
            })
            .collect()
    }

    /// The extent and the format of the Image each member computes, reading `images_read` at the
    /// input ports, each of which it holds.
    pub(crate) fn the_images_its_members_compute(
        &self,
        images_read: &HashMap<String, ImageAShaderNodeReads>,
    ) -> (Vec<(u32, u32)>, Vec<TextureFormat>) {
        let read_at = |input_port: &str| images_read.get(input_port);
        (
            self.output_extent_of_each_member(|input_port| {
                read_at(input_port).map_or((0, 0), |image| image.extent)
            }),
            self.output_format_of_each_member(|input_port| {
                read_at(input_port).map_or(TextureFormat::Rgba8Unorm, |image| image.format)
            }),
        )
    }

    /// What each kernel one evaluation runs is compiled from, reading `images_read` at the input
    /// ports; empty when an input port's Image, or the backing of one, is not known.
    pub(crate) fn the_kernel_sources_reading(
        &self,
        images_read: &HashMap<String, ImageAShaderNodeReads>,
    ) -> Vec<ShaderNodeKernelSource> {
        let (extents, formats) = self.the_images_its_members_compute(images_read);
        self.kernels_under_the_split_rule(&extents)
            .iter()
            .enumerate()
            .map(|(kernel_index, kernel)| {
                let backings = kernel
                    .image_arguments
                    .iter()
                    .map(|argument| match argument {
                        ShaderNodeKernelImageArgument::ReadAt(input_port) => {
                            images_read.get(input_port).map(|image| image.backing)
                        }
                        ShaderNodeKernelImageArgument::StoredOutputOf(member) => {
                            ShaderNodeImageInputBacking::of_a_registered_texture_of(
                                formats[*member],
                            )
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                let output_format = formats[kernel.output_member()];
                Some(kernel.source(self, kernel_index, backings, output_format))
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    }

    fn kernel_of(
        &self,
        kernel_output_member: usize,
        members: Vec<usize>,
    ) -> ShaderNodeIslandKernel {
        debug_assert_eq!(members.last(), Some(&kernel_output_member));
        let fused: HashSet<usize> = members.iter().copied().collect();
        let mut image_arguments = Vec::new();
        let mut number_arguments = Vec::new();
        for &member in &members {
            for (input_index, input) in self.members[member].inputs.iter().enumerate() {
                match input {
                    ShaderNodeIslandMemberInput::ImageFromTheMember(read_member)
                        if fused.contains(read_member) => {}
                    ShaderNodeIslandMemberInput::ImageFromTheMember(read_member) => image_arguments
                        .push(ShaderNodeKernelImageArgument::StoredOutputOf(*read_member)),
                    ShaderNodeIslandMemberInput::ImageReadAt(input_port) => image_arguments
                        .push(ShaderNodeKernelImageArgument::ReadAt(input_port.clone())),
                    ShaderNodeIslandMemberInput::NumbersReadAt {
                        numbers_until_one_is_read,
                        ..
                    } => number_arguments.push(ShaderNodeKernelNumbersArgument {
                        member,
                        input_index,
                        number_count: numbers_until_one_is_read.len(),
                    }),
                }
            }
        }
        ShaderNodeIslandKernel {
            members,
            image_arguments,
            number_arguments,
        }
    }
}

impl ShaderNodeIslandKernel {
    /// The member whose Image this kernel writes.
    pub(crate) fn output_member(&self) -> usize {
        self.members[self.members.len() - 1]
    }

    /// The arguments of numbers, in the order the push constants carry them.
    pub(crate) fn number_arguments(&self) -> &[ShaderNodeKernelNumbersArgument] {
        &self.number_arguments
    }

    fn number_count(&self) -> usize {
        self.number_arguments
            .iter()
            .map(|argument| argument.number_count)
            .sum()
    }

    /// The bytes of the kernel's push constants: the output extent, the
    /// frame's time, each Image argument's extent and row pitch, then each
    /// number of each argument of numbers, four bytes apiece.
    pub(crate) fn push_constant_byte_len(&self) -> usize {
        4 * (SHADER_NODE_PUSH_CONSTANT_HEADER_WORDS
            + 3 * self.image_arguments.len()
            + self.number_count())
    }

    /// The push constants of one dispatch, laid out as
    /// [`Self::push_constant_byte_len`] states.
    pub(crate) fn push_constants(
        &self,
        output_extent: (u32, u32),
        frame_time_seconds: f32,
        image_argument_extents: &[ShaderNodeImageInputExtent],
        numbers: &[f32],
    ) -> Vec<u8> {
        let mut push_constants = Vec::with_capacity(self.push_constant_byte_len());
        push_constants.extend_from_slice(&output_extent.0.to_le_bytes());
        push_constants.extend_from_slice(&output_extent.1.to_le_bytes());
        push_constants.extend_from_slice(&frame_time_seconds.to_le_bytes());
        for extent in image_argument_extents {
            push_constants.extend_from_slice(&extent.width.to_le_bytes());
            push_constants.extend_from_slice(&extent.height.to_le_bytes());
            push_constants.extend_from_slice(&extent.row_pitch_in_pixels.to_le_bytes());
        }
        for number in numbers {
            push_constants.extend_from_slice(&number.to_le_bytes());
        }
        push_constants
    }

    /// The entry point of the kernel at `kernel_index` of an evaluation, which
    /// keeps two kernels of one submission apart even when their code is alike.
    pub(crate) fn entry_point(kernel_index: usize) -> String {
        format!("streamlib_shader_node_kernel_{kernel_index}")
    }

    /// The binding name of the Image argument at `image_argument_index`.
    pub(crate) fn image_argument_binding_name(image_argument_index: usize) -> String {
        format!("streamlib_shader_node_input_{image_argument_index}")
    }

    /// Every binding the kernel declares for `image_argument_backings`, by name.
    pub(crate) fn declared_bindings(
        image_argument_backings: &[ShaderNodeImageInputBacking],
    ) -> Vec<ComputeBindingDeclaration> {
        std::iter::once(ComputeBindingDeclaration {
            name: SHADER_NODE_OUTPUT_BINDING_NAME.to_string(),
            kind: ComputeBindingKind::StorageImage,
        })
        .chain(
            image_argument_backings
                .iter()
                .enumerate()
                .map(
                    |(image_argument_index, backing)| ComputeBindingDeclaration {
                        name: Self::image_argument_binding_name(image_argument_index),
                        kind: backing.binding_kind(),
                    },
                ),
        )
        .collect()
    }

    /// The bindings among [`Self::declared_bindings`] the compiled kernel kept,
    /// and the output binding whether or not it did: the Slang compiler leaves
    /// out the binding of an Image argument whose pixels no member reads, as a
    /// generator taking only its extent from an Image does.
    pub(crate) fn declared_bindings_the_compiled_kernel_kept(
        image_argument_backings: &[ShaderNodeImageInputBacking],
        bindings_reflected_from_the_compiled_kernel: &[ComputeBindingSpec],
    ) -> Vec<ComputeBindingDeclaration> {
        Self::declared_bindings(image_argument_backings)
            .into_iter()
            .filter(|declaration| {
                declaration.name == SHADER_NODE_OUTPUT_BINDING_NAME
                    || bindings_reflected_from_the_compiled_kernel
                        .iter()
                        .any(|reflected| reflected.name.as_deref() == Some(&declaration.name))
            })
            .collect()
    }

    /// What the kernel at `kernel_index` of an evaluation of `island` is compiled from, the Image
    /// arguments bound as `image_argument_backings` states and its output of `output_format`.
    pub(crate) fn source(
        &self,
        island: &ShaderNodeIslandProgram,
        kernel_index: usize,
        image_argument_backings: Vec<ShaderNodeImageInputBacking>,
        output_format: TextureFormat,
    ) -> ShaderNodeKernelSource {
        ShaderNodeKernelSource {
            slang_source: self.compute_kernel_slang_source(
                island,
                kernel_index,
                &image_argument_backings,
                output_format,
            ),
            entry_point: Self::entry_point(kernel_index),
            push_constant_byte_len: self.push_constant_byte_len() as u32,
            image_argument_backings,
            member_names: self
                .members
                .iter()
                .map(|&member| island.members[member].node_name.clone())
                .collect(),
        }
    }

    /// The Slang compute kernel that evaluates each fused member once per
    /// output pixel, a fused member's Image handed to its reader as that
    /// pixel, the Image arguments bound as `image_argument_backings` states,
    /// and the last member's pixel stored in a texture of `output_format`.
    /// The members' sources come first, so a diagnostic names their own lines.
    pub(crate) fn compute_kernel_slang_source(
        &self,
        island: &ShaderNodeIslandProgram,
        kernel_index: usize,
        image_argument_backings: &[ShaderNodeImageInputBacking],
        output_format: TextureFormat,
    ) -> String {
        let (output_image_format, least_and_most_stored) =
            if output_format == TextureFormat::Rgba16Float {
                ("rgba16f", "-65504.0, 65504.0")
            } else {
                ("rgba8", "0.0, 1.0")
            };
        let mut kernel = String::new();
        let mut functions_already_declared = HashSet::new();
        for &member in &self.members {
            let program = &island.members[member].program;
            if functions_already_declared.insert(program.function_name.as_str()) {
                kernel.push_str(&program.slang_source);
                kernel.push('\n');
            }
        }
        kernel.push_str(SHADER_NODE_IMAGE_INPUT_PRELUDE);

        kernel.push_str("\nstruct StreamlibShaderNodePushConstants\n{\n");
        kernel.push_str("    uint output_width;\n    uint output_height;\n    float frame_time;\n");
        for image_argument_index in 0..image_argument_backings.len() {
            let _ = write!(
                kernel,
                "    uint input_{image_argument_index}_width;\n    uint \
                 input_{image_argument_index}_height;\n    uint \
                 input_{image_argument_index}_row_pitch_in_pixels;\n"
            );
        }
        for (number_argument_index, argument) in self.number_arguments.iter().enumerate() {
            for part in 0..argument.number_count {
                let _ = writeln!(kernel, "    float number_{number_argument_index}_{part};");
            }
        }
        kernel.push_str(
            "};\n[[vk::push_constant]] ConstantBuffer<StreamlibShaderNodePushConstants> \
             streamlib_shader_node_push_constants;\n\n",
        );

        let _ = writeln!(
            kernel,
            "[[vk::binding(0, 0)]] [format(\"{output_image_format}\")] RWTexture2D<float4> \
             {SHADER_NODE_OUTPUT_BINDING_NAME};"
        );
        for (image_argument_index, backing) in image_argument_backings.iter().enumerate() {
            let binding_type = backing.slang_binding_type();
            let _ = writeln!(
                kernel,
                "[[vk::binding({}, 0)]] {binding_type} {};",
                image_argument_index + 1,
                Self::image_argument_binding_name(image_argument_index)
            );
        }

        for (image_argument_index, backing) in image_argument_backings.iter().enumerate() {
            kernel.push_str(&image_argument_load_and_sample_functions(
                image_argument_index,
                *backing,
            ));
        }

        kernel.push_str(
            "\nfloat4 streamlib_shader_node_sample_input(uint input_index, float2 uv)\n{\n    \
             switch (input_index)\n    {\n",
        );
        for image_argument_index in 0..image_argument_backings.len() {
            let _ = writeln!(
                kernel,
                "    case {image_argument_index}: return \
                 streamlib_shader_node_sample_input_{image_argument_index}(uv);"
            );
        }
        kernel.push_str("    default: return float4(0.0, 0.0, 0.0, 0.0);\n    }\n}\n");

        let _ = write!(
            kernel,
            "\n[numthreads({SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE}, \
             {SHADER_NODE_KERNEL_WORKGROUP_TILE_SIZE}, 1)]\nvoid {}(uint3 invocation : \
             SV_DispatchThreadID)\n{{\n    uint2 output_extent = \
             uint2(streamlib_shader_node_push_constants.output_width, \
             streamlib_shader_node_push_constants.output_height);\n    if (any(invocation.xy >= \
             output_extent))\n    {{\n        return;\n    }}\n    float2 uv = \
             (float2(invocation.xy) + 0.5) / float2(output_extent);\n",
            Self::entry_point(kernel_index)
        );
        let fused: HashSet<usize> = self.members.iter().copied().collect();
        let (mut image_argument_index, mut number_argument_index) = (0usize, 0usize);
        for &member in &self.members {
            let island_member = &island.members[member];
            let mut call_arguments = Vec::with_capacity(island_member.inputs.len());
            for (input_index, input) in island_member.inputs.iter().enumerate() {
                let image_input = format!("member_{member}_input_{input_index}");
                match input {
                    ShaderNodeIslandMemberInput::ImageFromTheMember(read_member)
                        if fused.contains(read_member) =>
                    {
                        write_image_input(
                            &mut kernel,
                            &image_input,
                            "STREAMLIB_SHADER_NODE_FUSED_INPUT_INDEX",
                            &format!("member_{read_member}_pixel"),
                        );
                        call_arguments.push(image_input);
                    }
                    ShaderNodeIslandMemberInput::ImageFromTheMember(_)
                    | ShaderNodeIslandMemberInput::ImageReadAt(_) => {
                        write_image_input(
                            &mut kernel,
                            &image_input,
                            &image_argument_index.to_string(),
                            &format!(
                                "streamlib_shader_node_pixel_of_input_{image_argument_index}(uv)"
                            ),
                        );
                        call_arguments.push(image_input);
                        image_argument_index += 1;
                    }
                    ShaderNodeIslandMemberInput::NumbersReadAt {
                        numbers_until_one_is_read,
                        ..
                    } => {
                        let parts: Vec<String> = (0..numbers_until_one_is_read.len())
                            .map(|part| {
                                format!(
                                    "streamlib_shader_node_push_constants.\
                                     number_{number_argument_index}_{part}"
                                )
                            })
                            .collect();
                        call_arguments.push(match parts.as_slice() {
                            [number] => number.clone(),
                            _ => format!(
                                "{}({})",
                                island_member.program.inputs[input_index]
                                    .value_type
                                    .slang_type_of_its_numbers(),
                                parts.join(", ")
                            ),
                        });
                        number_argument_index += 1;
                    }
                }
            }
            let _ = writeln!(
                kernel,
                "    float4 member_{member}_pixel = {}({});",
                island_member.program.function_name,
                call_arguments.join(", ")
            );
        }
        let _ = write!(
            kernel,
            "    {SHADER_NODE_OUTPUT_BINDING_NAME}[invocation.xy] = clamp(member_{}_pixel, \
             {least_and_most_stored});\n}}\n",
            self.output_member()
        );
        kernel
    }
}

/// Declare the `ImageInput` `name` in `kernel`, reading input `input_index`
/// with `pixel` at this pixel, at this pixel's `uv` and the frame's time.
fn write_image_input(kernel: &mut String, name: &str, input_index: &str, pixel: &str) {
    let _ = write!(
        kernel,
        "    ImageInput {name};\n    {name}.streamlib_shader_node_input_index = {input_index};\n    \
         {name}.pixel = {pixel};\n    {name}.uv = uv;\n    {name}.time = \
         streamlib_shader_node_push_constants.frame_time;\n"
    );
}

/// What every shader node kernel declares beside the members' own sources:
/// `ImageInput`, and the unpacking of pixel-buffer channels.
const SHADER_NODE_IMAGE_INPUT_PRELUDE: &str = r#"
static const uint STREAMLIB_SHADER_NODE_FUSED_INPUT_INDEX = 0xFFFFFFFFu;

struct ImageInput
{
    float4 pixel;
    float2 uv;
    /// The seconds of project time from the node's first frame to this one.
    float time;
    uint streamlib_shader_node_input_index;

    float4 sample(float2 uv)
    {
        return streamlib_shader_node_sample_input(streamlib_shader_node_input_index, uv);
    }
};

float4 streamlib_shader_node_unpack_rgba8(uint packed)
{
    return float4(packed & 0xFFu, (packed >> 8) & 0xFFu, (packed >> 16) & 0xFFu, packed >> 24) / 255.0;
}

// `f16tof32` declares Float16, which not every device serves; SPIR-V's own
// unpacking needs no capability.
float2 streamlib_shader_node_unpack_two_halves(uint packed)
{
    return spirv_asm { result:$$float2 = OpExtInst glsl450 UnpackHalf2x16 $packed; };
}

float4 streamlib_shader_node_unpack_rgba16_float(uint2 packed)
{
    return float4(streamlib_shader_node_unpack_two_halves(packed.x), streamlib_shader_node_unpack_two_halves(packed.y));
}

float4 streamlib_shader_node_one_channel_as_gray(float4 texel)
{
    return float4(texel.rrr, 1.0);
}

float4 streamlib_shader_node_two_channels_as_red_and_green(float4 texel)
{
    return float4(texel.rg, 0.0, 1.0);
}

float4 streamlib_shader_node_unpack_r8(StructuredBuffer<uint> pixels, uint pixel_index)
{
    return float4(((pixels[pixel_index >> 2] >> ((pixel_index & 3u) * 8u)) & 0xFFu) / 255.0, 0.0, 0.0, 0.0);
}

float4 streamlib_shader_node_unpack_r16_float(StructuredBuffer<uint> pixels, uint pixel_index)
{
    return float4(streamlib_shader_node_unpack_two_halves(pixels[pixel_index >> 1])[pixel_index & 1u], 0.0, 0.0, 0.0);
}

float4 streamlib_shader_node_unpack_r32_float(float pixel)
{
    return float4(pixel, 0.0, 0.0, 0.0);
}

float4 streamlib_shader_node_unpack_rg16_float(uint packed)
{
    return float4(streamlib_shader_node_unpack_two_halves(packed), 0.0, 0.0);
}
"#;

/// The functions reading Image argument `image_argument_index` bound as
/// `backing`: its pixel nearest `uv`, and its bilinear sample at `uv`, clamped
/// at the edge.
fn image_argument_load_and_sample_functions(
    image_argument_index: usize,
    backing: ShaderNodeImageInputBacking,
) -> String {
    let binding = ShaderNodeIslandKernel::image_argument_binding_name(image_argument_index);
    let extent = format!(
        "uint2(streamlib_shader_node_push_constants.input_{image_argument_index}_width, \
         streamlib_shader_node_push_constants.input_{image_argument_index}_height)"
    );
    let row_pitch = format!(
        "streamlib_shader_node_push_constants.input_{image_argument_index}_row_pitch_in_pixels"
    );
    let pixel_index = format!("clamped_texel.y * {row_pitch} + clamped_texel.x");
    let widened = |texel: String| match backing.channel_widening_function() {
        Some(widening_function) => format!("{widening_function}({texel})"),
        None => texel,
    };
    let texel_decoded = widened(match backing {
        ShaderNodeImageInputBacking::SampledTexture
        | ShaderNodeImageInputBacking::SampledOneChannelTexture
        | ShaderNodeImageInputBacking::SampledTwoChannelTexture => {
            format!("{binding}.Load(int3(clamped_texel, 0))")
        }
        ShaderNodeImageInputBacking::Rgba8PixelBuffer => {
            format!("streamlib_shader_node_unpack_rgba8({binding}[{pixel_index}])")
        }
        ShaderNodeImageInputBacking::Rgba16FloatPixelBuffer => {
            format!("streamlib_shader_node_unpack_rgba16_float({binding}[{pixel_index}])")
        }
        ShaderNodeImageInputBacking::Rgba32FloatPixelBuffer => {
            format!("{binding}[{pixel_index}]")
        }
        ShaderNodeImageInputBacking::R8PixelBuffer => {
            format!("streamlib_shader_node_unpack_r8({binding}, {pixel_index})")
        }
        ShaderNodeImageInputBacking::R16FloatPixelBuffer => {
            format!("streamlib_shader_node_unpack_r16_float({binding}, {pixel_index})")
        }
        ShaderNodeImageInputBacking::R32FloatPixelBuffer => {
            format!("streamlib_shader_node_unpack_r32_float({binding}[{pixel_index}])")
        }
        ShaderNodeImageInputBacking::Rg16FloatPixelBuffer => {
            format!("streamlib_shader_node_unpack_rg16_float({binding}[{pixel_index}])")
        }
    });
    // A one- or two-channel texture is filtered here from its loaded texels rather than by the
    // sampler, as linear filtering of a 32-bit float format is optional in Vulkan.
    let sample = match backing {
        ShaderNodeImageInputBacking::SampledTexture => {
            format!("    return {binding}.SampleLevel(uv, 0.0);\n")
        }
        ShaderNodeImageInputBacking::SampledOneChannelTexture
        | ShaderNodeImageInputBacking::SampledTwoChannelTexture
        | ShaderNodeImageInputBacking::Rgba8PixelBuffer
        | ShaderNodeImageInputBacking::Rgba16FloatPixelBuffer
        | ShaderNodeImageInputBacking::Rgba32FloatPixelBuffer
        | ShaderNodeImageInputBacking::R8PixelBuffer
        | ShaderNodeImageInputBacking::R16FloatPixelBuffer
        | ShaderNodeImageInputBacking::R32FloatPixelBuffer
        | ShaderNodeImageInputBacking::Rg16FloatPixelBuffer => format!(
            "    float2 at = uv * float2({extent}) - 0.5;\n    int2 base = int2(floor(at));\n    \
             float2 weight = at - float2(base);\n    float4 top = \
             lerp(streamlib_shader_node_load_input_{image_argument_index}(base), \
             streamlib_shader_node_load_input_{image_argument_index}(base + int2(1, 0)), \
             weight.x);\n    float4 bottom = \
             lerp(streamlib_shader_node_load_input_{image_argument_index}(base + int2(0, 1)), \
             streamlib_shader_node_load_input_{image_argument_index}(base + int2(1, 1)), \
             weight.x);\n    return lerp(top, bottom, weight.y);\n"
        ),
    };
    format!(
        "\nfloat4 streamlib_shader_node_load_input_{image_argument_index}(int2 \
         texel)\n{{\n    uint2 extent = {extent};\n    uint2 clamped_texel = uint2(clamp(texel, \
         int2(0, 0), int2(extent) - 1));\n    return {texel_decoded};\n}}\n\nfloat4 \
         streamlib_shader_node_pixel_of_input_{image_argument_index}(float2 uv)\n{{\n    return \
         streamlib_shader_node_load_input_{image_argument_index}(int2(floor(uv * \
         float2({extent}))));\n}}\n\nfloat4 \
         streamlib_shader_node_sample_input_{image_argument_index}(float2 uv)\n{{\n{sample}}}\n"
    )
}

#[cfg(test)]
pub(crate) mod tests;
