// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a pass was refused as it was pushed onto its list.

use super::{AccessUsage, KernelBindingKind, PassIndex, PassStages, ResourceIndex};

/// A pass by its place in its list and its name, as a refusal says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PassNamed {
    pub(crate) index: PassIndex,
    pub(crate) name: String,
}

impl PassNamed {
    pub(crate) fn new(index: PassIndex, name: &str) -> Self {
        Self {
            index,
            name: name.to_owned(),
        }
    }
}

impl std::fmt::Display for PassNamed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "pass {} ({:?})", self.index.value(), self.name)
    }
}

/// What a pass declares that cannot run, refused before anything records it.
/// `access` is the access's place among the pass's accesses, and `resource`
/// names the resource as the table names it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PassDeclarationRefused {
    #[error(
        "{pass}, access {access}, names {resource}, and the list's table holds {table_length} \
         resources"
    )]
    ResourceOutsideTheTable {
        pass: PassNamed,
        access: usize,
        resource: ResourceIndex,
        table_length: usize,
    },

    #[error(
        "{pass} names {slot} in access {first} and again in access {second}; each slot of a pass \
         holds one resource"
    )]
    OneSlotNamedTwice {
        pass: PassNamed,
        slot: String,
        first: usize,
        second: usize,
    },

    #[error(
        "{pass} reads and writes {subresources} of {resource} at once, in access {reading} and \
         access {writing}; a pass reading what it writes reads pixels it is overwriting, so \
         read it in a pass of its own"
    )]
    ReadAndWriteOfOneSubresource {
        pass: PassNamed,
        resource: String,
        subresources: String,
        reading: usize,
        writing: usize,
    },

    #[error(
        "{pass} writes {subresources} of {resource} twice, in access {first} and access {second}; \
         each write takes its own subresource"
    )]
    TwoWritesOfOneSubresource {
        pass: PassNamed,
        resource: String,
        subresources: String,
        first: usize,
        second: usize,
    },

    #[error("{pass}, access {access}, names {resource} in no stage; name the stages it happens in")]
    AccessInNoStage {
        pass: PassNamed,
        access: usize,
        resource: String,
    },

    #[error(
        "{pass}, access {access}, names {resource} in the {stages} stage, which {pass_kind} never \
         runs"
    )]
    StageOutsideThePassKind {
        pass: PassNamed,
        access: usize,
        resource: String,
        stages: PassStages,
        pass_kind: &'static str,
    },

    #[error(
        "{pass}, access {access}, names {usage} of {resource} in the {stages} stage, which it \
         never happens in"
    )]
    StageOutsideTheUsage {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        stages: PassStages,
    },

    #[error(
        "{pass}, access {access}, names {resource} at {binding} in the {stages} stage, and the \
         kernel's shaders read that binding only in the {declared_stages} stage"
    )]
    StageOutsideTheKernelsBinding {
        pass: PassNamed,
        access: usize,
        resource: String,
        binding: String,
        stages: PassStages,
        declared_stages: PassStages,
    },

    #[error(
        "{pass}, access {access}, names {resource} at binding {binding}, which its kernel \
         {kernel_id:?} does not declare"
    )]
    BindingTheKernelDoesNotDeclare {
        pass: PassNamed,
        access: usize,
        resource: String,
        binding: u32,
        kernel_id: String,
    },

    #[error(
        "{pass}, access {access}, names {resource} as {usage}, and its kernel declares {binding} \
         as {declared_kind}"
    )]
    BindingOfAnotherKind {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        binding: String,
        declared_kind: KernelBindingKind,
    },

    #[error(
        "{pass}, access {access}, names the {view} view of {resource}, which is {class}; only a \
         temporal history resource has a current and a previous view"
    )]
    HistoryViewOfAResourceWithNoHistory {
        pass: PassNamed,
        access: usize,
        resource: String,
        view: &'static str,
        class: &'static str,
    },

    #[error(
        "{pass}, access {access}, names temporal history {resource} without saying which view; \
         name its current or its previous view"
    )]
    TemporalHistoryWithNoView {
        pass: PassNamed,
        access: usize,
        resource: String,
    },

    #[error(
        "{pass}, access {access}, writes the previous view of temporal history {resource}, which \
         holds the frame before's and is only read; write its current view"
    )]
    WriteOfThePreviousFramesHistory {
        pass: PassNamed,
        access: usize,
        resource: String,
    },

    #[error("{pass}, access {access}, names {usage} of {resource}, which is {kind}")]
    UsageOfAResourceOfAnotherKind {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        kind: &'static str,
    },

    #[error("{pass}, access {access}, names no subresource of {resource}: {subresources}")]
    NoSubresource {
        pass: PassNamed,
        access: usize,
        resource: String,
        subresources: String,
    },

    #[error(
        "{pass}, access {access}, names {subresources} of {resource}, which holds {mip_levels} mip \
         levels of {array_layers} array layers"
    )]
    SubresourcePastTheTexture {
        pass: PassNamed,
        access: usize,
        resource: String,
        subresources: String,
        mip_levels: u32,
        array_layers: u32,
    },

    #[error(
        "{pass}, access {access}, names {subresources} of {resource}, which is a buffer: a buffer \
         is one subresource, mip level 0 of array layer 0"
    )]
    SubresourceOfABuffer {
        pass: PassNamed,
        access: usize,
        resource: String,
        subresources: String,
    },

    #[error(
        "{pass}, access {access}, names {subresources} of {resource} as {usage}; a target is one \
         mip level of one array layer"
    )]
    TargetOfMoreThanOneSubresource {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        subresources: String,
    },

    #[error(
        "{pass}, access {access}, gives a load or a store op to {usage} of {resource}, which it \
         only reads; a load or a store op says what a target holds"
    )]
    LoadOrStoreOpOfARead {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
    },

    #[error(
        "{pass}, access {access}, gives a load or a store op to {usage} of {resource}, which is no \
         target of a raster pass"
    )]
    LoadOrStoreOpOfANonTarget {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
    },

    #[error(
        "{pass}, access {access}, names {usage} of {resource} with no {missing} op; a target \
         says what it holds when the pass starts and what it keeps once it ends"
    )]
    TargetWithNoLoadOrStoreOp {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        missing: &'static str,
    },

    #[error(
        "{pass}, access {access}, names {usage} of {resource}, and does not keep what it holds; a \
         depth target that is only tested is loaded and stored"
    )]
    DepthOnlyTestedAndNotKept {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
    },

    #[error(
        "{pass}, access {access}, clears {usage} of {resource} to a {given} value; a color target \
         clears to a color and a depth target to a depth"
    )]
    ClearValueOfAnotherTarget {
        pass: PassNamed,
        access: usize,
        resource: String,
        usage: AccessUsage,
        given: &'static str,
    },

    #[error(
        "{pass} is {pass_kind} with {sources} transfer sources and {destinations} transfer \
         destinations; it takes exactly one of each"
    )]
    NotOneSourceAndOneDestination {
        pass: PassNamed,
        pass_kind: &'static str,
        sources: usize,
        destinations: usize,
    },

    #[error(
        "{pass} fills the mip chain of {destination} from {filled_from}; a mip chain is filled from \
         a level of its own texture"
    )]
    MipChainFillAcrossTwoResources {
        pass: PassNamed,
        filled_from: String,
        destination: String,
    },

    #[error(
        "{pass} fills the mip chain of {resource} from mip levels {source_levels}; a mip chain is \
         filled from one level"
    )]
    MipChainFillFromMoreThanOneLevel {
        pass: PassNamed,
        resource: String,
        source_levels: String,
    },

    #[error(
        "{pass} fills the mip chain of {resource} from mip level {source_level}, starting at mip \
         level {first_filled}; the first level filled is the one after the level it is filled \
         from"
    )]
    MipChainFillNotFromTheLevelBefore {
        pass: PassNamed,
        resource: String,
        source_level: u32,
        first_filled: u32,
    },

    #[error(
        "{pass} fills array layers {destination_layers} of {resource} from array layers \
         {source_layers}; each layer's chain is filled from a level of that layer"
    )]
    MipChainFillOfOtherArrayLayers {
        pass: PassNamed,
        resource: String,
        source_layers: String,
        destination_layers: String,
    },

    #[error(
        "{pass} fills binding {binding} with uniform bytes, and its kernel {kernel_id:?} declares \
         no binding there"
    )]
    UniformFillOfABindingTheKernelDoesNotDeclare {
        pass: PassNamed,
        binding: u32,
        kernel_id: String,
    },

    #[error(
        "{pass} fills {binding} with uniform bytes, and its kernel {kernel_id:?} declares it as \
         {declared_kind}; only a uniform buffer is filled from a pass's own bytes"
    )]
    UniformFillOfABindingOfAnotherKind {
        pass: PassNamed,
        binding: String,
        kernel_id: String,
        declared_kind: KernelBindingKind,
    },

    #[error("{pass} fills the uniform buffer at {binding} twice; a pass fills each once")]
    UniformBufferFilledTwice { pass: PassNamed, binding: String },

    #[error(
        "{pass}, access {access}, reads element {element} of {binding} as {resource}, and the \
         binding holds {count}"
    )]
    SampledElementPastTheBinding {
        pass: PassNamed,
        access: usize,
        resource: String,
        binding: String,
        element: u32,
        count: u32,
    },

    #[error(
        "{pass} copies {copied_from} of format {source_format:?} into {destination} of format \
         {destination_format:?}; a copy converts no format"
    )]
    CopyIntoAnotherFormat {
        pass: PassNamed,
        copied_from: String,
        destination: String,
        source_format: crate::core::rhi::TextureFormat,
        destination_format: crate::core::rhi::TextureFormat,
    },

    #[error(
        "{pass} copies {copied_from} at {source_width}x{source_height} into {destination} at \
         {destination_width}x{destination_height}; a copy scales nothing"
    )]
    CopyIntoAnotherExtent {
        pass: PassNamed,
        copied_from: String,
        destination: String,
        source_width: u32,
        source_height: u32,
        destination_width: u32,
        destination_height: u32,
    },

    #[error(
        "{pass} copies {source_count} subresources of {copied_from} into {destination_count} of \
         {destination}; a copy writes one subresource for each it reads"
    )]
    CopyIntoAnotherSubresourceCount {
        pass: PassNamed,
        copied_from: String,
        destination: String,
        source_count: usize,
        destination_count: usize,
    },
}
