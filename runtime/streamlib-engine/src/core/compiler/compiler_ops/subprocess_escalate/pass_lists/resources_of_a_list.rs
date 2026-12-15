// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The resources of one pass list, each resolved to the surface id the list's
//! passes name it by: a surface the helper holds as it is, the frame of a node
//! output pool the engine picks for a texture the list exports, and a texture
//! the engine holds for the node's lists under a name.

use std::collections::HashMap;

use super::super::acquisition::{
    PublishedThroughAPool, allocate_a_texture_the_engine_holds_for_the_helper,
    hand_off_node_output_frame, texture_format_and_usage_of_the_wire,
};
use super::super::handle_lifecycle::{
    EscalateHandleRegistry, NodeOutputFramePublished, NodeOutputSlotDescriptor,
    NodeOutputTextureDescriptor, release_surface_share_and_parent_caches_for_handle,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestHistoryView, EscalateRequestNodeOutputPool,
    EscalateRequestPassListResource, EscalateRequestTemporalHistoryView,
    EscalateRequestTextureShape,
};
use crate::core::context::pass_declaration::{
    DeclaredTextureDescriptor, ExportedTexture, HistoryView,
};
use crate::core::context::{
    GpuContextLimitedAccess, HeldForAPassList, HeldForThePassListsAs, OneOffAcquisitionShape,
    SurfaceHeldByTheEngine,
};
use crate::core::error::{Error, Result};

/// The frame the engine picked for one texture a list exports.
pub(super) struct FramePickedForAnExport {
    /// The export's place in the list's resources.
    pub(super) resource: u32,
    pub(super) published: NodeOutputFramePublished,
}

/// Every resource of a list, by the surface id its passes name it by.
pub(super) struct ResourcesOfAList {
    pub(super) surface_ids: Vec<String>,
    /// How the engine holds each surface it holds for the list.
    pub(super) held_by_the_engine: Vec<(String, SurfaceHeldByTheEngine)>,
    pub(super) frames_picked_for_its_exports: Vec<FramePickedForAnExport>,
}

/// What resolving a list's resources came to.
pub(super) enum ResourcesOfAListResolved {
    Resolved(ResourcesOfAList),
    /// A texture the list exports found every slot of its node output pool
    /// held by a consumer, so the frame is dropped, as one past the project's
    /// budget of frames in flight is.
    EveryOutputSlotHeld {
        output_pool_key: String,
    },
}

/// One resource of a list as the list declares it, its texture's descriptor
/// parsed: resolving it allocates what it names.
pub(super) enum ResourceDeclared<'request> {
    SurfaceId(&'request str),
    Export(
        &'request EscalateRequestExportedTexture,
        DeclaredTextureDescriptor,
    ),
    Transient {
        name: &'request str,
        descriptor: DeclaredTextureDescriptor,
    },
    History(
        &'request EscalateRequestTemporalHistoryView,
        DeclaredTextureDescriptor,
    ),
}

/// Where a list first declared a name it holds a texture under, and as what.
struct NameDeclared {
    resource: usize,
    held_as: HeldForThePassListsAs,
    descriptor: DeclaredTextureDescriptor,
}

/// Each resource of `resources` as the list declares it; refused, before
/// anything is allocated or released, for a texture's format or usage the
/// wire does not name, for a format and usage that disagree about depth, for
/// a depth texture exported through a node output pool, and for one name
/// declared as a transient and as a temporal history, or in two shapes,
/// naming both declarations.
pub(super) fn declared_resources_of_a_list(
    resources: &[EscalateRequestPassListResource],
) -> Result<Vec<ResourceDeclared<'_>>> {
    let mut declared_names: HashMap<&str, NameDeclared> = HashMap::new();
    let mut declared = Vec::with_capacity(resources.len());
    for (index, resource) in resources.iter().enumerate() {
        let refused_as =
            |refusal: Error| Error::GpuError(format!("resource {index} of the list: {refusal}"));
        declared.push(match resource {
            EscalateRequestPassListResource::SurfaceId(surface_id) => {
                ResourceDeclared::SurfaceId(surface_id)
            }
            EscalateRequestPassListResource::Export(export) => ResourceDeclared::Export(
                export,
                descriptor_of(export.shape(), PublishedThroughAPool::Published)
                    .map_err(refused_as)?,
            ),
            EscalateRequestPassListResource::Transient(texture) => {
                let descriptor =
                    descriptor_of(texture.shape(), PublishedThroughAPool::NeverPublished)
                        .map_err(refused_as)?;
                refuse_a_name_declared_two_ways(
                    &mut declared_names,
                    &texture.name,
                    NameDeclared {
                        resource: index,
                        held_as: HeldForThePassListsAs::Transient,
                        descriptor,
                    },
                )?;
                ResourceDeclared::Transient {
                    name: &texture.name,
                    descriptor,
                }
            }
            EscalateRequestPassListResource::History(history) => {
                let descriptor =
                    descriptor_of(history.shape(), PublishedThroughAPool::NeverPublished)
                        .map_err(refused_as)?;
                refuse_a_name_declared_two_ways(
                    &mut declared_names,
                    &history.name,
                    NameDeclared {
                        resource: index,
                        held_as: HeldForThePassListsAs::TemporalHistory,
                        descriptor,
                    },
                )?;
                ResourceDeclared::History(history, descriptor)
            }
        });
    }
    Ok(declared)
}

