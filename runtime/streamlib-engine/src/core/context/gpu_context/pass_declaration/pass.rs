// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One pass of a [`super::PassList`] and every access it makes.

use std::ops::Range;
use std::sync::Arc;

use super::{HistoryView, KernelInterface, ResourceIndex};
use crate::core::rhi::{DrawCall, DrawIndexedCall, IndexRange, IndexType, MeshesOfADraw};
use crate::vulkan::rhi::MeshBuiltAgain;

/// The pipeline stages an access happens in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PassStages(u32);

impl PassStages {
    pub(crate) const NONE: Self = Self(0);
    /// A draw pulling its vertices and indices.
    pub(crate) const VERTEX_INPUT: Self = Self(1 << 0);
    pub(crate) const VERTEX_SHADER: Self = Self(1 << 1);
    pub(crate) const FRAGMENT_SHADER: Self = Self(1 << 2);
    /// The depth test before fragment shading.
    pub(crate) const EARLY_FRAGMENT_TESTS: Self = Self(1 << 3);
    /// The depth test and write after fragment shading.
    pub(crate) const LATE_FRAGMENT_TESTS: Self = Self(1 << 4);
    /// A draw writing its color targets.
    pub(crate) const COLOR_ATTACHMENT_OUTPUT: Self = Self(1 << 5);
    pub(crate) const COMPUTE_SHADER: Self = Self(1 << 6);
    /// A copy or a blit.
    pub(crate) const TRANSFER: Self = Self(1 << 7);
    /// A build of an acceleration structure.
    pub(crate) const ACCELERATION_STRUCTURE_BUILD: Self = Self(1 << 8);

    /// A draw reading the rate it shades each tile at.
    pub(crate) const SHADING_RATE_ATTACHMENT: Self = Self(1 << 9);

    /// Both stages of a depth test.
    pub(crate) const FRAGMENT_TESTS: Self =
        Self(Self::EARLY_FRAGMENT_TESTS.0 | Self::LATE_FRAGMENT_TESTS.0);
    /// Every stage a raster pass runs.
    pub(crate) const RASTER: Self = Self(
        Self::VERTEX_INPUT.0
            | Self::VERTEX_SHADER.0
            | Self::FRAGMENT_SHADER.0
            | Self::EARLY_FRAGMENT_TESTS.0
            | Self::LATE_FRAGMENT_TESTS.0
            | Self::COLOR_ATTACHMENT_OUTPUT.0
            | Self::SHADING_RATE_ATTACHMENT.0,
    );
    /// Every stage a shader reads or writes a binding in.
    pub(crate) const SHADERS: Self =
        Self(Self::VERTEX_SHADER.0 | Self::FRAGMENT_SHADER.0 | Self::COMPUTE_SHADER.0);

    const NAMED: [(Self, &'static str); 10] = [
        (Self::VERTEX_INPUT, "vertex input"),
        (Self::VERTEX_SHADER, "vertex shader"),
        (Self::FRAGMENT_SHADER, "fragment shader"),
        (Self::EARLY_FRAGMENT_TESTS, "early fragment tests"),
        (Self::LATE_FRAGMENT_TESTS, "late fragment tests"),
        (Self::COLOR_ATTACHMENT_OUTPUT, "color attachment output"),
        (Self::COMPUTE_SHADER, "compute shader"),
        (Self::TRANSFER, "transfer"),
        (
            Self::ACCELERATION_STRUCTURE_BUILD,
            "acceleration structure build",
        ),
        (Self::SHADING_RATE_ATTACHMENT, "shading rate attachment"),
    ];

    pub(crate) const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The stages of `self` that `other` does not hold.
    pub(crate) const fn outside(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Each stage named, joined for a refusal to say.
    pub(crate) fn names(self) -> String {
        let names: Vec<&str> = Self::NAMED
            .iter()
            .filter(|(stage, _)| self.contains(*stage))
            .map(|(_, name)| *name)
            .collect();
        if names.is_empty() {
            "no stage".to_string()
        } else {
            names.join(", ")
        }
    }
}

impl std::fmt::Display for PassStages {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.names())
    }
}

