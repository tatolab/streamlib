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
    },
    DepthTarget {
        load: TargetLoad,
    },
    TransferSource,
    /// Written by a transfer; `discards` where the transfer replaces every
    /// texel of each subresource it names, so what they held is not kept.
    TransferDestination {
        discards: bool,
    },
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
    pub(crate) fn writes_anything(self) -> bool {
        self.writes.accesses.0 != 0
    }
}

/// Every fragment test stage a depth target is read and written in.
pub(crate) const FRAGMENT_TESTS: VulkanStage =
    VulkanStage(VulkanStage::EARLY_FRAGMENT_TESTS.0 | VulkanStage::LATE_FRAGMENT_TESTS.0);

/// What `kind` needs, made by a shader in `shader_stages` where it is a
/// binding; `is_an_image` tells a buffer, which has no layout, from an image.
pub(crate) fn scope_of(
    kind: GraphAccessKind,
    shader_stages: VulkanStage,
    is_an_image: bool,
) -> AccessScope {
    let only_reads = |stages, accesses, layout| AccessScope {
        reads: StagesAndAccesses::of(stages, accesses),
        writes: StagesAndAccesses::NOTHING,
        waits_in: StagesAndAccesses::of(stages, accesses),
        layout,
        discards: false,
    };
    let image_layout = |layout| is_an_image.then_some(layout);
    let read_and_written = |stages,
                            read: Option<VulkanAccess>,
                            written: Option<VulkanAccess>,
                            waits_with: VulkanAccess,
                            layout,
                            discards| {
        let reads = read.map_or(StagesAndAccesses::NOTHING, |accesses| {
            StagesAndAccesses::of(stages, accesses)
        });
        let writes = written.map_or(StagesAndAccesses::NOTHING, |accesses| {
            StagesAndAccesses::of(stages, accesses)
        });
        AccessScope {
            reads,
            writes,
            waits_in: StagesAndAccesses::of(stages, waits_with),
            layout,
            discards,
        }
    };
    match kind {
        GraphAccessKind::SampledRead => only_reads(
            shader_stages,
            VulkanAccess::SHADER_SAMPLED_READ,
            image_layout(VulkanLayout::SHADER_READ_ONLY_OPTIMAL),
        ),
        GraphAccessKind::StorageImage { reads, writes }
        | GraphAccessKind::StorageBuffer { reads, writes } => {
            let read = reads.then_some(VulkanAccess::SHADER_STORAGE_READ);
            let written = writes.then_some(VulkanAccess::SHADER_STORAGE_WRITE);
            let waits_with =
                read.unwrap_or(VulkanAccess::NONE) | written.unwrap_or(VulkanAccess::NONE);
            read_and_written(
                shader_stages,
                read,
                written,
                waits_with,
                image_layout(VulkanLayout::GENERAL),
                false,
            )
        }
        GraphAccessKind::VertexBuffer => only_reads(
            VulkanStage::VERTEX_INPUT,
            VulkanAccess::VERTEX_ATTRIBUTE_READ,
            None,
        ),
        GraphAccessKind::IndexBuffer => {
            only_reads(VulkanStage::VERTEX_INPUT, VulkanAccess::INDEX_READ, None)
        }
        GraphAccessKind::ColorTarget { load } => {
            let read = load
                .reads_what_it_held()
                .then_some(VulkanAccess::COLOR_ATTACHMENT_READ);
            read_and_written(
                VulkanStage::COLOR_ATTACHMENT_OUTPUT,
                read,
                Some(VulkanAccess::COLOR_ATTACHMENT_WRITE),
                read.unwrap_or(VulkanAccess::NONE) | VulkanAccess::COLOR_ATTACHMENT_WRITE,
                image_layout(VulkanLayout::COLOR_ATTACHMENT_OPTIMAL),
                !load.reads_what_it_held(),
            )
        }
        // The depth test reads the attachment however it starts, so its
        // barrier always makes earlier writes visible to the read.
        GraphAccessKind::DepthTarget { load } => read_and_written(
            FRAGMENT_TESTS,
            load.reads_what_it_held()
                .then_some(VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ),
            Some(VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE),
            VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ
                | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE,
            image_layout(VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
            !load.reads_what_it_held(),
        ),
        GraphAccessKind::TransferSource => only_reads(
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::TRANSFER_READ,
            image_layout(VulkanLayout::TRANSFER_SRC_OPTIMAL),
        ),
        GraphAccessKind::TransferDestination { discards } => read_and_written(
            VulkanStage::ALL_TRANSFER,
            None,
            Some(VulkanAccess::TRANSFER_WRITE),
            VulkanAccess::TRANSFER_WRITE,
            image_layout(VulkanLayout::TRANSFER_DST_OPTIMAL),
            discards,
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