/// Note that the list declares `name` as `declared`; refused, naming both
/// declarations, when an earlier resource of the list declares it as the
/// other kind or in another shape.
fn refuse_a_name_declared_two_ways<'request>(
    declared_names: &mut HashMap<&'request str, NameDeclared>,
    name: &'request str,
    declared: NameDeclared,
) -> Result<()> {
    match declared_names.get(name) {
        None => {
            declared_names.insert(name, declared);
            Ok(())
        }
        Some(earlier)
            if (earlier.held_as, earlier.descriptor) == (declared.held_as, declared.descriptor) =>
        {
            Ok(())
        }
        Some(earlier) => Err(Error::GpuError(format!(
            "resource {} of the list declares `{name}` a {} of {}, and resource {} declares it \
             a {} of {}; a list declares each name it holds a texture under one way",
            earlier.resource,
            earlier.held_as.named(),
            shape_of(earlier.descriptor),
            declared.resource,
            declared.held_as.named(),
            shape_of(declared.descriptor)
        ))),
    }
}

/// Resolve each resource of `resources`: a surface id as it is, an export to
/// the next frame of its node output pool, picked as an `acquire_texture`
/// from that pool picks it, and a transient or a view of a temporal history to
/// the texture the engine holds for the node's lists under its name,
/// allocated, inside the escalate, only the first time the name is named and
/// when its kind or shape changes. Every resource is declared, and refused as
/// [`declared_resources_of_a_list`] refuses it, before any is resolved.
pub(super) fn resolve_the_resources_of_a_list(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    resources: &[EscalateRequestPassListResource],
) -> Result<ResourcesOfAListResolved> {
    let declared = declared_resources_of_a_list(resources)?;
    let mut resolved = ResourcesOfAList {
        surface_ids: Vec::with_capacity(resources.len()),
        held_by_the_engine: Vec::new(),
        frames_picked_for_its_exports: Vec::new(),
    };
    for (index, declared) in declared.into_iter().enumerate() {
        let refused_as =
            |refusal: Error| Error::GpuError(format!("resource {index} of the list: {refusal}"));
        let (surface_id, held) = match declared {
            ResourceDeclared::SurfaceId(surface_id) => (surface_id.to_owned(), None),
            ResourceDeclared::Export(export, descriptor) => {
                let published = match hand_off_node_output_frame(
                    sandbox,
                    registry,
                    EscalateRequestNodeOutputPool {
                        pool_key: export.output_pool_key.clone(),
                        rotation_depth: export.rotation_depth,
                    },
                    &NodeOutputSlotDescriptor::Texture(NodeOutputTextureDescriptor {
                        width: descriptor.width,
                        height: descriptor.height,
                        format: descriptor.format,
                        usage: descriptor.usage,
                    }),
                ) {
                    Ok(published) => published,
                    Err(Error::EverySlotInTheNodeOutputPoolIsInUse { pool_key, .. }) => {
                        return Ok(ResourcesOfAListResolved::EveryOutputSlotHeld {
                            output_pool_key: pool_key,
                        });
                    }
                    Err(refusal) => return Err(refused_as(refusal)),
                };
                let surface_id = published.published_frame_id.clone();
                resolved
                    .frames_picked_for_its_exports
                    .push(FramePickedForAnExport {
                        resource: u32::try_from(index).map_err(|_| {
                            Error::GpuError(
                                "a list names more resources than a u32 counts".to_string(),
                            )
                        })?,
                        published,
                    });
                (
                    surface_id,
                    Some(SurfaceHeldByTheEngine::Exported(ExportedTexture {
                        output_pool_key: export.output_pool_key.clone(),
                        rotation_depth: export.rotation_depth,
                        descriptor,
                    })),
                )
            }
            ResourceDeclared::Transient { name, descriptor } => {
                let held = held_for_the_pass_lists(
                    sandbox,
                    registry,
                    name,
                    HeldForThePassListsAs::Transient,
                    descriptor,
                )
                .map_err(refused_as)?;
                (
                    held.current_handle_id,
                    Some(SurfaceHeldByTheEngine::Transient(descriptor)),
                )
            }
            ResourceDeclared::History(history, descriptor) => {
                let held = held_for_the_pass_lists(
                    sandbox,
                    registry,
                    &history.name,
                    HeldForThePassListsAs::TemporalHistory,
                    descriptor,
                )
                .map_err(refused_as)?;
                let (surface_id, view) = match history.view {
                    EscalateRequestHistoryView::Current => {
                        (held.current_handle_id, HistoryView::Current)
                    }
                    EscalateRequestHistoryView::Previous => (
                        held.previous_handle_id.ok_or_else(|| {
                            refused_as(Error::GpuError(format!(
                                "the temporal history `{}` holds no previous texture",
                                history.name
                            )))
                        })?,
                        HistoryView::Previous,
                    ),
                };
                (
                    surface_id,
                    Some(SurfaceHeldByTheEngine::TemporalHistory {
                        name: history.name.clone(),
                        view,
                        descriptor,
                    }),
                )
            }
        };
        if let Some(held) = held {
            resolved.held_by_the_engine.push((surface_id.clone(), held));
        }
        resolved.surface_ids.push(surface_id);
    }
    Ok(ResourcesOfAListResolved::Resolved(resolved))
}

