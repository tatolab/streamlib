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
    /// in RHI errors and in validation-layer messages. Part of the `kernel_id`
    /// derivation: two registrations differing only in label are two kernels.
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

/// What a draw may bind a geometry buffer as, a scene's build read it as, or a
/// kernel read or write it as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateGeometryBufferUsage {
    #[serde(rename = "acceleration_structure_input")]
    AccelerationStructureInput,

    #[serde(rename = "index")]
    Index,

    /// A storage buffer binding, which a dispatch may write. Taken only beside
    /// another usage, and never beside `index`: a draw's indices are checked
    /// against what the helper filled the buffer with.
    #[serde(rename = "storage")]
    Storage,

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

    /// What the buffer is used as: a non-empty array drawn from `vertex`,
    /// `index`, `storage` and `acceleration_structure_input`.
    pub(crate) usage: Vec<EscalateGeometryBufferUsage>,
}

/// Where a helper's rewrite in place of a tensor storage buffer it acquired
/// stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateStorageBufferRewrite {
    /// The helper is about to hand out a writable view of the tensor.
    #[serde(rename = "begins")]
    Begins,

    /// The helper closed its writable view, its writes ordered ahead.
    #[serde(rename = "ends")]
    Ends,
}

/// Order a rewrite of a tensor storage buffer the helper acquired against the
/// reads of it its batches submit. As the rewrite `begins`, the host answers
/// once every submission of the helper's that read a storage buffer another
/// process may import has completed, and until it `ends` waits on every batch
/// binding the tensor before answering it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestOrderAStorageBufferRewrite {
    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// Whether the rewrite begins or ends.
    pub(crate) rewrite: EscalateStorageBufferRewrite,

    /// The surface id of the tensor storage buffer the helper rewrites.
    pub(crate) surface_id: String,
}

/// Wait for every submission of the helper's batches that copied out of a
/// pixel buffer, answered once the GPU has run them: the helper writes the
/// pixel buffer through its own mapping, with no wait on the GPU, as soon as
/// this is answered. Answered at once where none of them runs; a wait that
/// runs out is refused by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestWaitForTheGpuReadsOfAPixelBuffer {
    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The surface id of the pixel buffer the helper is about to write.
    pub(crate) surface_id: String,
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

/// Name the meshes a vertex buffer the helper created is filled with, one
/// after another, in place of those named before; none forgets them. A
/// recording that counts each mesh of a pass tells the triangles of an indexed
/// draw apart by them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestNameTheMeshesOfAVertexBuffer {
    /// The first vertex of each mesh, counted from where a draw binds the
    /// buffer, in order from vertex 0.
    pub(crate) first_vertices: Vec<u32>,

    /// The name of each mesh, one for each of `first_vertices`.
    pub(crate) names: Vec<String>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The surface id of the vertex buffer.
    pub(crate) surface_id: String,
}
