// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a pass is refused for as it is pushed, before anything records it.

use std::collections::HashMap;

use super::{
    AccessUsage, ClearValue, DeclaredResource, DeclaredResourceKind, HistoryView,
    KernelBindingKind, LoadOp, PassDeclaration, PassDeclarationRefused, PassKind, PassNamed,
    ResourceAccess, ResourceTable, StoreOp, SubresourceRange,
};

/// Refuse what `pass`, named `named`, cannot declare over `resources`: each
/// access on its own, then its accesses together.
pub(super) fn refuse_what_the_pass_cannot_declare(
    resources: &ResourceTable,
    named: PassNamed,
    pass: &PassDeclaration,
) -> Result<(), PassDeclarationRefused> {
    for (access_index, access) in pass.accesses.iter().enumerate() {
        let checked = OneAccessUnderCheck {
            resources,
            pass,
            named: &named,
            access_index,
            access,
        };
        checked.refuse_what_the_access_cannot_declare()?;
    }
    refuse_uniform_fills_the_kernel_does_not_declare(&named, pass)?;
    refuse_one_slot_named_twice(&named, pass)?;
    refuse_one_subresource_read_and_written(resources, &named, pass)?;
    refuse_a_transfer_without_one_source_and_one_destination(resources, &named, pass)
}

/// One access of a pass, with what a refusal of it names.
struct OneAccessUnderCheck<'a> {
    resources: &'a ResourceTable,
    pass: &'a PassDeclaration,
    named: &'a PassNamed,
    access_index: usize,
    access: &'a ResourceAccess,
}

