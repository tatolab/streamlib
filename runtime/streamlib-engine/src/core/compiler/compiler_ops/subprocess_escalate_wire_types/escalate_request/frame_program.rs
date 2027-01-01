// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one op a helper records GPU work through: a frame program, a list of
//! passes, each a draw, a dispatch, a copy or a mip-chain fill, run in the
//! order it names them over one table of resources.

use serde::{Deserialize, Serialize};

use super::{EscalateComputeBindingKind, EscalateGraphicsBindingKind};

/// A frame program declared: passes recorded into one command buffer in the
/// order they are listed, one submission for the lot. A pass reads what a
/// pass before it wrote. A declaration naming no `program` is a one-shot: it
/// runs once, every pass in it, and nothing of it is kept. A one-shot is
/// answered once the queue has it, where every surface it writes carries its
/// completion; any other is answered once its work is done. A declaration with
/// anything in it refused is refused whole, before anything is submitted. An
/// empty one is accepted and submits nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDeclareFrameProgram {
    /// The name a retained frame program is kept under; absent for a
    /// one-shot. A declaration naming one is resolved and kept, and runs no
    /// tick: each frame of it runs from a delta, laid out as the reply
    /// names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) program: Option<String>,

    /// Every resource the passes name, each by its place in this array.
    pub(crate) resources: Vec<EscalateRequestFrameProgramResource>,

    /// The passes, run in this order.
    pub(crate) passes: Vec<EscalateRequestPass>,

    /// Each binding or target that chooses among several of the resources,
    /// by name. A one-shot reads each one's first candidate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) selectors: Vec<EscalateRequestFrameProgramSelector>,

    /// The extent a texture or a draw's render area whose rule is
    /// `of_the_extent` follows: required where any does, and refused where
    /// none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) extent: Option<EscalateRequestExtent>,

    /// The call of the node's per-frame function the declaration runs in,
    /// numbered by the helper: every run of one call is one frame, counted
    /// against the project's budget of frames in flight. Absent for one run
    /// outside a frame, which is not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) frame_number: Option<u64>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}

/// A width and a height, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestExtent {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// The extent of a texture the engine holds for a frame program, or of a
/// draw's render area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestExtentRule {
    /// This extent, whatever the program's.
    Fixed(EscalateRequestExtent),
    /// The program's `extent`, each side shifted right by `shift` and at
    /// least one pixel.
    OfTheExtent(EscalateRequestExtentShifted),
}

impl EscalateRequestExtentRule {
    /// Whether this rule follows the program's extent.
    pub(crate) fn follows_the_extent(&self) -> bool {
        matches!(self, Self::OfTheExtent(_))
    }
}

/// How far an extent is shifted from the program's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestExtentShifted {
    /// The bits each side is shifted right by: 0 for the program's extent,
    /// 1 for half of it. Below 32.
    pub(crate) shift: u32,
}

/// One binding or target of one pass that chooses among `candidates`, each
/// a resource by its place in the program's resources. The resource the
/// binding or target names itself is not read: it reads the candidate
/// chosen, the first in a one-shot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestFrameProgramSelector {
    /// What the selector is called; unique within the program.
    pub(crate) name: String,

    /// The pass whose binding or target chooses, by its place in the passes.
    pub(crate) pass: u32,

    /// The binding or target that chooses.
    pub(crate) chooses: EscalateRequestSelectorChooses,

    /// The resources it chooses among, by their places in the program's
    /// resources; at least one.
    pub(crate) candidates: Vec<u32>,
}

/// The binding or target of a pass a selector chooses the resource of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestSelectorChooses {
    /// A binding of a draw or a dispatch, named as the shaders name it.
    Binding(EscalateRequestSelectedBinding),
    /// A draw's color target, by its place in the draw's color targets.
    ColorTarget(u32),
    /// A draw's depth target.
    DepthTarget,
}

impl EscalateRequestSelectorChooses {
    /// What this chooses for in one pass, as each binding, target or depth
    /// target answers it: that of the binding among `bindings`, each its
    /// name, its element and what it answers, of this name and element, of
    /// the color target among `color_targets` at this index, or of
    /// `depth_target`; `None` where the pass holds none such. A dispatch has
    /// no target. The place in a program's resources a binding or target
    /// reads, and what it takes, are each found through this one match.
    pub(crate) fn place_it_chooses_among<'name, Place>(
        &self,
        bindings: impl IntoIterator<Item = (&'name str, u32, Place)>,
        color_targets: impl IntoIterator<Item = Place>,
        depth_target: Option<Place>,
    ) -> Option<Place> {
        match self {
            Self::Binding(chosen) => bindings
                .into_iter()
                .find(|(name, element, _)| *name == chosen.name && *element == chosen.element)
                .map(|(_, _, place)| place),
            Self::ColorTarget(index) => color_targets.into_iter().nth(*index as usize),
            Self::DepthTarget => depth_target,
        }
    }
}