impl std::ops::BitOr for PassStages {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The mip levels and array layers of a texture an access names. A buffer is
/// one subresource, named by [`Self::FIRST_LEVEL_OF_THE_FIRST_LAYER`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SubresourceRange {
    pub(crate) mip_levels: Range<u32>,
    pub(crate) array_layers: Range<u32>,
}

impl SubresourceRange {
    pub(crate) const FIRST_LEVEL_OF_THE_FIRST_LAYER: Self = Self {
        mip_levels: 0..1,
        array_layers: 0..1,
    };

    /// Mip `level` of array `layer`.
    pub(crate) const fn level_of_layer(level: u32, layer: u32) -> Self {
        Self {
            mip_levels: level..level + 1,
            array_layers: layer..layer + 1,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.mip_levels.is_empty() || self.array_layers.is_empty()
    }

    /// Whether some mip level of some array layer is in both ranges.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        fn ranges_overlap(first: &Range<u32>, second: &Range<u32>) -> bool {
            first.start < second.end && second.start < first.end
        }
        ranges_overlap(&self.mip_levels, &other.mip_levels)
            && ranges_overlap(&self.array_layers, &other.array_layers)
    }
}

impl std::fmt::Display for SubresourceRange {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "mip levels {}..{} of array layers {}..{}",
            self.mip_levels.start,
            self.mip_levels.end,
            self.array_layers.start,
            self.array_layers.end
        )
    }
}

/// What a value a target is cleared to holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ClearValue {
    /// Red, green, blue and alpha, for a color target.
    Color([f32; 4]),
    /// For a depth target.
    Depth(f32),
}

/// What a target holds when its pass starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LoadOp {
    /// Every pixel starts at the value.
    Clear(ClearValue),
    /// The pixels the target holds are drawn over.
    Load,
    /// What the target held does not matter: every pixel is drawn.
    DontCare,
}

/// What a target keeps once its pass ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreOp {
    Store,
    /// Nothing after the pass reads what it drew.
    Discard,
}

/// Whether a storage binding is read, written or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a storage binding the wire carries is read, or read and written, so only \
                  the module's tests declare a write-only one"
    )
)]
pub(crate) enum StorageAccess {
    Read,
    Write,
    ReadWrite,
}

impl StorageAccess {
    /// Read and written where `written`, as a binding its shaders may write
    /// is; read alone otherwise, so a batch binding it hands its readers
    /// nothing new to wait for.
    pub(crate) fn read_unless_written(written: bool) -> Self {
        if written { Self::ReadWrite } else { Self::Read }
    }

    pub(crate) fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub(crate) fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// How a pass uses a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccessUsage {
    /// Element `element` of the sampled-texture binding `binding`; 0 for a
    /// binding of one texture.
    SampledRead {
        binding: u32,
        element: u32,
    },
    StorageImage {
        binding: u32,
        access: StorageAccess,
    },
    StorageBuffer {
        binding: u32,
        access: StorageAccess,
    },
    /// The buffer vertex input binding `binding` pulls from, from
    /// `byte_offset`.
    VertexBuffer {
        binding: u32,
        byte_offset: u64,
    },
    IndexBuffer {
        byte_offset: u64,
        index_type: IndexType,
    },
    /// The color target the fragment output at `location` lands in.
    ColorTarget {
        location: u32,
    },
    DepthTarget,
    /// The depth target of a draw whose pipeline tests against it and never
    /// writes it: kept as it is, so other passes may test and sample it in
    /// any order.
    DepthTargetOnlyTested,
    /// The rate a draw shades each tile of its picture at, read and kept.
    ShadingRates,
    /// What a copy or a mip-chain fill reads.
    TransferSource,
    /// What a copy or a mip-chain fill writes.
    TransferDestination,
    /// The top-level acceleration structure the shader traces rays through at
    /// `binding`.
    AccelerationStructureTraced {
        binding: u32,
    },
    /// The scene whose meshes a [`PassKind::MeshesBuiltAgain`] builds again.
    AccelerationStructureBuilt,
    /// The corners such a pass builds them over.
    AccelerationStructureBuildInput,
}