impl OneAccessUnderCheck<'_> {
    fn refuse_what_the_access_cannot_declare(&self) -> Result<(), PassDeclarationRefused> {
        let Some(resource) = self.resources.get(self.access.resource) else {
            return Err(PassDeclarationRefused::ResourceOutsideTheTable {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.access.resource,
                table_length: self.resources.len(),
            });
        };
        self.refuse_a_history_view_out_of_place(resource)?;
        self.refuse_a_usage_of_a_resource_of_another_kind(resource)?;
        self.refuse_stages_it_cannot_happen_in()?;
        self.refuse_a_binding_the_kernel_does_not_declare_so()?;
        self.refuse_subresources_the_resource_does_not_hold(resource)?;
        self.refuse_a_target_of_more_than_one_subresource()?;
        self.refuse_load_and_store_ops_out_of_place()
    }

    /// The access's resource as a refusal names it.
    fn resource(&self) -> String {
        resource_named(self.resources, self.access.resource)
    }

    fn refuse_a_history_view_out_of_place(
        &self,
        resource: &DeclaredResource,
    ) -> Result<(), PassDeclarationRefused> {
        match (resource, self.access.history) {
            (DeclaredResource::TemporalHistory(_), None) => {
                Err(PassDeclarationRefused::TemporalHistoryWithNoView {
                    pass: self.named.clone(),
                    access: self.access_index,
                    resource: self.resource(),
                })
            }
            // The clear of a previous view no frame has written is the one
            // write a previous view takes, recorded before any pass reads it.
            (DeclaredResource::TemporalHistory(_), Some(HistoryView::Previous))
                if self.access.usage.writes_or_is_attachment()
                    && !matches!(self.pass.kind, PassKind::Clear(_)) =>
            {
                Err(PassDeclarationRefused::WriteOfThePreviousFramesHistory {
                    pass: self.named.clone(),
                    access: self.access_index,
                    resource: self.resource(),
                })
            }
            (DeclaredResource::TemporalHistory(_), Some(_)) | (_, None) => Ok(()),
            (_, Some(view)) => Err(
                PassDeclarationRefused::HistoryViewOfAResourceWithNoHistory {
                    pass: self.named.clone(),
                    access: self.access_index,
                    resource: self.resource(),
                    view: view.name(),
                    class: resource.class_name(),
                },
            ),
        }
    }

    fn refuse_a_usage_of_a_resource_of_another_kind(
        &self,
        resource: &DeclaredResource,
    ) -> Result<(), PassDeclarationRefused> {
        use DeclaredResourceKind::{
            AccelerationStructure, GeometryBuffer, PixelBuffer, StorageBuffer, Texture,
        };
        let kind = resource.kind();
        let takes_the_usage = match self.access.usage {
            AccessUsage::SampledRead { .. }
            | AccessUsage::StorageImage { .. }
            | AccessUsage::ColorTarget { .. }
            | AccessUsage::DepthTarget
            | AccessUsage::DepthTargetOnlyTested
            | AccessUsage::ShadingRates => kind == Texture,
            // A geometry buffer made for it is bound as one too.
            AccessUsage::StorageBuffer { .. } => matches!(kind, StorageBuffer | GeometryBuffer),
            AccessUsage::VertexBuffer { .. }
            | AccessUsage::IndexBuffer { .. }
            | AccessUsage::AccelerationStructureBuildInput => kind == GeometryBuffer,
            AccessUsage::AccelerationStructureTraced { .. }
            | AccessUsage::AccelerationStructureBuilt => kind == AccelerationStructure,
            AccessUsage::TransferSource | AccessUsage::TransferDestination => {
                matches!(kind, Texture | PixelBuffer)
            }
        };
        if takes_the_usage {
            return Ok(());
        }
        Err(PassDeclarationRefused::UsageOfAResourceOfAnotherKind {
            pass: self.named.clone(),
            access: self.access_index,
            resource: self.resource(),
            usage: self.access.usage,
            kind: match kind {
                Texture => "a texture",
                StorageBuffer => "a storage buffer",
                GeometryBuffer => "a geometry buffer",
                PixelBuffer => "a pixel buffer",
                AccelerationStructure => "an acceleration structure",
            },
        })
    }

    fn refuse_stages_it_cannot_happen_in(&self) -> Result<(), PassDeclarationRefused> {
        let stages = self.access.stages;
        if stages.is_empty() {
            return Err(PassDeclarationRefused::AccessInNoStage {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
            });
        }
        let outside_the_pass_kind = stages.outside(self.pass.kind.stages_it_runs());
        if !outside_the_pass_kind.is_empty() {
            return Err(PassDeclarationRefused::StageOutsideThePassKind {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                stages: outside_the_pass_kind,
                pass_kind: self.pass.kind.name(),
            });
        }
        let outside_the_usage = stages.outside(self.access.usage.stages_it_happens_in());
        if !outside_the_usage.is_empty() {
            return Err(PassDeclarationRefused::StageOutsideTheUsage {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage: self.access.usage,
                stages: outside_the_usage,
            });
        }
        Ok(())
    }

    fn refuse_a_binding_the_kernel_does_not_declare_so(
        &self,
    ) -> Result<(), PassDeclarationRefused> {
        let Some(kernel) = self.pass.kind.kernel() else {
            // A copy or a mip-chain fill runs no shader, so the stage check
            // has already refused any binding it names.
            return Ok(());
        };
        let Some(binding) = self.access.usage.kernel_binding() else {
            return Ok(());
        };
        let Some(declared) = kernel.interface.binding(binding) else {
            return Err(PassDeclarationRefused::BindingTheKernelDoesNotDeclare {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                binding,
                kernel_id: kernel.kernel_id.clone(),
            });
        };
        let kind_matches = match self.access.usage {
            AccessUsage::SampledRead { .. } => matches!(
                declared.kind,
                KernelBindingKind::SampledTexture | KernelBindingKind::SampledImage
            ),
            AccessUsage::StorageImage { .. } => declared.kind == KernelBindingKind::StorageImage,
            AccessUsage::StorageBuffer { .. } => declared.kind == KernelBindingKind::StorageBuffer,
            AccessUsage::AccelerationStructureTraced { .. } => {
                declared.kind == KernelBindingKind::AccelerationStructure
            }
            _ => true,
        };
        if !kind_matches {
            return Err(PassDeclarationRefused::BindingOfAnotherKind {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage: self.access.usage,
                binding: declared.named(),
                declared_kind: declared.kind,
            });
        }
        if let AccessUsage::SampledRead { element, .. } = self.access.usage
            && element >= declared.count
        {
            return Err(PassDeclarationRefused::SampledElementPastTheBinding {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                binding: declared.named(),
                element,
                count: declared.count,
            });
        }
        let outside_the_binding = self.access.stages.outside(declared.stages);
        if !outside_the_binding.is_empty() {
            return Err(PassDeclarationRefused::StageOutsideTheKernelsBinding {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                binding: declared.named(),
                stages: outside_the_binding,
                declared_stages: declared.stages,
            });
        }
        Ok(())
    }

    fn refuse_subresources_the_resource_does_not_hold(
        &self,
        resource: &DeclaredResource,
    ) -> Result<(), PassDeclarationRefused> {
        let subresources = &self.access.subresources;
        if subresources.is_empty() {
            return Err(PassDeclarationRefused::NoSubresource {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                subresources: subresources.to_string(),
            });
        }
        if resource.kind() != DeclaredResourceKind::Texture {
            if *subresources != SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER {
                return Err(PassDeclarationRefused::SubresourceOfABuffer {
                    pass: self.named.clone(),
                    access: self.access_index,
                    resource: self.resource(),
                    subresources: subresources.to_string(),
                });
            }
            return Ok(());
        }
        let (mip_levels, array_layers) = match resource.descriptor() {
            Some(descriptor) => (descriptor.mip_level_count, descriptor.array_layer_count),
            None => (
                MOST_MIP_LEVELS_OF_AN_IMPORTED_TEXTURE,
                MOST_ARRAY_LAYERS_OF_AN_IMPORTED_TEXTURE,
            ),
        };
        if subresources.mip_levels.end > mip_levels || subresources.array_layers.end > array_layers
        {
            return Err(PassDeclarationRefused::SubresourcePastTheTexture {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                subresources: subresources.to_string(),
                mip_levels,
                array_layers,
            });
        }
        Ok(())
    }

    fn refuse_a_target_of_more_than_one_subresource(&self) -> Result<(), PassDeclarationRefused> {
        let subresources = &self.access.subresources;
        let one_subresource =
            subresources.mip_levels.len() == 1 && subresources.array_layers.len() == 1;
        if !self.access.usage.is_attachment() || one_subresource {
            return Ok(());
        }
        Err(PassDeclarationRefused::TargetOfMoreThanOneSubresource {
            pass: self.named.clone(),
            access: self.access_index,
            resource: self.resource(),
            usage: self.access.usage,
            subresources: subresources.to_string(),
        })
    }

    fn refuse_load_and_store_ops_out_of_place(&self) -> Result<(), PassDeclarationRefused> {
        let usage = self.access.usage;
        let gives_an_op = self.access.load.is_some() || self.access.store.is_some();
        if !usage.is_attachment() {
            if !gives_an_op {
                return Ok(());
            }
            if usage.writes() {
                return Err(PassDeclarationRefused::LoadOrStoreOpOfANonTarget {
                    pass: self.named.clone(),
                    access: self.access_index,
                    resource: self.resource(),
                    usage,
                });
            }
            return Err(PassDeclarationRefused::LoadOrStoreOpOfARead {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage,
            });
        }
        let missing = match (self.access.load, self.access.store) {
            (None, _) => Some("load"),
            (_, None) => Some("store"),
            (Some(_), Some(_)) => None,
        };
        if let Some(missing) = missing {
            return Err(PassDeclarationRefused::TargetWithNoLoadOrStoreOp {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage,
                missing,
            });
        }
        if usage == AccessUsage::DepthTargetOnlyTested
            && (self.access.load, self.access.store) != (Some(LoadOp::Load), Some(StoreOp::Store))
        {
            return Err(PassDeclarationRefused::DepthOnlyTestedAndNotKept {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage,
            });
        }
        let given_of_another_target = match (usage, self.access.load) {
            (AccessUsage::ColorTarget { .. }, Some(LoadOp::Clear(ClearValue::Depth(_)))) => {
                Some("depth")
            }
            (AccessUsage::DepthTarget, Some(LoadOp::Clear(ClearValue::Color(_)))) => Some("color"),
            _ => None,
        };
        if let Some(given) = given_of_another_target {
            return Err(PassDeclarationRefused::ClearValueOfAnotherTarget {
                pass: self.named.clone(),
                access: self.access_index,
                resource: self.resource(),
                usage,
                given,
            });
        }
        Ok(())
    }
}