/// A binding a selector chooses the resource of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestSelectedBinding {
    /// The shaders' own name for the binding.
    pub(crate) name: String,

    /// The element of an array of textures the binding entry binds; 0, and
    /// left out, for a binding of one resource.
    #[serde(default)]
    pub(crate) element: u32,
}

/// What the previous view of a temporal history reads in a frame where no
/// frame before has written it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestHistoryWhenNeverWritten {
    /// The texture cleared to this value: red, green, blue and alpha for a
    /// color texture, one depth for a depth texture.
    Clear(Vec<f32>),
    /// Each binding or target of the selector that reads the previous view
    /// reads this other candidate of the selector instead.
    SelectorCandidate(EscalateRequestSelectorCandidate),
}

/// One candidate of a selector, by the selector's name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestSelectorCandidate {
    pub(crate) selector: String,

    /// The candidate, by its place in the program's resources.
    pub(crate) resource: u32,
}

/// The number a declaration names one of its per-frame values by: every
/// slot naming one number reads one value, which a delta's arena lays out
/// once for all of them. A number, never a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct PerFrameValueNumber(pub(crate) u32);

impl std::fmt::Display for PerFrameValueNumber {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Which values of a draw a retained frame program takes per frame in place
/// of those it was declared with, each by the number of the per-frame value
/// it reads; none where left out. Passes naming one number read one value,
/// which a delta's arena lays out once for all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassSlots {
    /// The push constants; the kernel declares some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) push_constants: Option<PerFrameValueNumber>,

    /// Each uniform buffer, named as the shaders name it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) uniform_buffers: Vec<EscalateRequestPerFrameUniformBuffer>,

    /// The counts the draw reads its vertices, indices and instances by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) draw_counts: Option<PerFrameValueNumber>,

    /// The viewport and scissor of a draw whose render area is fixed and
    /// which names both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) viewport_scissor: Option<PerFrameValueNumber>,
}

/// One uniform buffer of a draw a retained frame program takes per frame:
/// its name, as the shaders name it, and the number of the per-frame value
/// it reads; the whole buffer, or, at the offsets `patched_at_offsets`
/// names, a few bytes of it, the rest holding the bytes it was declared with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestPerFrameUniformBuffer {
    pub(crate) name: String,
    pub(crate) per_frame_value_number: PerFrameValueNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) patched_at_offsets: Option<EscalateRequestUniformBufferPatchedAt>,
}

/// Where a per-frame value of `bytes` bytes is written into a uniform
/// buffer's declared bytes each frame: at each of `offsets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestUniformBufferPatchedAt {
    pub(crate) offsets: Vec<u32>,
    pub(crate) bytes: u32,
}

/// Which values of a dispatch a retained frame program takes per frame in
/// place of those it was declared with, each by the number of the per-frame
/// value it reads; none where left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDispatchPassSlots {
    /// The push constants; the kernel declares some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) push_constants: Option<PerFrameValueNumber>,

    /// The group counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) group_count: Option<PerFrameValueNumber>,
}

/// Whether `value` is its type's default, as the slots of a pass naming no
/// per-frame value are, which the wire leaves out.
fn is_default<Value: Default + PartialEq>(value: &Value) -> bool {
    *value == Value::default()
}

/// The enable bits a frame program's passes name: each below this.
pub(crate) const ENABLE_BITS_OF_A_FRAME_PROGRAM: u32 =
    crate::iceoryx2::FrameProgramPassEnableBits::BITS;

/// One resource a frame program names: a surface the helper holds, or a
/// texture the engine holds for it, named by what it is rather than by an id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestFrameProgramResource {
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
    /// A frame of a GPU pool slot a retained program reads, which each tick
    /// names by its pool, slot and generation; only in a declaration naming
    /// a program.
    Imported(EscalateRequestImportedPerFrame),
}

impl EscalateRequestFrameProgramResource {
    /// The shape this resource declares the texture the engine holds for it
    /// in; `None` for a surface the helper holds.
    pub(crate) fn shape_declared(&self) -> Option<&EscalateRequestTextureShapeDeclared> {
        match self {
            Self::SurfaceId(_) | Self::Imported(_) => None,
            Self::Export(export) => Some(&export.shape),
            Self::Transient(texture) => Some(&texture.shape),
            Self::History(history) => Some(&history.shape),
        }
    }
}