impl AccessUsage {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "read only by the dependency edges, which only the module's tests call"
        )
    )]
    pub(crate) fn reads(self) -> bool {
        match self {
            Self::SampledRead { .. }
            | Self::VertexBuffer { .. }
            | Self::IndexBuffer { .. }
            | Self::DepthTargetOnlyTested
            | Self::ShadingRates
            | Self::TransferSource
            | Self::AccelerationStructureTraced { .. }
            | Self::AccelerationStructureBuilt
            | Self::AccelerationStructureBuildInput => true,
            Self::StorageImage { access, .. } | Self::StorageBuffer { access, .. } => {
                access.reads()
            }
            Self::ColorTarget { .. } | Self::DepthTarget | Self::TransferDestination => false,
        }
    }

    pub(crate) fn writes(self) -> bool {
        match self {
            Self::StorageImage { access, .. } | Self::StorageBuffer { access, .. } => {
                access.writes()
            }
            Self::ColorTarget { .. }
            | Self::DepthTarget
            | Self::TransferDestination
            | Self::AccelerationStructureBuilt => true,
            Self::SampledRead { .. }
            | Self::VertexBuffer { .. }
            | Self::IndexBuffer { .. }
            | Self::DepthTargetOnlyTested
            | Self::ShadingRates
            | Self::TransferSource
            | Self::AccelerationStructureTraced { .. }
            | Self::AccelerationStructureBuildInput => false,
        }
    }

    /// Whether this is a storage image or a storage buffer binding.
    pub(crate) fn is_a_storage_binding(self) -> bool {
        matches!(self, Self::StorageImage { .. } | Self::StorageBuffer { .. })
    }

    /// Whether this is a target a raster pass loads and stores.
    pub(crate) fn is_attachment(self) -> bool {
        matches!(
            self,
            Self::ColorTarget { .. } | Self::DepthTarget | Self::DepthTargetOnlyTested
        )
    }

    /// Whether this writes its subresources, or is a target, which a raster
    /// pass stores even where it only tests it.
    pub(crate) fn writes_or_is_attachment(self) -> bool {
        self.writes() || self.is_attachment()
    }

    /// The kernel binding this usage names; `None` for one no binding names.
    pub(crate) fn kernel_binding(self) -> Option<u32> {
        match self {
            Self::SampledRead { binding, .. }
            | Self::StorageImage { binding, .. }
            | Self::StorageBuffer { binding, .. }
            | Self::AccelerationStructureTraced { binding } => Some(binding),
            Self::VertexBuffer { .. }
            | Self::IndexBuffer { .. }
            | Self::ColorTarget { .. }
            | Self::DepthTarget
            | Self::DepthTargetOnlyTested
            | Self::ShadingRates
            | Self::TransferSource
            | Self::TransferDestination
            | Self::AccelerationStructureBuilt
            | Self::AccelerationStructureBuildInput => None,
        }
    }

    /// Every stage this usage can happen in.
    pub(crate) fn stages_it_happens_in(self) -> PassStages {
        match self {
            Self::SampledRead { .. }
            | Self::StorageImage { .. }
            | Self::StorageBuffer { .. }
            | Self::AccelerationStructureTraced { .. } => PassStages::SHADERS,
            Self::VertexBuffer { .. } | Self::IndexBuffer { .. } => PassStages::VERTEX_INPUT,
            Self::ColorTarget { .. } => PassStages::COLOR_ATTACHMENT_OUTPUT,
            Self::DepthTarget | Self::DepthTargetOnlyTested => PassStages::FRAGMENT_TESTS,
            Self::ShadingRates => PassStages::SHADING_RATE_ATTACHMENT,
            Self::TransferSource | Self::TransferDestination => PassStages::TRANSFER,
            Self::AccelerationStructureBuilt | Self::AccelerationStructureBuildInput => {
                PassStages::ACCELERATION_STRUCTURE_BUILD
            }
        }
    }

    /// This usage named for a refusal to say.
    pub(crate) fn name(self) -> String {
        match self {
            Self::SampledRead { binding, element } => {
                format!("a sampled read of binding {binding} element {element}")
            }
            Self::StorageImage { binding, .. } => format!("the storage image at binding {binding}"),
            Self::StorageBuffer { binding, .. } => {
                format!("the storage buffer at binding {binding}")
            }
            Self::VertexBuffer { binding, .. } => {
                format!("the vertex buffer of vertex input binding {binding}")
            }
            Self::IndexBuffer { .. } => "the index buffer".to_string(),
            Self::ColorTarget { location } => format!("color target {location}"),
            Self::DepthTarget => "the depth target".to_string(),
            Self::DepthTargetOnlyTested => "the depth target it only tests".to_string(),
            Self::ShadingRates => "the rates it shades at".to_string(),
            Self::TransferSource => "the transfer source".to_string(),
            Self::TransferDestination => "the transfer destination".to_string(),
            Self::AccelerationStructureTraced { binding } => {
                format!("the acceleration structure at binding {binding}")
            }
            Self::AccelerationStructureBuilt => {
                "the scene whose meshes are built again".to_string()
            }
            Self::AccelerationStructureBuildInput => {
                "the corners the meshes are built over".to_string()
            }
        }
    }
}