/// The most mip levels an imported texture's access may name: as many as a
/// texture 2^31 pixels across holds.
const MOST_MIP_LEVELS_OF_AN_IMPORTED_TEXTURE: u32 = 32;

/// The most array layers an imported texture's access may name: the fewest
/// a Vulkan device must hold.
const MOST_ARRAY_LAYERS_OF_AN_IMPORTED_TEXTURE: u32 = 2048;

/// `resource` as a refusal names it: its index and the name it was declared
/// under.
pub(super) fn resource_named(resources: &ResourceTable, resource: super::ResourceIndex) -> String {
    match resources.name_of(resource) {
        Some(name) => format!("{resource} ({name:?})"),
        None => resource.to_string(),
    }
}

/// A place in a pass that holds one resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum PassSlot {
    KernelBindingElement { binding: u32, element: u32 },
    VertexBuffer { binding: u32 },
    IndexBuffer,
    ColorTarget { location: u32 },
    DepthTarget,
    ShadingRates,
}

impl PassSlot {
    /// The slot `usage` fills; `None` for a transfer source or destination,
    /// which the transfer checks count, and for what a build of a scene's
    /// meshes names, whose lowering counts it.
    fn filled_by(usage: AccessUsage) -> Option<Self> {
        match usage {
            AccessUsage::SampledRead { binding, element } => {
                Some(Self::KernelBindingElement { binding, element })
            }
            AccessUsage::StorageImage { binding, .. }
            | AccessUsage::StorageBuffer { binding, .. }
            | AccessUsage::AccelerationStructureTraced { binding } => {
                Some(Self::KernelBindingElement {
                    binding,
                    element: 0,
                })
            }
            AccessUsage::ColorTarget { location } => Some(Self::ColorTarget { location }),
            AccessUsage::DepthTarget | AccessUsage::DepthTargetOnlyTested => {
                Some(Self::DepthTarget)
            }
            AccessUsage::ShadingRates => Some(Self::ShadingRates),
            AccessUsage::IndexBuffer { .. } => Some(Self::IndexBuffer),
            AccessUsage::VertexBuffer { binding, .. } => Some(Self::VertexBuffer { binding }),
            AccessUsage::TransferSource
            | AccessUsage::TransferDestination
            | AccessUsage::AccelerationStructureBuilt
            | AccessUsage::AccelerationStructureBuildInput => None,
        }
    }

