// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each kind of access a pass makes needs of the subresources it names:
//! the stages it runs in, what it reads and writes there, and the layout it
//! finds an image in. The one table every barrier the graph plans is drawn
//! from.

use streamlib_consumer_rhi::VulkanLayout;

use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

/// What a target holds when its pass starts, as the pass declared it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TargetLoad {
    /// Cleared to the value the pass names: what it held is discarded.
    Clear,
    /// Drawn over: what it holds is read, or cleared to the kernel's
    /// never-written value where nothing has written it.
    Keep,
    /// Every pixel is drawn, so what it held does not matter.
    DontCare,
}

impl TargetLoad {
    /// Whether the pass reads what the target held before it.
    pub(crate) fn reads_what_it_held(self) -> bool {
        self == Self::Keep
    }
}

/// What a target keeps once its pass ends, as the pass declared it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TargetStore {
    Keep,
    /// Nothing reads what the pass drew.
    Discard,
}

/// One kind of access a pass of the graph makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GraphAccessKind {
    /// Sampled through a combined image sampler.
    SampledRead,
    /// A storage image, read, written or both.
    StorageImage {
        reads: bool,
        writes: bool,
    },
    /// A storage buffer, read, written or both.
    StorageBuffer {
        reads: bool,
        writes: bool,
    },
    /// Vertices pulled by the vertex input.
    VertexBuffer,
    /// Indices pulled by the vertex input.
    IndexBuffer,
    ColorTarget {
        load: TargetLoad,
        store: TargetStore,
    },
    DepthTarget {
        load: TargetLoad,
        store: TargetStore,
    },
    /// A depth target the draw tests against and never writes, loaded and left
    /// as it is.
    DepthTargetOnlyTested,
    /// The rate a draw shades each tile of its picture at.
    ShadingRates,
    TransferSource,
    /// Written by a transfer; `discards` where the transfer replaces every
    /// texel of each subresource it names, so what they held is not kept.
    TransferDestination {
        discards: bool,
    },
    /// An acceleration structure a shader traces rays through.
    AccelerationStructureTraced,
    /// A scene whose meshes are built again: what its meshes were is read to
    /// refit them.
    AccelerationStructureBuilt,
    /// The corners the meshes of a scene are built over.
    AccelerationStructureBuildInput,
}

impl GraphAccessKind {
    /// Whether the access writes what it names.
    pub(crate) fn writes(self) -> bool {
        scope_of(self, VulkanStage::NONE, true).writes_anything()
    }
}

/// What one access needs of each subresource it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AccessScope {
    /// Where it happens, and what of the subresource it reads there.
    pub(crate) reads: StagesAndAccesses,
    /// Where it happens, and what of the subresource it writes there.
    pub(crate) writes: StagesAndAccesses,
    /// The stages and accesses its barrier makes earlier writes visible to.
    pub(crate) waits_in: StagesAndAccesses,
    /// The layout it finds an image in; `None` for a buffer.
    pub(crate) layout: Option<VulkanLayout>,
    /// Whether what the subresource held is not kept.
    pub(crate) discards: bool,
}

impl AccessScope {
    /// Only read, by `readers`: an image in `layout`, or a buffer in none.
    pub(crate) fn only_reading(readers: StagesAndAccesses, layout: Option<VulkanLayout>) -> Self {
        Self {
            reads: readers,
            writes: StagesAndAccesses::NOTHING,
            waits_in: readers,
            layout,
            discards: false,
        }
    }

    /// What this and `other`, two accesses one pass makes of one subresource
    /// in one layout, need together.
    pub(crate) fn together_with(self, other: Self) -> Self {
        Self {
            reads: self.reads.and(other.reads),
            writes: self.writes.and(other.writes),
            waits_in: self.waits_in.and(other.waits_in),
            layout: self.layout,
            discards: self.discards && other.discards,
        }
    }

    pub(crate) fn writes_anything(self) -> bool {
        self.writes.accesses.0 != 0
    }

    /// Whether it is a draw's color or depth target.
    pub(crate) fn is_a_target(self) -> bool {
        matches!(
            self.layout,
            Some(
                VulkanLayout::COLOR_ATTACHMENT_OPTIMAL
                    | VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL
            )
        )
    }
}