impl std::fmt::Display for AccessUsage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.name())
    }
}

/// One use of one resource by one pass.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResourceAccess {
    pub(crate) resource: ResourceIndex,
    /// Which texture of a temporal history resource this names; `None` for
    /// every other class.
    pub(crate) history: Option<HistoryView>,
    pub(crate) usage: AccessUsage,
    pub(crate) stages: PassStages,
    pub(crate) subresources: SubresourceRange,
    /// What a target holds when the pass starts; `None` for anything that is
    /// no target.
    pub(crate) load: Option<LoadOp>,
    /// What a target keeps once the pass ends; `None` for anything that is no
    /// target.
    pub(crate) store: Option<StoreOp>,
}

/// A resource of a list as an access names it: its index, and for a
/// temporal history the view the access names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NamedResource {
    pub(crate) index: ResourceIndex,
    pub(crate) history: Option<HistoryView>,
}

impl From<ResourceIndex> for NamedResource {
    /// A resource with no history, named by its index alone.
    fn from(index: ResourceIndex) -> Self {
        Self {
            index,
            history: None,
        }
    }
}

impl ResourceAccess {
    /// `usage` of `resource` in `stages`, at its first mip level of its first
    /// layer, loading and storing nothing.
    pub(crate) fn of(
        resource: impl Into<NamedResource>,
        usage: AccessUsage,
        stages: PassStages,
    ) -> Self {
        let NamedResource { index, history } = resource.into();
        Self {
            resource: index,
            history,
            usage,
            stages,
            subresources: SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            load: None,
            store: None,
        }
    }

    /// A target of a raster pass, starting from `load` and storing what it
    /// draws.
    pub(crate) fn target(
        resource: impl Into<NamedResource>,
        usage: AccessUsage,
        load: LoadOp,
    ) -> Self {
        Self {
            load: Some(load),
            store: Some(StoreOp::Store),
            ..Self::of(resource, usage, usage.stages_it_happens_in())
        }
    }

    /// This access of `view` of a temporal history resource.
    #[cfg(test)]
    pub(crate) fn of_history(self, view: HistoryView) -> Self {
        Self {
            history: Some(view),
            ..self
        }
    }

    /// This access of `subresources`.
    pub(crate) fn of_subresources(self, subresources: SubresourceRange) -> Self {
        Self {
            subresources,
            ..self
        }
    }
}

/// A kernel a pass runs, by the id the engine registered it under and the
/// shape of its bindings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeclaredKernel {
    pub(crate) kernel_id: String,
    pub(crate) interface: Arc<KernelInterface>,
}

/// The draw call of a raster pass.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RasterDraw {
    Draw(DrawCall),
    DrawIndexed(DrawIndexedCall),
}

/// The bytes one uniform buffer of a kernel is filled with for one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UniformBufferFill {
    pub(crate) binding: u32,
    pub(crate) bytes: Vec<u8>,
}

