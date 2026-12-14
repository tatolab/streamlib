// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Resource kind for a graphics binding slot.
///
/// One enum for the register array, the draw array and the register response —
/// they name the same four kinds, and two spellings of one set is two things to
/// keep in lockstep forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateGraphicsBindingKind {
    #[serde(rename = "sampled_texture")]
    SampledTexture,

    #[serde(rename = "storage_buffer")]
    StorageBuffer,

    #[serde(rename = "storage_image")]
    StorageImage,

    #[serde(rename = "uniform_buffer")]
    UniformBuffer,
}

impl EscalateGraphicsBindingKind {
    /// This kind's spelling on the wire — what a register response hands back
    /// and the next draw echoes.
    pub(crate) const fn wire_name(self) -> &'static str {
        match self {
            Self::SampledTexture => "sampled_texture",
            Self::StorageBuffer => "storage_buffer",
            Self::StorageImage => "storage_image",
            Self::UniformBuffer => "uniform_buffer",
        }
    }
}

/// One binding a graphics kernel declares at registration, named as the shaders
/// name it. The slot number is not on the wire — it comes from reflection, and
/// the name is what a draw resolves against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterGraphicsKernelBinding {
    /// Resource kind the caller expects at this name. Checked against
    /// reflection at registration; a mismatch is an `err` response.
    pub(crate) kind: EscalateGraphicsBindingKind,

    /// The shaders' own name for the binding.
    pub(crate) name: String,

    /// Bitmask of stages the binding is visible to. `1 = VERTEX`, `2 =
    /// FRAGMENT`, `3 = VERTEX_FRAGMENT`. `0` asserts nothing about stages.
    ///
    /// A declaration may widen a binding's visibility past what the shaders
    /// read, never narrow it below; naming a stage this kernel has no module
    /// for is refused at registration, where the multi-stage declaration is
    /// built.
    pub(crate) stages: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp {
    #[serde(rename = "add")]
    Add,

    #[serde(rename = "max")]
    Max,

    #[serde(rename = "min")]
    Min,

    #[serde(rename = "reverse_subtract")]
    ReverseSubtract,

    #[serde(rename = "subtract")]
    Subtract,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp {
    #[serde(rename = "add")]
    Add,

    #[serde(rename = "max")]
    Max,

    #[serde(rename = "min")]
    Min,

    #[serde(rename = "reverse_subtract")]
    ReverseSubtract,

    #[serde(rename = "subtract")]
    Subtract,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor {
    #[serde(rename = "constant_alpha")]
    ConstantAlpha,

    #[serde(rename = "constant_color")]
    ConstantColor,

    #[serde(rename = "dst_alpha")]
    DstAlpha,

    #[serde(rename = "dst_color")]
    DstColor,

    #[serde(rename = "one")]
    One,

    #[serde(rename = "one_minus_constant_alpha")]
    OneMinusConstantAlpha,

    #[serde(rename = "one_minus_constant_color")]
    OneMinusConstantColor,

    #[serde(rename = "one_minus_dst_alpha")]
    OneMinusDstAlpha,

    #[serde(rename = "one_minus_dst_color")]
    OneMinusDstColor,

    #[serde(rename = "one_minus_src_alpha")]
    OneMinusSrcAlpha,

    #[serde(rename = "one_minus_src_color")]
    OneMinusSrcColor,

    #[serde(rename = "src_alpha")]
    SrcAlpha,

    #[serde(rename = "src_alpha_saturate")]
    SrcAlphaSaturate,

    #[serde(rename = "src_color")]
    SrcColor,

    #[serde(rename = "zero")]
    Zero,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor {
    #[serde(rename = "constant_alpha")]
    ConstantAlpha,

    #[serde(rename = "constant_color")]
    ConstantColor,

    #[serde(rename = "dst_alpha")]
    DstAlpha,

    #[serde(rename = "dst_color")]
    DstColor,

    #[serde(rename = "one")]
    One,

    #[serde(rename = "one_minus_constant_alpha")]
    OneMinusConstantAlpha,

    #[serde(rename = "one_minus_constant_color")]
    OneMinusConstantColor,

    #[serde(rename = "one_minus_dst_alpha")]
    OneMinusDstAlpha,

    #[serde(rename = "one_minus_dst_color")]
    OneMinusDstColor,

    #[serde(rename = "one_minus_src_alpha")]
    OneMinusSrcAlpha,

    #[serde(rename = "one_minus_src_color")]
    OneMinusSrcColor,

    #[serde(rename = "src_alpha")]
    SrcAlpha,

    #[serde(rename = "src_alpha_saturate")]
    SrcAlphaSaturate,

    #[serde(rename = "src_color")]
    SrcColor,

    #[serde(rename = "zero")]
    Zero,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor {
    #[serde(rename = "constant_alpha")]
    ConstantAlpha,

    #[serde(rename = "constant_color")]
    ConstantColor,

    #[serde(rename = "dst_alpha")]
    DstAlpha,

    #[serde(rename = "dst_color")]
    DstColor,

    #[serde(rename = "one")]
    One,

    #[serde(rename = "one_minus_constant_alpha")]
    OneMinusConstantAlpha,

    #[serde(rename = "one_minus_constant_color")]
    OneMinusConstantColor,

    #[serde(rename = "one_minus_dst_alpha")]
    OneMinusDstAlpha,

    #[serde(rename = "one_minus_dst_color")]
    OneMinusDstColor,

    #[serde(rename = "one_minus_src_alpha")]
    OneMinusSrcAlpha,

    #[serde(rename = "one_minus_src_color")]
    OneMinusSrcColor,

    #[serde(rename = "src_alpha")]
    SrcAlpha,

    #[serde(rename = "src_alpha_saturate")]
    SrcAlphaSaturate,

    #[serde(rename = "src_color")]
    SrcColor,

    #[serde(rename = "zero")]
    Zero,
}

/// Blend factor. Ignored when `color_blend_enabled` is false; carry a valid
/// value (e.g. `one`) regardless.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor {
    #[serde(rename = "constant_alpha")]
    ConstantAlpha,

    #[serde(rename = "constant_color")]
    ConstantColor,

    #[serde(rename = "dst_alpha")]
    DstAlpha,

    #[serde(rename = "dst_color")]
    DstColor,

    #[serde(rename = "one")]
    One,

    #[serde(rename = "one_minus_constant_alpha")]
    OneMinusConstantAlpha,

    #[serde(rename = "one_minus_constant_color")]
    OneMinusConstantColor,

    #[serde(rename = "one_minus_dst_alpha")]
    OneMinusDstAlpha,

    #[serde(rename = "one_minus_dst_color")]
    OneMinusDstColor,

    #[serde(rename = "one_minus_src_alpha")]
    OneMinusSrcAlpha,

    #[serde(rename = "one_minus_src_color")]
    OneMinusSrcColor,

    #[serde(rename = "src_alpha")]
    SrcAlpha,

    #[serde(rename = "src_alpha_saturate")]
    SrcAlphaSaturate,

    #[serde(rename = "src_color")]
    SrcColor,

    #[serde(rename = "zero")]
    Zero,
}

/// Depth compare op. Ignored when `depth_stencil_enabled` is false; the
/// wire field must still carry a valid value (use `always` as the default
/// placeholder when disabled).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp {
    #[serde(rename = "always")]
    Always,

    #[serde(rename = "equal")]
    Equal,

    #[serde(rename = "greater")]
    Greater,

    #[serde(rename = "greater_or_equal")]
    GreaterOrEqual,

    #[serde(rename = "less")]
    Less,

    #[serde(rename = "less_or_equal")]
    LessOrEqual,

    #[serde(rename = "never")]
    Never,

    #[serde(rename = "not_equal")]
    NotEqual,
}

/// Which pipeline state is set dynamically per draw vs baked into the pipeline
/// at creation. `none` bakes a default 1×1 viewport (offscreen fixed-size
/// only); `viewport_scissor` lets the same pipeline serve varying extents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState {
    #[serde(rename = "none")]
    None,

    #[serde(rename = "viewport_scissor")]
    ViewportScissor,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode {
    #[serde(rename = "back")]
    Back,

    #[serde(rename = "front")]
    Front,

    #[serde(rename = "front_and_back")]
    FrontAndBack,

    #[serde(rename = "none")]
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace {
    #[serde(rename = "clockwise")]
    Clockwise,

    #[serde(rename = "counter_clockwise")]
    CounterClockwise,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode {
    #[serde(rename = "fill")]
    Fill,

    #[serde(rename = "line")]
    Line,

    #[serde(rename = "point")]
    Point,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateTopology {
    #[serde(rename = "line_list")]
    LineList,

    #[serde(rename = "line_strip")]
    LineStrip,

    #[serde(rename = "point_list")]
    PointList,

    #[serde(rename = "triangle_fan")]
    TriangleFan,

    #[serde(rename = "triangle_list")]
    TriangleList,

    #[serde(rename = "triangle_strip")]
    TriangleStrip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat {
    #[serde(rename = "r32_float")]
    R32Float,

    #[serde(rename = "r32_sint")]
    R32Sint,

    #[serde(rename = "r32_uint")]
    R32Uint,

    #[serde(rename = "rg32_float")]
    Rg32Float,

    #[serde(rename = "rg32_sint")]
    Rg32Sint,

    #[serde(rename = "rg32_uint")]
    Rg32Uint,

    #[serde(rename = "rgb32_float")]
    Rgb32Float,

    #[serde(rename = "rgb32_sint")]
    Rgb32Sint,

    #[serde(rename = "rgb32_uint")]
    Rgb32Uint,

    #[serde(rename = "rgba32_float")]
    Rgba32Float,

    #[serde(rename = "rgba32_sint")]
    Rgba32Sint,

    #[serde(rename = "rgba32_uint")]
    Rgba32Uint,

    #[serde(rename = "rgba8_snorm")]
    Rgba8Snorm,

    #[serde(rename = "rgba8_unorm")]
    Rgba8Unorm,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
    pub(crate) binding: u32,

    pub(crate) format: EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat,

    pub(crate) location: u32,

    pub(crate) offset: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate {
    #[serde(rename = "instance")]
    Instance,

    #[serde(rename = "vertex")]
    Vertex,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
    pub(crate) binding: u32,

    pub(crate) input_rate:
        EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate,

    pub(crate) stride: u32,
}

/// Fixed-function pipeline state plus attachment formats for the graphics
/// pipeline. Mirrors the host `GraphicsPipelineState` shape; unsupported
/// combinations — MSAA samples > 1, no color attachment or more than four,
/// half of a depth attachment — are rejected with an `err` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterGraphicsKernelPipelineState {
    /// Color attachment texture formats (lowercase snake-case names matching
    /// `acquire_texture.format`), one per output of the fragment stage, in
    /// location order. One to four entries, the most every Vulkan device
    /// attaches; a depth format here is rejected when the pipeline is built.
    pub(crate) attachment_color_formats: Vec<String>,

    pub(crate) color_blend_alpha_op:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,

    pub(crate) color_blend_color_op:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,

    pub(crate) color_blend_dst_alpha_factor:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,

    pub(crate) color_blend_dst_color_factor:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,

    pub(crate) color_blend_enabled: bool,

    pub(crate) color_blend_src_alpha_factor:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,

    /// Blend factor. Ignored when `color_blend_enabled` is false; carry a valid
    /// value (e.g. `one`) regardless.
    pub(crate) color_blend_src_color_factor:
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,

    /// Color write mask bits — `1=R`, `2=G`, `4=B`, `8=A`. `15` (`0b1111`)
    /// writes RGBA. Used both when blending is disabled and as the blend
    /// attachment's `color_write_mask` when enabled.
    pub(crate) color_write_mask: u32,

    /// How a fragment's depth is compared with the depth attachment's. Read
    /// only when `depth_stencil_enabled`; otherwise send `always`.
    pub(crate) depth_compare_op: EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,

    /// Whether the pipeline tests fragments against a depth attachment. True
    /// exactly when `attachment_depth_format` is present; either one alone is
    /// an `err` response.
    pub(crate) depth_stencil_enabled: bool,

    /// Whether a fragment that passes the test writes its depth. Read only
    /// when `depth_stencil_enabled`; otherwise send false.
    pub(crate) depth_write: bool,

    /// Which pipeline state is set dynamically per draw vs baked into the
    /// pipeline at creation. `none` bakes a default 1×1 viewport (offscreen
    /// fixed-size only); `viewport_scissor` lets the same pipeline serve
    /// varying extents.
    pub(crate) dynamic_state: EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState,

    /// MSAA sample count. Only `1` is supported in v1; any other value returns
    /// an `err` response.
    pub(crate) multisample_samples: u32,

    pub(crate) rasterization_cull_mode:
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,

    pub(crate) rasterization_front_face:
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace,

    pub(crate) rasterization_line_width: f32,

    pub(crate) rasterization_polygon_mode:
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode,

    pub(crate) topology: EscalateRequestRegisterGraphicsKernelPipelineStateTopology,

    /// What the vertex stage reads at each input location: the binding it is
    /// pulled from, its format and its byte offset within one vertex. Every
    /// attribute names a binding `vertex_input_bindings` declares. Empty, with
    /// `vertex_input_bindings`, for a vertex stage that fabricates its
    /// positions from `gl_VertexIndex`.
    pub(crate) vertex_input_attributes:
        Vec<EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute>,

    /// The vertex buffers a draw binds, by binding index: each one's stride and
    /// whether it advances per vertex or per instance. Every draw then supplies
    /// a geometry buffer for each binding in `vertex_buffers`.
    pub(crate) vertex_input_bindings:
        Vec<EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding>,

    /// The depth attachment's texture format, spelled as `acquire_texture`
    /// spells it: `depth32_float`. Present exactly when
    /// `depth_stencil_enabled`; every draw then attaches a depth target of
    /// this format.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) attachment_depth_format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRegisterGraphicsKernel {
    /// Descriptor-set-0 bindings the host pipeline declares. Validated against
    /// `rspirv-reflect` of the supplied SPIR-V at register time — mismatches
    /// return an `err` response. Empty array means no bindings.
    pub(crate) bindings: Vec<EscalateRequestRegisterGraphicsKernelBinding>,

    /// Depth of the descriptor-set ring: one slot for each draw of the kernel
    /// in each batch that may be on the GPU at once. Must be ≥ 1.
    pub(crate) descriptor_sets_in_flight: u32,

    /// Entry-point name for the fragment stage. Empty string is normalized to
    /// `"main"` host-side.
    pub(crate) fragment_entry_point: String,

    /// Slang source for the fragment stage. Mutually exclusive with
    /// `fragment_spv_hex` — exactly one of the two, absent as `""`.
    #[serde(default)]
    pub(crate) fragment_source: String,

    /// Pre-compiled SPIR-V bytecode for the fragment stage, encoded as
    /// lowercase hex. The escape hatch, mutually exclusive with
    /// `fragment_source`. Today exactly one fragment stage is required
    /// (matching the host kernel's v1 contract).
    #[serde(default)]
    pub(crate) fragment_spv_hex: String,

    /// Human-readable label the host gives the pipeline: it names this kernel
    /// in RHI errors and in validation-layer messages. Outside the `kernel_id`
    /// derivation — two registrations differing only in label are one pipeline,
    /// and the first one's label is what the driver keeps.
    pub(crate) label: String,

    /// Fixed-function pipeline state plus attachment formats for the graphics
    /// pipeline. Mirrors the host `GraphicsPipelineState` shape; a shape a draw
    /// cannot run is an `err` response — MSAA, no color attachment or more
    /// than four, half of a depth attachment, either half of a vertex input,
    /// or a write mask no channel owns.
    pub(crate) pipeline_state: EscalateRequestRegisterGraphicsKernelPipelineState,

    /// Push-constant range size in bytes, validated against the merged shader
    /// reflection. Set 0 if the shaders use no push constants.
    pub(crate) push_constant_size: u32,

    /// Bitmask of stages the push-constant range is visible to. `1 = VERTEX`,
    /// `2 = FRAGMENT`. Ignored when `push_constant_size == 0`.
    pub(crate) push_constant_stages: u32,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The sampler each named sampled-texture binding reads through. A
    /// binding no entry names samples bilinearly from level 0, clamped to the
    /// edge; naming a binding the shaders lack, one that reads through no
    /// sampler, or one binding twice is an `err` response.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) samplers: Vec<super::EscalateRequestKernelSampler>,

    /// Entry-point name for the vertex stage. Empty string is normalized to
    /// `"main"` host-side.
    pub(crate) vertex_entry_point: String,

    /// Slang source for the vertex stage. Mutually exclusive with
    /// `vertex_spv_hex` — exactly one of the two, absent as `""`.
    #[serde(default)]
    pub(crate) vertex_source: String,

    /// Pre-compiled SPIR-V bytecode for the vertex stage, encoded as lowercase
    /// hex (no `0x` prefix, no whitespace). The escape hatch, mutually
    /// exclusive with `vertex_source`. Today exactly one vertex stage
    /// is required (the host kernel rejects zero or multiple vertex stages).
    /// Geometry / tessellation / mesh / task stages are not yet supported.
    #[serde(default)]
    pub(crate) vertex_spv_hex: String,
}

/// One resource bound for a single draw, named as the shaders name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawBinding {
    /// Resource kind the caller believes is at this name. Must match the
    /// kernel's reflected kind; a mismatch is an `err` response raised before
    /// anything is submitted.
    pub(crate) kind: EscalateGraphicsBindingKind,

    /// The shaders' own name for the binding. Resolved against the kernel's
    /// reflected bindings — a name the shaders do not declare, or a declared
    /// name this array omits, is an `err` response.
    pub(crate) name: String,

    /// Surface id of the resource to bind, as the host registered it. The host
    /// resolves it through `resolve_texture_registration_by_surface_id`.
    pub(crate) surface_uuid: String,

    /// The element of an array of textures this entry binds, the shaders'
    /// `textures[element]`: 0, and left out, for a binding of one resource.
    /// An array binding is supplied as one entry per element, element 0 and
    /// any after it, each once; an element left out reads element 0's
    /// texture.
    #[serde(default, skip_serializing_if = "is_the_first_element")]
    pub(crate) element: u32,
}

/// Whether a binding entry names the first element, which the wire leaves
/// out.
fn is_the_first_element(element: &u32) -> bool {
    *element == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRunGraphicsDrawDrawKind {
    #[serde(rename = "draw")]
    Draw,

    #[serde(rename = "draw_indexed")]
    DrawIndexed,
}

/// Draw call. `kind = "draw"` selects non-indexed (`vertex_count`-driven),
/// `kind = "draw_indexed"` requires `index_buffer` to be set and uses
/// `index_count` / `first_index` / `vertex_offset`. Fields not used by the
/// selected kind are ignored host-side; subprocesses should still send valid
/// placeholder values (zero is fine) to keep the wire shape regular.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawDraw {
    pub(crate) first_index: u32,

    pub(crate) first_instance: u32,

    pub(crate) first_vertex: u32,

    pub(crate) index_count: u32,

    pub(crate) instance_count: u32,

    pub(crate) kind: EscalateRequestRunGraphicsDrawDrawKind,

    pub(crate) vertex_count: u32,

    pub(crate) vertex_offset: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawUniformBuffer {
    /// The uniform buffer's name, as the shaders name it.
    pub(crate) name: String,

    /// What it holds, lowercase hex, laid out as the shaders lay it out.
    pub(crate) bytes_hex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawVertexBuffer {
    /// The kernel's vertex input binding this buffer fills.
    pub(crate) binding: u32,

    /// Byte offset into the buffer where vertex 0 starts, a decimal string.
    pub(crate) offset: String,

    /// Surface id of a geometry buffer created with `vertex` usage.
    pub(crate) surface_uuid: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestRunGraphicsDrawIndexBufferIndexType {
    #[serde(rename = "uint16")]
    Uint16,

    #[serde(rename = "uint32")]
    Uint32,
}

/// Required when `draw.kind == "draw_indexed"`, must be absent otherwise.
/// `surface_uuid` names a geometry buffer created with `index` usage; `offset`
/// is the byte offset into it, a decimal string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawIndexBuffer {
    pub(crate) index_type: EscalateRequestRunGraphicsDrawIndexBufferIndexType,

    pub(crate) offset: String,

    pub(crate) surface_uuid: String,
}

/// Dynamic scissor rect for this draw. Required when the kernel declared
/// `dynamic_state = "viewport_scissor"`; ignored otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawScissor {
    pub(crate) height: u32,

    pub(crate) width: u32,

    pub(crate) x: i32,

    pub(crate) y: i32,
}

/// Dynamic viewport for this draw. Required when the kernel's pipeline state
/// declared `dynamic_state = "viewport_scissor"`; ignored otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawViewport {
    pub(crate) height: f32,

    pub(crate) max_depth: f32,

    pub(crate) min_depth: f32,

    pub(crate) width: f32,

    pub(crate) x: f32,

    pub(crate) y: f32,
}

/// Several offscreen draws recorded into one command buffer, in order: one
/// submission for the lot, answered once the queue has it. A single draw is a
/// batch of one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDrawBatch {
    /// The draws, recorded in this order. Each draw's attachments and bound
    /// textures are barriered against everything recorded before it, so a
    /// later draw reads what an earlier one rendered. One kernel_id appears at
    /// most `descriptor_sets_in_flight` times, each draw binding through a
    /// slot of its kernel's ring of its own. A batch with any draw refused is
    /// refused whole, before anything is submitted. An empty array is
    /// accepted and submits nothing.
    pub(crate) draws: Vec<EscalateRequestRunGraphicsDraw>,

    /// Copies recorded after every draw, in order, in the same submission: each
    /// a surface-to-surface copy of one format and extent, refused as
    /// `copy_surface_to_surface` refuses one, except that its source may be a
    /// surface only this batch's draws write. Empty when the batch copies
    /// nothing after its draws.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) copies_after_the_draws: Vec<EscalateRequestGraphicsBatchCopy>,

    /// Copies recorded ahead of every draw, in order, in the same submission,
    /// as `copies_after_the_draws` takes them: a draw reads what one of them
    /// wrote. Empty when the batch copies nothing before its draws.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) copies_before_the_draws: Vec<EscalateRequestGraphicsBatchCopy>,

    /// The call of the node's per-frame function the batch is drawn in,
    /// numbered by the helper: every batch of one call is one frame, counted
    /// against the project's budget of frames in flight. Absent for a batch
    /// drawn outside a frame, which is not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) frame_number: Option<u64>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}

/// One copy a [`EscalateRequestRunGraphicsDrawBatch`] records after its draws.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestGraphicsBatchCopy {
    /// Any surface id the engine can resolve, as `copy_surface_to_surface`
    /// takes one.
    pub(crate) destination_surface_id: String,

    /// Any surface id the engine can resolve, as `copy_surface_to_surface`
    /// takes one.
    pub(crate) source_surface_id: String,
}

/// One draw of a [`EscalateRequestRunGraphicsDrawBatch`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunGraphicsDraw {
    /// Per-draw bindings, each named as the shaders name it. `kind` must match
    /// the kind reflection found at register time, and `surface_uuid` must be a
    /// surface the host can resolve to a device texture. Bindings do not
    /// persist between draws, so every draw supplies all of them.
    pub(crate) bindings: Vec<EscalateRequestRunGraphicsDrawBinding>,

    /// UUIDs of the color attachment textures, one per entry of the kernel's
    /// `attachment_color_formats`, in its order and each of that format: the
    /// fragment stage's output at location N lands in entry N. Each UUID must
    /// resolve to a host-side `Texture` registered as a render target, and no
    /// texture may be named twice among a draw's targets.
    pub(crate) color_target_uuids: Vec<String>,

    /// The mip level each entry of `color_target_uuids` is drawn into, in its
    /// order; empty draws every target's level 0. The render area must be the
    /// drawn level's extent, and a target's other levels keep what they hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) color_target_mip_levels: Vec<u32>,

    /// The array layer each entry of `color_target_uuids` is drawn into, in
    /// its order: a cube's face, 0 to 5 in the order +X, -X, +Y, -Y, +Z, -Z.
    /// Empty draws every target's layer 0, the only layer a flat image has.
    /// A cube's other faces keep what they hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) color_target_array_layers: Vec<u32>,

    /// Draw call. `kind = "draw"` is non-indexed and `vertex_count`-driven;
    /// `kind = "draw_indexed"` reads `index_count` indices from `index_buffer`
    /// starting at `first_index`, each offset by `vertex_offset`. Fields the
    /// selected kind does not use stay on the wire so its shape is regular;
    /// send zeros.
    pub(crate) draw: EscalateRequestRunGraphicsDrawDraw,

    /// Render-area height in pixels.
    pub(crate) extent_height: u32,

    /// Render-area width in pixels.
    pub(crate) extent_width: u32,

    /// Carried for helpers that number each draw of a kernel in a batch, and
    /// read by nothing: the engine picks the slot of the kernel's ring each
    /// draw records through, one no running submission still reads and no
    /// earlier draw of the batch took. A batch drawing one kernel more times
    /// than `descriptor_sets_in_flight` declared at register time is refused.
    pub(crate) frame_index: u32,

    /// One per entry of `color_target_uuids`, in its order: `true` draws over
    /// the pixels the target holds — what an earlier draw of the batch or an
    /// earlier batch left there — and `false` clears it to transparent black
    /// first. A kept target nothing has written yet is cleared.
    pub(crate) keep_color_targets: Vec<bool>,

    /// `true` tests and writes against the depth `depth_target_uuid` holds, so
    /// this draw is depth-tested against an earlier draw's geometry; `false`
    /// clears it first. Must be false when the draw names no depth target.
    pub(crate) keep_depth_target: bool,

    /// Handle returned by a prior `register_graphics_kernel` response. The
    /// host looks up the cached `Arc<VulkanGraphicsKernel>` and dispatches
    /// against it. Dispatching with an unrecognized kernel_id returns an `err`
    /// response.
    pub(crate) kernel_id: String,

    /// Push-constant payload for this draw, lowercase hex. Must decode to
    /// exactly the kernel's declared `push_constant_size` (or empty if zero).
    pub(crate) push_constants_hex: String,

    /// The bytes of each uniform buffer the shaders declare, one per uniform
    /// buffer, each named as the shaders name it and holding at least the
    /// bytes they lay it out over. Empty for a kernel that declares none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) uniform_buffers: Vec<EscalateRequestRunGraphicsDrawUniformBuffer>,

    /// The geometry buffer each of the kernel's vertex input bindings pulls
    /// from this draw — exactly one per binding the kernel declared, each
    /// created with `vertex` usage. Empty for a kernel that declared none.
    pub(crate) vertex_buffers: Vec<EscalateRequestRunGraphicsDrawVertexBuffer>,

    /// UUID of the depth attachment texture, acquired as `depth32_float` with
    /// `depth_attachment` usage. Present exactly when the kernel declared an
    /// `attachment_depth_format`. Unless `keep_depth_target`, the pass clears
    /// it before drawing, to 0.0 for a `greater` or `greater_or_equal` test
    /// and to 1.0 otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) depth_target_uuid: Option<String>,

    /// The geometry buffer an indexed draw reads its indices from, created with
    /// `index` usage. Present exactly when `draw.kind` is `draw_indexed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) index_buffer: Option<EscalateRequestRunGraphicsDrawIndexBuffer>,

    /// Dynamic scissor rect for this draw. Required when the kernel declared
    /// `dynamic_state = "viewport_scissor"`; ignored otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) scissor: Option<EscalateRequestRunGraphicsDrawScissor>,

    /// Dynamic viewport for this draw. Required when the kernel's pipeline
    /// state declared `dynamic_state = "viewport_scissor"`; ignored otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) viewport: Option<EscalateRequestRunGraphicsDrawViewport>,
}

/// What a draw may bind a geometry buffer as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateGeometryBufferUsage {
    #[serde(rename = "index")]
    Index,

    #[serde(rename = "vertex")]
    Vertex,
}

/// Create a buffer a draw pulls vertices or indices from, every byte zero,
/// named by the surface id the answer carries. The helper fills it with
/// `refill_geometry_buffer` and releases it with `release_handle`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestCreateGeometryBuffer {
    /// How many bytes the buffer holds, a decimal string; zero is an `err`
    /// response.
    pub(crate) byte_size: String,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// What a draw may bind the buffer as: a non-empty array drawn from
    /// `vertex` and `index`.
    pub(crate) usage: Vec<EscalateGeometryBufferUsage>,
}

/// Copy the first `byte_count` bytes of a pixel buffer the helper acquired and
/// wrote into a geometry buffer it created, from byte `byte_offset` of the
/// geometry buffer on. Both must be held by the helper asking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRefillGeometryBuffer {
    /// How many bytes to copy, a decimal string.
    pub(crate) byte_count: String,

    /// Where in the geometry buffer the bytes land, a decimal string.
    pub(crate) byte_offset: String,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The surface id of the pixel buffer the bytes are copied from.
    pub(crate) staging_surface_id: String,

    /// The surface id of the geometry buffer the bytes are copied into.
    pub(crate) surface_id: String,
}