/// Every fragment test stage a depth target is read and written in.
pub(crate) const FRAGMENT_TESTS: VulkanStage =
    VulkanStage(VulkanStage::EARLY_FRAGMENT_TESTS.0 | VulkanStage::LATE_FRAGMENT_TESTS.0);

/// What `kind` needs, made by a shader in `shader_stages` where it is a
/// binding. A layout is named where the access is of an image: by its kind, or
/// for a transfer, which may be of either, by `is_an_image`.
pub(crate) fn scope_of(
    kind: GraphAccessKind,
    shader_stages: VulkanStage,
    is_an_image: bool,
) -> AccessScope {
    let only_reads = |stages, accesses, layout| {
        AccessScope::only_reading(StagesAndAccesses::of(stages, accesses), layout)
    };
    let transfer_layout = |layout| is_an_image.then_some(layout);
    // Waits where it reads and writes.
    let read_and_written =
        |stages, read: Option<VulkanAccess>, written: Option<VulkanAccess>, layout| {
            let made = |accesses: Option<VulkanAccess>| {
                accesses.map_or(StagesAndAccesses::NOTHING, |accesses| {
                    StagesAndAccesses::of(stages, accesses)
                })
            };
            AccessScope {
                reads: made(read),
                writes: made(written),
                waits_in: made(read).and(made(written)),
                layout,
                discards: false,
            }
        };
    let storage = |reads: bool, writes: bool, layout| {
        read_and_written(
            shader_stages,
            reads.then_some(VulkanAccess::SHADER_STORAGE_READ),
            writes.then_some(VulkanAccess::SHADER_STORAGE_WRITE),
            layout,
        )
    };
    match kind {
        GraphAccessKind::SampledRead => only_reads(
            shader_stages,
            VulkanAccess::SHADER_SAMPLED_READ,
            Some(VulkanLayout::SHADER_READ_ONLY_OPTIMAL),
        ),
        GraphAccessKind::StorageImage { reads, writes } => {
            storage(reads, writes, Some(VulkanLayout::GENERAL))
        }
        GraphAccessKind::StorageBuffer { reads, writes } => storage(reads, writes, None),
        GraphAccessKind::VertexBuffer => only_reads(
            VulkanStage::VERTEX_INPUT,
            VulkanAccess::VERTEX_ATTRIBUTE_READ,
            None,
        ),
        GraphAccessKind::IndexBuffer => {
            only_reads(VulkanStage::VERTEX_INPUT, VulkanAccess::INDEX_READ, None)
        }
        GraphAccessKind::ColorTarget { load, .. } => AccessScope {
            discards: !load.reads_what_it_held(),
            ..read_and_written(
                VulkanStage::COLOR_ATTACHMENT_OUTPUT,
                load.reads_what_it_held()
                    .then_some(VulkanAccess::COLOR_ATTACHMENT_READ),
                Some(VulkanAccess::COLOR_ATTACHMENT_WRITE),
                Some(VulkanLayout::COLOR_ATTACHMENT_OPTIMAL),
            )
        },
        GraphAccessKind::DepthTarget { load, .. } => AccessScope {
            // The depth test reads the attachment however it starts, so its
            // barrier always makes earlier writes visible to the read.
            waits_in: StagesAndAccesses::of(
                FRAGMENT_TESTS,
                VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ
                    | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
            discards: !load.reads_what_it_held(),
            ..read_and_written(
                FRAGMENT_TESTS,
                load.reads_what_it_held()
                    .then_some(VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ),
                Some(VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE),
                Some(VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
            )
        },
        // In the layout a draw that writes depth finds it in, so the two share
        // a rendering scope. A pass that samples it moves it out of any
        // attachment layout, so the read-only one would save no barrier.
        GraphAccessKind::DepthTargetOnlyTested => only_reads(
            FRAGMENT_TESTS,
            VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ,
            Some(VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
        ),
        // In the layout the dispatch that chose the rates leaves them in.
        GraphAccessKind::ShadingRates => only_reads(
            VulkanStage::SHADING_RATE_ATTACHMENT,
            VulkanAccess::SHADING_RATE_ATTACHMENT_READ,
            Some(VulkanLayout::GENERAL),
        ),
        GraphAccessKind::TransferSource => only_reads(
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::TRANSFER_READ,
            transfer_layout(VulkanLayout::TRANSFER_SRC_OPTIMAL),
        ),
        GraphAccessKind::TransferDestination { discards } => AccessScope {
            discards,
            ..read_and_written(
                VulkanStage::ALL_TRANSFER,
                None,
                Some(VulkanAccess::TRANSFER_WRITE),
                transfer_layout(VulkanLayout::TRANSFER_DST_OPTIMAL),
            )
        },
        GraphAccessKind::AccelerationStructureTraced => only_reads(
            shader_stages,
            VulkanAccess::ACCELERATION_STRUCTURE_READ,
            None,
        ),
        GraphAccessKind::AccelerationStructureBuilt => read_and_written(
            VulkanStage::ACCELERATION_STRUCTURE_BUILD,
            Some(VulkanAccess::ACCELERATION_STRUCTURE_READ),
            Some(VulkanAccess::ACCELERATION_STRUCTURE_WRITE),
            None,
        ),
        GraphAccessKind::AccelerationStructureBuildInput => only_reads(
            VulkanStage::ACCELERATION_STRUCTURE_BUILD,
            VulkanAccess::SHADER_READ,
            None,
        ),
    }
}

/// Where a later reader of an image left in `layout` reads it: what the
/// graph's closing barrier makes the image's writes visible to.
pub(crate) fn where_a_later_reader_reads_an_image_in(layout: VulkanLayout) -> StagesAndAccesses {
    let shaders =
        VulkanStage::VERTEX_SHADER | VulkanStage::FRAGMENT_SHADER | VulkanStage::COMPUTE_SHADER;
    match layout {
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL => {
            StagesAndAccesses::of(shaders, VulkanAccess::SHADER_SAMPLED_READ)
        }
        VulkanLayout::TRANSFER_SRC_OPTIMAL => {
            StagesAndAccesses::of(VulkanStage::ALL_TRANSFER, VulkanAccess::TRANSFER_READ)
        }
        _ => StagesAndAccesses::of(
            shaders | VulkanStage::ALL_TRANSFER,
            VulkanAccess::SHADER_SAMPLED_READ
                | VulkanAccess::SHADER_STORAGE_READ
                | VulkanAccess::TRANSFER_READ,
        ),
    }
}

/// Where a later reader reads a buffer: the vertex input, a shader's storage
/// binding, a transfer or the host. What the graph's closing barrier makes a
/// buffer's writes visible to, so the next graph finds them visible to
/// every command.
pub(crate) fn where_a_later_reader_reads_a_buffer() -> StagesAndAccesses {
    StagesAndAccesses::of(
        VulkanStage::VERTEX_INPUT
            | VulkanStage::VERTEX_SHADER
            | VulkanStage::FRAGMENT_SHADER
            | VulkanStage::COMPUTE_SHADER
            | VulkanStage::ALL_TRANSFER
            | VulkanStage::HOST,
        VulkanAccess::VERTEX_ATTRIBUTE_READ
            | VulkanAccess::INDEX_READ
            | VulkanAccess::SHADER_STORAGE_READ
            | VulkanAccess::TRANSFER_READ
            | VulkanAccess::HOST_READ,
    )
}

/// Where later work reads an acceleration structure: a dispatch or a trace
/// through it, and the next build of it, which writes over it too. Named only
/// where there is one, on a device that traces rays.
pub(crate) fn where_a_later_reader_reads_an_acceleration_structure() -> StagesAndAccesses {
    StagesAndAccesses::of(
        VulkanStage::COMPUTE_SHADER
            | VulkanStage::RAY_TRACING_SHADER
            | VulkanStage::ACCELERATION_STRUCTURE_BUILD,
        VulkanAccess::ACCELERATION_STRUCTURE_READ | VulkanAccess::ACCELERATION_STRUCTURE_WRITE,
    )
}