    /// This slot named for a refusal to say.
    fn name(self) -> String {
        match self {
            Self::KernelBindingElement { binding, element } => {
                format!("element {element} of its kernel's binding {binding}")
            }
            Self::ColorTarget { location } => format!("color target {location}"),
            Self::DepthTarget => "the depth target".to_string(),
            Self::ShadingRates => "the rates it shades at".to_string(),
            Self::IndexBuffer => "the index buffer".to_string(),
            Self::VertexBuffer { binding } => format!("vertex input binding {binding}"),
        }
    }
}

/// Refuse two accesses of `pass` filling one slot: a kernel binding's element
/// given two resources, or two history views of one, or two structures to trace
/// rays through, and any target or geometry input named twice. One resource read through one binding element
/// by two accesses is one read.
fn refuse_one_slot_named_twice(
    named: &PassNamed,
    pass: &PassDeclaration,
) -> Result<(), PassDeclarationRefused> {
    let slots = pass
        .accesses
        .iter()
        .map(|access| PassSlot::filled_by(access.usage));
    // A draw naming hundreds of textures names its slots in order, each past
    // the one before it, each frame it runs.
    let each_is_past_the_one_before = slots
        .clone()
        .flatten()
        .is_sorted_by(|slot, next| slot < next);
    if each_is_past_the_one_before {
        return Ok(());
    }
    let mut filled_by_access = HashMap::with_capacity(pass.accesses.len());
    for (second_index, slot) in slots.enumerate() {
        let Some(slot) = slot else {
            continue;
        };
        if let Some(first_index) = filled_by_access.insert(slot, second_index) {
            return Err(PassDeclarationRefused::OneSlotNamedTwice {
                pass: named.clone(),
                slot: slot.name(),
                first: first_index,
                second: second_index,
            });
        }
    }
    Ok(())
}