/// What kind of resource an imported slot of a frame program reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EscalateRequestImportedKind {
    /// A texture, sampled, stored to or drawn into as its usage allows.
    Texture,
    /// A pixel buffer, bound as a storage buffer or copied from.
    PixelBuffer,
    /// A tensor storage buffer, its format the element type, bound as a
    /// storage buffer.
    StorageBuffer,
}

/// An imported slot of a retained frame program: the kind, format, usage
/// and shape every frame a tick names for it is checked to be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestImportedPerFrame {
    pub(crate) kind: EscalateRequestImportedKind,
    /// A texture format or a pixel format, as the wire names it.
    pub(crate) format: String,
    /// The usage each frame of a texture holds at least; empty for a pixel
    /// buffer and a storage buffer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) usage: Vec<String>,
    /// The shape of each frame of a storage buffer, outermost dimension
    /// first; empty for a texture and a pixel buffer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) shape: Vec<u64>,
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
    pub(crate) shape: EscalateRequestTextureShapeDeclared,
}

/// A texture the engine holds for a node's lists under `name`, of one shape:
/// allocated the first time the name is named, and again when its shape
/// changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestTextureHeldByTheEngine {
    pub(crate) name: String,
    pub(crate) shape: EscalateRequestTextureShapeDeclared,
}

/// The extent rule, format and usage a frame program declares a texture the
/// engine holds for it in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestTextureShapeDeclared {
    pub(crate) extent_rule: EscalateRequestExtentRule,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
}

/// Which texture of a temporal history a list names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EscalateRequestHistoryView {
    /// The texture this frame writes.
    Current,
    /// The texture the frame before wrote, which this frame only reads; it
    /// holds nothing until a frame has written it, and reads
    /// `when_never_written` then, where the view names it.
    Previous {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when_never_written: Option<EscalateRequestHistoryWhenNeverWritten>,
    },
}

/// One texture of the temporal history the engine holds for a node's lists
/// under `name`, of one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestTemporalHistoryView {
    pub(crate) name: String,
    pub(crate) shape: EscalateRequestTextureShapeDeclared,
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

impl EscalateRequestTextureShapeDeclared {
    /// The format and usage of the texture in `extent`, the one its extent
    /// rule comes to.
    pub(crate) fn shape_in(
        &self,
        extent: EscalateRequestExtent,
    ) -> EscalateRequestTextureShape<'_> {
        EscalateRequestTextureShape {
            width: extent.width,
            height: extent.height,
            format: &self.format,
            usage: &self.usage,
        }
    }
}

/// One pass of a [`EscalateRequestDeclareFrameProgram`].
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

    #[serde(rename = "build_meshes_again")]
    BuildMeshesAgain(EscalateRequestBuildMeshesAgainPass),
}