/// A draw of a graphics kernel over a render area from the targets' origin.
#[derive(Debug, Clone)]
pub(crate) struct RasterPass {
    pub(crate) kernel: DeclaredKernel,
    pub(crate) draw: RasterDraw,
    /// The stretches of the index buffer an indexed draw reads, one after
    /// another, in place of the one `draw` names.
    pub(crate) index_ranges: Option<Arc<[IndexRange]>>,
    /// An indexed draw taken apart by the meshes it draws, for a submission
    /// that counts each.
    pub(crate) meshes: Option<Arc<MeshesOfADraw>>,
    pub(crate) extent: (u32, u32),
    pub(crate) push_constants: Vec<u8>,
    pub(crate) uniform_buffers: Vec<UniformBufferFill>,
    /// What it draws, each by the name its node calls it, as a JSON array of
    /// strings; `None` where the node named nothing.
    pub(crate) draws: Option<Arc<str>>,
}

/// A dispatch of a compute kernel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComputePass {
    pub(crate) kernel: DeclaredKernel,
    pub(crate) group_count: [u32; 3],
    pub(crate) push_constants: Vec<u8>,
    pub(crate) uniform_buffers: Vec<UniformBufferFill>,
}

/// Which meshes of the scene a pass names are built again, and how the corners
/// it names are laid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MeshesToBuildAgain {
    pub(crate) meshes: Vec<MeshBuiltAgain>,
    /// The bytes from one corner to the next.
    pub(crate) stride: u32,
    /// Where in each corner its position, three `f32`s, starts, in bytes.
    pub(crate) position_offset: u32,
}

/// What a pass runs. A copy's source and destination, and a mip-chain fill's
/// first level and the levels it fills from it, are its accesses.
#[derive(Debug, Clone)]
pub(crate) enum PassKind {
    Raster(RasterPass),
    Compute(ComputePass),
    /// One format and extent copied whole, from its transfer source to its
    /// transfer destination.
    Copy,
    /// Every level a texture's transfer destination names filled, each from
    /// the one before, starting from the level its transfer source names.
    MipChainFill,
    /// Every level and layer of the texture its one transfer destination
    /// names cleared to this value: the clear the engine records of a
    /// temporal history's previous view no frame has written, before any
    /// pass reads it.
    Clear(ClearValue),
    /// Meshes of a scene built again over the corners the pass reads, and the
    /// scene placed over them as it was last placed.
    MeshesBuiltAgain(MeshesToBuildAgain),
}

impl PassKind {
    /// What a raster pass draws, as [`RasterPass::draws`] states it.
    pub(crate) fn what_it_draws(&self) -> Option<&Arc<str>> {
        match self {
            Self::Raster(raster) => raster.draws.as_ref(),
            _ => None,
        }
    }

    /// Every stage this kind of pass runs.
    pub(crate) fn stages_it_runs(&self) -> PassStages {
        match self {
            Self::Raster(_) => PassStages::RASTER,
            Self::Compute(_) => PassStages::COMPUTE_SHADER,
            Self::Copy | Self::MipChainFill | Self::Clear(_) => PassStages::TRANSFER,
            Self::MeshesBuiltAgain(_) => PassStages::ACCELERATION_STRUCTURE_BUILD,
        }
    }

    /// The kernel this pass runs; `None` for a pass that runs none.
    pub(crate) fn kernel(&self) -> Option<&DeclaredKernel> {
        match self {
            Self::Raster(raster) => Some(&raster.kernel),
            Self::Compute(compute) => Some(&compute.kernel),
            Self::Copy | Self::MipChainFill | Self::Clear(_) | Self::MeshesBuiltAgain(_) => None,
        }
    }

    /// This kind named for a refusal to say.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Raster(_) => "a raster pass",
            Self::Compute(_) => "a compute pass",
            Self::Copy => "a copy",
            Self::MipChainFill => "a mip-chain fill",
            Self::Clear(_) => "a clear",
            Self::MeshesBuiltAgain(_) => "a build of a scene's meshes",
        }
    }
}

/// One pass: what it runs and every resource access it makes.
#[derive(Debug, Clone)]
pub(crate) struct PassDeclaration {
    /// What the pass is called in a refusal and in the GPU times it reports.
    pub(crate) name: String,
    pub(crate) kind: PassKind,
    pub(crate) accesses: Vec<ResourceAccess>,
}