/// Refuse two accesses of `pass` to overlapping subresources of one resource
/// and one history view where either writes them, or draws into them as a
/// target: a target is in a layout nothing else reads. Two reads of one
/// subresource, as two bindings of one texture, are one read. Two storage
/// bindings of one subresource are one storage access: each reaches it in the
/// one layout every storage binding takes, and the shader orders its own loads
/// and stores across the bindings as it does across its invocations.
///
/// A read is compared only with the writes before it: a draw reads hundreds of
/// textures and writes a few targets, each frame it runs.
fn refuse_one_subresource_read_and_written(
    resources: &ResourceTable,
    named: &PassNamed,
    pass: &PassDeclaration,
) -> Result<(), PassDeclarationRefused> {
    let refuse_the_overlap = |first_index: usize, second_index: usize| {
        let (first, second) = (&pass.accesses[first_index], &pass.accesses[second_index]);
        let one_subresource = first.resource == second.resource
            && first.history == second.history
            && first.subresources.overlaps(&second.subresources);
        if !one_subresource
            || (first.usage.is_a_storage_binding() && second.usage.is_a_storage_binding())
        {
            return Ok(());
        }
        let pass = named.clone();
        let subresources = overlap_of(&first.subresources, &second.subresources).to_string();
        let resource = resource_named(resources, first.resource);
        let (reading, writing) = match (
            first.usage.writes_or_is_attachment(),
            second.usage.writes_or_is_attachment(),
        ) {
            (true, true) => {
                return Err(PassDeclarationRefused::TwoWritesOfOneSubresource {
                    pass,
                    resource,
                    subresources,
                    first: first_index,
                    second: second_index,
                });
            }
            (true, false) => (second_index, first_index),
            (false, true) => (first_index, second_index),
            (false, false) => return Ok(()),
        };
        Err(PassDeclarationRefused::ReadAndWriteOfOneSubresource {
            pass,
            resource,
            subresources,
            reading,
            writing,
        })
    };
    let mut writes_before = Vec::new();
    for (index, access) in pass.accesses.iter().enumerate() {
        if access.usage.writes_or_is_attachment() {
            (0..index).try_for_each(|before| refuse_the_overlap(before, index))?;
            writes_before.push(index);
        } else {
            writes_before
                .iter()
                .try_for_each(|&before| refuse_the_overlap(before, index))?;
        }
    }
    Ok(())
}

/// The subresources two overlapping ranges both name.
fn overlap_of(first: &SubresourceRange, second: &SubresourceRange) -> SubresourceRange {
    SubresourceRange {
        mip_levels: first.mip_levels.start.max(second.mip_levels.start)
            ..first.mip_levels.end.min(second.mip_levels.end),
        array_layers: first.array_layers.start.max(second.array_layers.start)
            ..first.array_layers.end.min(second.array_layers.end),
    }
}

