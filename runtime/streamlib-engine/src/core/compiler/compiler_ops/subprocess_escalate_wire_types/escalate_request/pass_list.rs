// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one op a helper records GPU work through: a list of passes, each a
//! draw, a dispatch, a copy or a mip-chain fill, run in the order it names
//! them over one table of resources.

use serde::{Deserialize, Serialize};

use super::{EscalateComputeBindingKind, EscalateGraphicsBindingKind};

/// Passes recorded into one command buffer in the order they are listed: one
/// submission for the lot. A pass reads what a pass before it wrote. A list
/// holding a draw is answered once the queue has it; any other is answered
/// once its work is done, so its writes are visible to the caller. A list with
/// any pass refused is refused whole, before anything is submitted. An empty
/// list is accepted and submits nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestRunPasses {
    /// Every resource the passes name, each by its place in this array.
    pub(crate) resources: Vec<EscalateRequestPassListResource>,

    /// The passes, run in this order.
    pub(crate) passes: Vec<EscalateRequestPass>,

    /// The call of the node's per-frame function the list is recorded in,
    /// numbered by the helper: every list of one call is one frame, counted
    /// against the project's budget of frames in flight. Absent for a list
    /// recorded outside a frame, which is not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) frame_number: Option<u64>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}

/// One resource a pass list names: a surface the helper holds, or a texture
/// the engine holds for it, named by what it is rather than by an id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestPassListResource {
    /// Any surface id the engine can resolve: a texture, a pixel buffer, a
    /// tensor storage buffer, or a geometry buffer the helper holds.
    SurfaceId(String),
    /// The texture of a node output pool the list writes this frame: the
    /// engine picks the pool's slot as it runs the list, and the reply names
    /// the frame it published.
    Export(EscalateRequestExportedTexture),
    /// A texture the engine holds for the node's lists under a name, written
    /// and read within a list.
    Transient(EscalateRequestTextureHeldByTheEngine),
    /// One of the two textures the engine holds for the node's lists under a
    /// name and flips each frame: the one this frame writes, or the one the
    /// frame before wrote.
    History(EscalateRequestTemporalHistoryView),
}

/// The texture a list exports through the node output pool `output_pool_key`,
/// as an `acquire_texture` from that pool would name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestExportedTexture {
    pub(crate) output_pool_key: String,
    /// How many slots the pool rotates through before the slots the node's
    /// output links keep.
    pub(crate) rotation_depth: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
}

/// A texture the engine holds for a node's lists under `name`, of one shape:
/// allocated the first time the name is named, and again when its shape
/// changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestTextureHeldByTheEngine {
    pub(crate) name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
}

/// Which texture of a temporal history a list names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EscalateRequestHistoryView {
    /// The texture this frame writes.
    Current,
    /// The texture the frame before wrote, which this frame only reads; it
    /// holds nothing the first frame.
    Previous,
}

/// One texture of the temporal history the engine holds for a node's lists
/// under `name`, of one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestTemporalHistoryView {
    pub(crate) name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
    pub(crate) view: EscalateRequestHistoryView,
}

/// The extent, format and usage a list names a texture in, borrowed from the
/// request that names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EscalateRequestTextureShape<'request> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: &'request str,
    pub(crate) usage: &'request [String],
}

impl EscalateRequestExportedTexture {
    /// The extent, format and usage of the texture the list exports.
    pub(crate) fn shape(&self) -> EscalateRequestTextureShape<'_> {
        EscalateRequestTextureShape {
            width: self.width,
            height: self.height,
            format: &self.format,
            usage: &self.usage,
        }
    }
}

impl EscalateRequestTextureHeldByTheEngine {
    /// The extent, format and usage of the texture the engine holds.
    pub(crate) fn shape(&self) -> EscalateRequestTextureShape<'_> {
        EscalateRequestTextureShape {
            width: self.width,
            height: self.height,
            format: &self.format,
            usage: &self.usage,
        }
    }
}

impl EscalateRequestTemporalHistoryView {
    /// The extent, format and usage of both textures of the history.
    pub(crate) fn shape(&self) -> EscalateRequestTextureShape<'_> {
        EscalateRequestTextureShape {
            width: self.width,
            height: self.height,
            format: &self.format,
            usage: &self.usage,
        }
    }
}

/// One pass of a [`EscalateRequestRunPasses`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub(crate) enum EscalateRequestPass {
    #[serde(rename = "draw")]
    /// Boxed: a draw carries far more than any other pass.
    Draw(Box<EscalateRequestDrawPass>),

    #[serde(rename = "dispatch")]
    Dispatch(EscalateRequestDispatchPass),

    #[serde(rename = "copy")]
    Copy(EscalateRequestCopyPass),

    #[serde(rename = "fill_mip_chain")]
    FillMipChain(EscalateRequestFillMipChainPass),
}