/// The descriptor of a texture of `shape`, `published` through a node output
/// pool or never; refused for a format or usage the wire does not name, for
/// a format and usage that disagree about depth, and for a published depth
/// texture, which is one pass's own.
fn descriptor_of(
    shape: EscalateRequestTextureShape<'_>,
    published: PublishedThroughAPool,
) -> Result<DeclaredTextureDescriptor> {
    let (format, usage) =
        texture_format_and_usage_of_the_wire(shape.format, shape.usage, published)
            .map_err(Error::GpuError)?;
    Ok(DeclaredTextureDescriptor {
        width: shape.width,
        height: shape.height,
        format,
        usage,
        mip_level_count: 1,
        array_layer_count: 1,
    })
}

/// The one-off acquisition shape a texture of `descriptor` is counted under.
fn shape_of(descriptor: DeclaredTextureDescriptor) -> OneOffAcquisitionShape {
    OneOffAcquisitionShape::Texture {
        width: descriptor.width,
        height: descriptor.height,
        format: descriptor.format,
        usage: descriptor.usage,
    }
}

/// The textures the engine holds for the node's lists under `name`: those it
/// already holds, or, inside the escalate, ones it allocates. Every texture
/// the registry let go of, by a change of its kind or shape or by a refused
/// allocation, gives up its registrations whether the escalate succeeds or
/// fails, a failed device wait after the registry let go of it included.
fn held_for_the_pass_lists(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    name: &str,
    held_as: HeldForThePassListsAs,
    descriptor: DeclaredTextureDescriptor,
) -> Result<HeldForAPassList> {
    let shape = shape_of(descriptor);
    if let Some(held) = registry
        .locked_one_off_acquisitions_held_for_the_helper()
        .already_held_for_its_pass_lists(name, held_as, &shape)
    {
        return Ok(held);
    }
    let mut let_go_of_whatever_the_escalate_answers = Vec::new();
    // The registry's lock is taken inside the escalate, the order every
    // one-off acquisition takes the two in.
    let held = sandbox.escalate(|full| {
        let (held, let_go_of_by_the_registry) = registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .held_for_its_pass_lists(name, held_as, &shape, || {
                allocate_a_texture_the_engine_holds_for_the_helper(
                    full,
                    descriptor.width,
                    descriptor.height,
                    descriptor.format,
                    descriptor.usage,
                )
            });
        let_go_of_whatever_the_escalate_answers = let_go_of_by_the_registry;
        #[cfg(test)]
        registry.refuse_if_this_escalate_holding_textures_for_the_pass_lists_is_to_fail()?;
        held
    });
    for (handle_id, registered_handle) in let_go_of_whatever_the_escalate_answers {
        release_surface_share_and_parent_caches_for_handle(sandbox, &handle_id, &registered_handle);
    }
    held
}