/// Refuse a copy or a mip-chain fill without exactly one transfer source and
/// one transfer destination, and a mip-chain fill its two cannot fill.
fn refuse_a_transfer_without_one_source_and_one_destination(
    resources: &ResourceTable,
    named: &PassNamed,
    pass: &PassDeclaration,
) -> Result<(), PassDeclarationRefused> {
    if !matches!(pass.kind, PassKind::Copy | PassKind::MipChainFill) {
        return Ok(());
    }
    let with_usage = |usage: AccessUsage| {
        pass.accesses
            .iter()
            .filter(move |access| access.usage == usage)
    };
    let sources: Vec<_> = with_usage(AccessUsage::TransferSource).collect();
    let destinations: Vec<_> = with_usage(AccessUsage::TransferDestination).collect();
    let ([source], [destination]) = (sources.as_slice(), destinations.as_slice()) else {
        return Err(PassDeclarationRefused::NotOneSourceAndOneDestination {
            pass: named.clone(),
            pass_kind: pass.kind.name(),
            sources: sources.len(),
            destinations: destinations.len(),
        });
    };
    if matches!(pass.kind, PassKind::Copy) {
        refuse_a_copy_of_differing_pixels(resources, named, source, destination)?;
    }
    if matches!(pass.kind, PassKind::MipChainFill) {
        refuse_a_mip_chain_fill_its_source_and_destination_cannot_fill(
            resources,
            named,
            source,
            destination,
        )?;
    }
    Ok(())
}

/// Refuse a mip-chain fill unless it fills, in each array layer its source
/// names, the levels from the one after its source's single level, all of one
/// view of one resource.
fn refuse_a_mip_chain_fill_its_source_and_destination_cannot_fill(
    resources: &ResourceTable,
    named: &PassNamed,
    source: &ResourceAccess,
    destination: &ResourceAccess,
) -> Result<(), PassDeclarationRefused> {
    if source.resource != destination.resource || source.history != destination.history {
        return Err(PassDeclarationRefused::MipChainFillAcrossTwoResources {
            pass: named.clone(),
            filled_from: resource_named(resources, source.resource),
            destination: resource_named(resources, destination.resource),
        });
    }
    let resource = resource_named(resources, source.resource);
    let source_levels = &source.subresources.mip_levels;
    if source_levels.len() != 1 {
        return Err(PassDeclarationRefused::MipChainFillFromMoreThanOneLevel {
            pass: named.clone(),
            resource,
            source_levels: format!("{}..{}", source_levels.start, source_levels.end),
        });
    }
    let first_filled = destination.subresources.mip_levels.start;
    if first_filled != source_levels.end {
        return Err(PassDeclarationRefused::MipChainFillNotFromTheLevelBefore {
            pass: named.clone(),
            resource,
            source_level: source_levels.start,
            first_filled,
        });
    }
    let (source_layers, destination_layers) = (
        &source.subresources.array_layers,
        &destination.subresources.array_layers,
    );
    if source_layers != destination_layers {
        return Err(PassDeclarationRefused::MipChainFillOfOtherArrayLayers {
            pass: named.clone(),
            resource,
            source_layers: format!("{}..{}", source_layers.start, source_layers.end),
            destination_layers: format!("{}..{}", destination_layers.start, destination_layers.end),
        });
    }
    Ok(())
}