impl EscalateRequestPass {
    /// The kind of pass this is, as the wire names it, and the name its
    /// caller gave it, if any.
    pub(crate) fn kind_and_given_name(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Draw(draw) => ("draw", draw.name.as_deref()),
            Self::Dispatch(dispatch) => ("dispatch", dispatch.name.as_deref()),
            Self::Copy(copy) => ("copy", copy.name.as_deref()),
            Self::FillMipChain(fill) => ("fill_mip_chain", fill.name.as_deref()),
        }
    }
}

/// What a target holds when its pass starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestTargetLoadOp {
    /// Every pixel starts at `clear_value`, or at transparent black for a
    /// color target and at the depth the kernel's test lets every first
    /// fragment pass against for a depth target, where it names none.
    #[serde(rename = "clear")]
    Clear,
    /// The pixels the target holds are drawn over: what an earlier pass or an
    /// earlier list left there. A target nothing has written yet is cleared.
    #[serde(rename = "load")]
    Load,
    /// What the target held does not matter: every pixel is drawn.
    #[serde(rename = "dont_care")]
    DontCare,
}

/// What a target keeps once its pass ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestTargetStoreOp {
    #[default]
    #[serde(rename = "store")]
    Store,
    /// Nothing after the pass reads what it drew.
    #[serde(rename = "discard")]
    Discard,
}

/// One target a draw renders into: one mip level of one array layer of a
/// texture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestPassTarget {
    /// The texture, by its place in the list's resources.
    pub(crate) resource: u32,

    /// The mip level drawn into; 0 when left out.
    #[serde(default)]
    pub(crate) mip_level: u32,

    /// The array layer drawn into, a cube's face 0 to 5 in the order +X, -X,
    /// +Y, -Y, +Z, -Z; 0 when left out.
    #[serde(default)]
    pub(crate) array_layer: u32,

    pub(crate) load: EscalateRequestTargetLoadOp,

    /// The value a cleared target starts at: red, green, blue and alpha for a
    /// color target, one depth for a depth target. Only with `load` `clear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) clear_value: Option<Vec<f32>>,

    #[serde(default)]
    pub(crate) store: EscalateRequestTargetStoreOp,
}

/// One resource bound for a single draw, named as the shaders name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassBinding {
    /// Resource kind the caller believes is at this name. Must match the
    /// kernel's reflected kind.
    pub(crate) kind: EscalateGraphicsBindingKind,

    /// The shaders' own name for the binding.
    pub(crate) name: String,

    /// The resource bound, by its place in the list's resources.
    pub(crate) resource: u32,

    /// The element of an array of textures this entry binds: 0, and left out,
    /// for a binding of one resource. An element left out reads element 0's
    /// texture.
    #[serde(default)]
    pub(crate) element: u32,
}

/// The geometry buffer one vertex input binding of a draw pulls from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassVertexBuffer {
    /// The kernel's vertex input binding this buffer fills.
    pub(crate) binding: u32,

    /// Byte offset into the buffer where vertex 0 starts, a decimal string.
    pub(crate) offset: String,

    /// A geometry buffer created with `vertex` usage, by its place in the
    /// list's resources.
    pub(crate) resource: u32,
}

/// The geometry buffer an indexed draw reads its indices from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassIndexBuffer {
    pub(crate) index_type: EscalateRequestDrawPassIndexType,

    /// Byte offset into the buffer where index 0 starts, a decimal string.
    pub(crate) offset: String,

    /// A geometry buffer created with `index` usage, by its place in the
    /// list's resources.
    pub(crate) resource: u32,
}

/// One offscreen draw of a registered graphics kernel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPass {
    /// What the pass is called in a refusal and in the GPU times it reports;
    /// `draw N of this batch` when left out, the Nth draw of the list, or
    /// nothing for a list of this one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,

    /// Handle a prior `register_graphics_kernel` response returned.
    pub(crate) kernel_id: String,

    /// Every binding the shaders declare, each named as the shaders name it.
    /// Bindings do not persist between draws.
    pub(crate) bindings: Vec<EscalateRequestDrawPassBinding>,

    /// One per entry of the kernel's `attachment_color_formats`, in its order:
    /// the fragment stage's output at location N lands in entry N.
    pub(crate) color_targets: Vec<EscalateRequestPassTarget>,

    /// Present exactly when the kernel declared an `attachment_depth_format`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) depth_target: Option<EscalateRequestPassTarget>,

    /// One per vertex input binding the kernel declares.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) vertex_buffers: Vec<EscalateRequestDrawPassVertexBuffer>,

    /// Present exactly when `draw.kind` is `draw_indexed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) index_buffer: Option<EscalateRequestDrawPassIndexBuffer>,

    /// The draw call itself.
    pub(crate) draw: EscalateRequestDrawPassDraw,

    /// Render-area height in pixels.
    pub(crate) extent_height: u32,

    /// Render-area width in pixels.
    pub(crate) extent_width: u32,

    /// Push-constant payload for this draw, lowercase hex: exactly the
    /// kernel's declared `push_constant_size`, or empty when that is 0.
    pub(crate) push_constants_hex: String,

    /// The bytes of each uniform buffer the shaders declare, each named as
    /// the shaders name it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) uniform_buffers: Vec<EscalateRequestDrawPassUniformBuffer>,

    /// Required when the kernel declared `dynamic_state = "viewport_scissor"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scissor: Option<EscalateRequestDrawPassScissor>,

    /// Required when the kernel declared `dynamic_state = "viewport_scissor"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) viewport: Option<EscalateRequestDrawPassViewport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestDrawPassDrawKind {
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
pub(crate) struct EscalateRequestDrawPassDraw {
    pub(crate) first_index: u32,