impl EscalateRequestPass {
    /// The kind of pass this is, as the wire names it.
    pub(crate) fn kind_named(&self) -> &'static str {
        match self {
            Self::Draw(_) => "draw",
            Self::Dispatch(_) => "dispatch",
            Self::Copy(_) => "copy",
            Self::FillMipChain(_) => "fill_mip_chain",
            Self::BuildMeshesAgain(_) => "build_meshes_again",
        }
    }

    /// The name its caller gave the pass, taken out of it.
    pub(crate) fn take_given_name(&mut self) -> Option<String> {
        match self {
            Self::Draw(draw) => draw.name.take(),
            Self::Dispatch(dispatch) => dispatch.name.take(),
            Self::Copy(copy) => copy.name.take(),
            Self::FillMipChain(fill) => fill.name.take(),
            Self::BuildMeshesAgain(build) => build.name.take(),
        }
    }

    /// The enable bit the pass names, if any.
    pub(crate) fn enable_bit(&self) -> Option<u32> {
        match self {
            Self::Draw(draw) => draw.enable_bit,
            Self::Dispatch(dispatch) => dispatch.enable_bit,
            Self::Copy(copy) => copy.enable_bit,
            Self::FillMipChain(fill) => fill.enable_bit,
            Self::BuildMeshesAgain(build) => build.enable_bit,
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

/// The texture of the rate a draw shades each tile of its picture at: an
/// `r8_unorm` one created with `shading_rate` usage, a texel for each 16 by 16
/// pixels of the render area at least. A texel of `n / 255` shades each block
/// of `2^(n >> 2)` pixels across and `2^(n & 3)` down once, each at most 4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassShadingRates {
    /// The texture, by its place in the list's resources.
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

/// The geometry buffer an indexed draw reads the ranges of its indices from:
/// two little-endian `uint32` a range, its first index and how many. The draw
/// reads `draw.range_count` of them from `draw.first_range`, one after
/// another, each within the indices `draw` names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDrawPassIndexRanges {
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

    /// What the pass draws, each by the name its node calls it, such as its
    /// materials: what a recording tells the pass by where its name changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) draws: Vec<String>,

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

    /// The texture of the rate the draw shades each tile of its picture at;
    /// every pixel is shaded when left out, and on a device that serves no
    /// rates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) shading_rates: Option<EscalateRequestDrawPassShadingRates>,

    /// One per vertex input binding the kernel declares.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) vertex_buffers: Vec<EscalateRequestDrawPassVertexBuffer>,

    /// Present exactly when `draw.kind` is `draw_indexed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) index_buffer: Option<EscalateRequestDrawPassIndexBuffer>,

    /// The ranges of its indices an indexed draw reads; all of them when left
    /// out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) index_ranges: Option<EscalateRequestDrawPassIndexRanges>,

    /// The draw call itself.
    pub(crate) draw: EscalateRequestDrawPassDraw,

    /// The extent the draw renders over: a fixed one, which takes an explicit
    /// `viewport` and `scissor`, or the program's extent shifted, over the
    /// whole of which the draw renders.
    pub(crate) render_area: EscalateRequestExtentRule,

    /// Push-constant payload for this draw, lowercase hex: exactly the
    /// kernel's declared `push_constant_size`, or empty when that is 0.
    pub(crate) push_constants_hex: String,

    /// The bytes of each uniform buffer the shaders declare, each named as
    /// the shaders name it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) uniform_buffers: Vec<EscalateRequestDrawPassUniformBuffer>,

    /// Required when the kernel declared `dynamic_state = "viewport_scissor"`;
    /// only with a fixed `render_area`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scissor: Option<EscalateRequestDrawPassScissor>,

    /// Required when the kernel declared `dynamic_state = "viewport_scissor"`;
    /// only with a fixed `render_area`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) viewport: Option<EscalateRequestDrawPassViewport>,

    /// The bit of a retained frame program's enable bits that runs the pass,
    /// below [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; several passes may name one.
    /// A one-shot runs every pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enable_bit: Option<u32>,

    /// Which of the draw's values a retained frame program takes per frame.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) slots: EscalateRequestDrawPassSlots,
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

    /// The first range of `index_ranges` the draw reads.
    #[serde(default)]
    pub(crate) first_range: u32,

    pub(crate) first_vertex: u32,

    pub(crate) index_count: u32,

    pub(crate) instance_count: u32,

    pub(crate) kind: EscalateRequestDrawPassDrawKind,

    /// How many ranges of `index_ranges` the draw reads.
    #[serde(default)]
    pub(crate) range_count: u32,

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

    /// The bit of a retained frame program's enable bits that runs the pass,
    /// below [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; several passes may name one.
    /// A one-shot runs every pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enable_bit: Option<u32>,

    /// Which of the dispatch's values a retained frame program takes per
    /// frame.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) slots: EscalateRequestDispatchPassSlots,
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

    /// The bit of a retained frame program's enable bits that runs the pass,
    /// below [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; several passes may name one.
    /// A one-shot runs every pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enable_bit: Option<u32>,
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

    /// The bit of a retained frame program's enable bits that runs the pass,
    /// below [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; several passes may name one.
    /// A one-shot runs every pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enable_bit: Option<u32>,
}

/// Meshes of a scene `build_scene_of_triangle_meshes` answered with built again
/// over the corners a geometry buffer holds once the passes before this one
/// have run, and the scene's meshes placed over them where they were placed
/// last: the rays the passes after this one trace find them as they now are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestBuildMeshesAgainPass {
    /// What the pass is called in a refusal and in the GPU times it reports;
    /// `build_meshes_again N of this batch` when left out, or nothing for a
    /// list of this one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,

    /// The scene, by its place in the list's resources.
    pub(crate) scene: u32,

    /// The geometry buffer the corners lie in, by its place in the list's
    /// resources: one created with `acceleration_structure_input` among its
    /// usages.
    pub(crate) corners: u32,

    /// The bytes from one corner to the next.
    pub(crate) stride: u32,

    /// Where in each corner its position, three f32s, starts, in bytes.
    pub(crate) position_offset: u32,

    /// Each mesh to build, as its place among the scene's and its first corner
    /// in `corners`, lowercase hex-encoded little-endian u32 pairs: some of
    /// those the scene was built to have built again, of as many corners as it
    /// was built with.
    pub(crate) meshes_hex: String,

    /// The bit of a retained frame program's enable bits that runs the pass,
    /// below [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; several passes may name one.
    /// A one-shot runs every pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enable_bit: Option<u32>,
}