/// Refuse a raster or compute pass's uniform buffer fill at a binding its
/// kernel declares nothing at, or declares as no uniform buffer, and a
/// binding filled twice.
fn refuse_uniform_fills_the_kernel_does_not_declare(
    named: &PassNamed,
    pass: &PassDeclaration,
) -> Result<(), PassDeclarationRefused> {
    let (kernel, uniform_buffers) = match &pass.kind {
        PassKind::Raster(raster) => (&raster.kernel, &raster.uniform_buffers),
        PassKind::Compute(compute) => (&compute.kernel, &compute.uniform_buffers),
        PassKind::Copy
        | PassKind::MipChainFill
        | PassKind::Clear(_)
        | PassKind::MeshesBuiltAgain(_) => return Ok(()),
    };
    for (index, fill) in uniform_buffers.iter().enumerate() {
        let Some(declared) = kernel.interface.binding(fill.binding) else {
            return Err(
                PassDeclarationRefused::UniformFillOfABindingTheKernelDoesNotDeclare {
                    pass: named.clone(),
                    binding: fill.binding,
                    kernel_id: kernel.kernel_id.clone(),
                },
            );
        };
        if declared.kind != KernelBindingKind::UniformBuffer {
            return Err(PassDeclarationRefused::UniformFillOfABindingOfAnotherKind {
                pass: named.clone(),
                binding: declared.named(),
                kernel_id: kernel.kernel_id.clone(),
                declared_kind: declared.kind,
            });
        }
        if uniform_buffers[..index]
            .iter()
            .any(|earlier| earlier.binding == fill.binding)
        {
            return Err(PassDeclarationRefused::UniformBufferFilledTwice {
                pass: named.clone(),
                binding: declared.named(),
            });
        }
    }
    Ok(())
}

/// Refuse a copy whose two sides the table declares the shape of and whose
/// selected subresources differ in format, in extent at the first level each
/// names, or in how many subresources each names: the copy converts, scales
/// and drops nothing.
///
/// A side the table declares no shape of, an imported resource, is not
/// compared here: its shape arrives with each frame, and the copy is
/// measured against the resource bound to each side when it is lowered, which
/// refuses differing formats or extents then.
fn refuse_a_copy_of_differing_pixels(
    resources: &ResourceTable,
    named: &PassNamed,
    source: &ResourceAccess,
    destination: &ResourceAccess,
) -> Result<(), PassDeclarationRefused> {
    let (Some(source_descriptor), Some(destination_descriptor)) = (
        resources
            .get(source.resource)
            .and_then(DeclaredResource::descriptor),
        resources
            .get(destination.resource)
            .and_then(DeclaredResource::descriptor),
    ) else {
        return Ok(());
    };
    let copied_from = resource_named(resources, source.resource);
    let destination_named = resource_named(resources, destination.resource);
    if source_descriptor.format != destination_descriptor.format {
        return Err(PassDeclarationRefused::CopyIntoAnotherFormat {
            pass: named.clone(),
            copied_from,
            destination: destination_named,
            source_format: source_descriptor.format,
            destination_format: destination_descriptor.format,
        });
    }
    let extent_at = |descriptor: &super::DeclaredTextureDescriptor, mip_level: u32| {
        (
            descriptor.width.checked_shr(mip_level).unwrap_or(0).max(1),
            descriptor.height.checked_shr(mip_level).unwrap_or(0).max(1),
        )
    };
    let (source_width, source_height) =
        extent_at(source_descriptor, source.subresources.mip_levels.start);
    let (destination_width, destination_height) = extent_at(
        destination_descriptor,
        destination.subresources.mip_levels.start,
    );
    if (source_width, source_height) != (destination_width, destination_height) {
        return Err(PassDeclarationRefused::CopyIntoAnotherExtent {
            pass: named.clone(),
            copied_from,
            destination: destination_named,
            source_width,
            source_height,
            destination_width,
            destination_height,
        });
    }
    let subresource_count = |access: &ResourceAccess| {
        access.subresources.mip_levels.len() * access.subresources.array_layers.len()
    };
    let (source_count, destination_count) =
        (subresource_count(source), subresource_count(destination));
    if source_count != destination_count {
        return Err(PassDeclarationRefused::CopyIntoAnotherSubresourceCount {
            pass: named.clone(),
            copied_from,
            destination: destination_named,
            source_count,
            destination_count,
        });
    }
    Ok(())
}