    pub(crate) first_instance: u32,

    pub(crate) first_vertex: u32,

    pub(crate) index_count: u32,

    pub(crate) instance_count: u32,

    pub(crate) kind: EscalateRequestDrawPassDrawKind,

    pub(crate) vertex_count: u32,

    pub(crate) vertex_offset: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassUniformBuffer {
    /// The uniform buffer's name, as the shaders name it.
    pub(crate) name: String,

    /// What it holds, lowercase hex, laid out as the shaders lay it out.
    pub(crate) bytes_hex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestDrawPassIndexType {
    #[serde(rename = "uint16")]
    Uint16,

    #[serde(rename = "uint32")]
    Uint32,
}

/// Dynamic scissor rect for this draw. Required when the kernel declared
/// `dynamic_state = "viewport_scissor"`; ignored otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassScissor {
    pub(crate) height: u32,

    pub(crate) width: u32,

    pub(crate) x: i32,

    pub(crate) y: i32,
}

/// Dynamic viewport for this draw. Required when the kernel's pipeline state
/// declared `dynamic_state = "viewport_scissor"`; ignored otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassViewport {
    pub(crate) height: f32,

    pub(crate) max_depth: f32,

    pub(crate) min_depth: f32,

    pub(crate) width: f32,

    pub(crate) x: f32,

    pub(crate) y: f32,
}

/// One resource bound for a single dispatch, named as the shader names it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDispatchPassBinding {
    /// Resource kind the caller believes is at this name. Must match the
    /// kernel's reflected kind.
    pub(crate) kind: EscalateComputeBindingKind,

    /// The shader's own name for the binding.
    pub(crate) name: String,

    /// The resource bound, by its place in the list's resources.
    pub(crate) resource: u32,
}

/// One dispatch of a registered compute kernel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDispatchPass {
    /// What the pass is called in a refusal and in the GPU times it reports;
    /// `dispatch N of this batch` when left out, or nothing for a list of
    /// this one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,

    /// Handle a prior `register_compute_kernel` response returned.
    pub(crate) kernel_id: String,

    /// Every binding the shader declares, each named as the shader names it.
    pub(crate) bindings: Vec<EscalateRequestDispatchPassBinding>,

    /// `vkCmdDispatch` groupCountX.
    pub(crate) group_count_x: u32,

    /// `vkCmdDispatch` groupCountY.
    pub(crate) group_count_y: u32,

    /// `vkCmdDispatch` groupCountZ.
    pub(crate) group_count_z: u32,

    /// Push-constant payload for this dispatch, lowercase hex: exactly the
    /// kernel's declared push-constant size, or empty when that is 0.
    pub(crate) push_constants_hex: String,
}

/// One copy of one format and extent, whole, converting and scaling nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestCopyPass {
    /// What the pass is called in a refusal and in the GPU times it reports;
    /// `copy N of this batch` when left out, or nothing for a list of this
    /// one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,

    /// The resource copied from, by its place in the list's resources: a
    /// texture a pass before this one, or an earlier list, wrote, or a pixel
    /// buffer.
    pub(crate) source: u32,

    /// The resource copied into, by its place in the list's resources: a
    /// texture or a pixel buffer that takes a write-back.
    pub(crate) destination: u32,
}

/// Every mip level of a texture below level 0 filled from level 0, each a
/// linear-filtered blit of the one before. Every level rests where a kernel
/// samples it after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestFillMipChainPass {
    /// What the pass is called in a refusal and in the GPU times it reports;
    /// `fill_mip_chain N of this batch` when left out, or nothing for a list
    /// of this one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,

    /// The texture, by its place in the list's resources: one of more than
    /// one mip level whose level 0 a pass before this one, or an earlier
    /// list, wrote.
    pub(crate) resource: u32,
}
