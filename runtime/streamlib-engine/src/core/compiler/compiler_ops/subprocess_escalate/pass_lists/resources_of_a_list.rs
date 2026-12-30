// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The resources of one pass list, each resolved to the surface id the list's
//! passes name it by: a surface the helper holds as it is, the frame of a node
//! output pool the engine picks for a texture the list exports, and a texture
//! the engine holds for the node's lists under a name.

use super::super::acquisition::{
    PublishedThroughAPool, allocate_a_flat_texture_no_other_process_imports,
    hand_off_node_output_frame, hold_a_transient_texture_of_the_project,
    texture_format_and_usage_of_the_wire,
};
use super::super::handle_lifecycle::{
    EscalateHandleRegistry, NodeOutputFramePublished, NodeOutputSlotDescriptor,
    NodeOutputTextureDescriptor, release_each_handle_let_go_of,
};
use std::collections::HashMap;

use super::frame_program_declared::extent_the_rule_comes_to;
use super::frame_program_resolved::ImportedFrameOfATick;
use super::what_a_copy_holds::WhatACopyHolds;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestExtent, EscalateRequestExtentRule,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView, EscalateRequestImportedKind,
    EscalateRequestImportedPerFrame, EscalateRequestNodeOutputPool,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureShape,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::context::pass_declaration::{
    DeclaredTextureDescriptor, ExportedTexture, HistoryView,
};
use crate::core::context::{
    GpuContextLimitedAccess, HeldForAPassList, HeldForThePassListsAs, OneOffAcquisitionShape,
    ReplacedByOneTick, SurfaceHeldByTheEngine,
};
use crate::core::error::{Error, Result};
use crate::core::rhi::{PixelFormat, TensorStorageBufferLayout, TextureFormat, TextureUsages};

/// The frame the engine picked for one texture a list exports.
pub(super) struct FramePickedForAnExport {
    /// The export's place in the list's resources.
    pub(super) resource: u32,
    pub(super) published: NodeOutputFramePublished,
}

/// Every resource of a list, by the surface its passes name it by.
pub(super) struct ResourcesOfAList {
    pub(super) surfaces: Vec<SurfaceOfAResourceThisTick>,
    /// How the engine holds each surface it holds for the list.
    pub(super) held_by_the_engine: Vec<(String, SurfaceHeldByTheEngine)>,
    pub(super) frames_picked_for_its_exports: Vec<FramePickedForAnExport>,
    /// The place in the list's resources of each previous view of a
    /// temporal history no list has written.
    pub(super) previous_views_never_written: Vec<usize>,
    /// Each frame an import of a texture reads through a copy this tick.
    pub(super) frames_copied_first: Vec<FrameCopiedToBeSampled>,
}

/// A frame no pass can sample, a pixel buffer or a texture created without
/// `TEXTURE_BINDING`, that an import of a texture reads: copied, ahead of the
/// list's passes, into the texture they name in its place.
pub(super) struct FrameCopiedToBeSampled {
    /// The import's place in the list's resources.
    pub(super) resource: u32,
    pub(super) frame_surface_id: String,
    pub(super) texture_surface_id: String,
    /// The number of the message that brought the helper the frame; 0 where
    /// none did.
    pub(super) brought_by_message: u64,
    /// How many times the helper had written a frame a message brought it.
    pub(super) writes_of_brought_frames: u64,
    /// What the texture holds from an earlier tick.
    pub(super) holds: WhatACopyHolds,
}

/// The surface one resource of a list names this tick: a surface id, or
/// none, for an imported slot the tick names no frame for.
pub(super) enum SurfaceOfAResourceThisTick {
    Named(String),
    ImportedNamingNoFrame,
}

impl SurfaceOfAResourceThisTick {
    /// The surface id the resource at `resource` names this tick; refused,
    /// naming the resource, for an imported slot the tick names no frame
    /// for.
    pub(super) fn surface_id(&self, resource: u32) -> Result<&str> {
        match self {
            Self::Named(surface_id) => Ok(surface_id),
            Self::ImportedNamingNoFrame => Err(Error::GpuError(format!(
                "the tick names no frame for the imported resource {resource}"
            ))),
        }
    }
}

/// The place among a list's resources of the first that reads the pixel buffer
/// `surface_id` this tick: one of `frames_copied_first`, or of
/// `surfaces`, as the list's resources name them; `None` where none does.
pub(super) fn place_of_the_pixel_buffer_among(
    surfaces: &[SurfaceOfAResourceThisTick],
    frames_copied_first: &[FrameCopiedToBeSampled],
    surface_id: &str,
) -> Option<u32> {
    if let Some(copied) = frames_copied_first
        .iter()
        .find(|copied| copied.frame_surface_id == surface_id)
    {
        return Some(copied.resource);
    }
    surfaces
        .iter()
        .position(|surface| match surface {
            SurfaceOfAResourceThisTick::Named(named) => named == surface_id,
            SurfaceOfAResourceThisTick::ImportedNamingNoFrame => false,
        })
        .and_then(|place| u32::try_from(place).ok())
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
    /// The engine could not hold the texture of the transient or temporal
    /// history at `resource`, the list's resource by its place, as when the
    /// GPU refused its memory, for `refusal`.
    TextureNotHeld {
        resource: usize,
        refusal: Error,
    },
}

/// One resource of a list as the list declares it, its texture's descriptor
/// parsed in the extent its rule comes to: resolving it allocates what it
/// names.
pub(super) enum ResourceDeclared {
    SurfaceId(String),
    Export(EscalateRequestExportedTexture, DeclaredTextureDescriptor),
    Transient {
        name: String,
        /// The name the engine holds its texture under: its own, or that of
        /// an earlier transient of the program it shares one with.
        held_under: String,
        /// Whether the nodes of the project share its texture, as they may
        /// once every frame draws all of it before anything reads it.
        held_as: HeldForThePassListsAs,
        extent_rule: EscalateRequestExtentRule,
        descriptor: DeclaredTextureDescriptor,
    },
    History(
        EscalateRequestTemporalHistoryView,
        DeclaredTextureDescriptor,
    ),
    /// An imported slot, whose frame each tick names, and what every frame
    /// it reads is checked to be.
    Imported(ResourceKnownAtDeclaration),
}

/// What a resource is known to be as it is declared, which a selector's
/// candidate is checked against and every frame an imported slot reads is
/// checked to be: a texture of a format, created for at least a usage, a
/// pixel buffer of a format, or a tensor storage buffer of a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ResourceKnownAtDeclaration {
    Texture {
        format: TextureFormat,
        usage: TextureUsages,
    },
    PixelBuffer {
        format: PixelFormat,
    },
    StorageBuffer(TensorStorageBufferLayout),
}

/// How the engine holds a texture under a name for a node's lists, as one
/// resource of a list declares it.
#[derive(Clone, Copy, PartialEq)]
struct HeldUnderANameAs {
    held_as: HeldForThePassListsAs,
    extent_rule: EscalateRequestExtentRule,
    descriptor: DeclaredTextureDescriptor,
}

impl ResourceDeclared {
    /// The surface id a surface the helper names is resolved under; `None`
    /// for a texture the engine holds, whose surface each tick resolves.
    pub(super) fn surface_id_the_helper_names(&self) -> Option<&str> {
        match self {
            Self::SurfaceId(surface_id) => Some(surface_id),
            Self::Export(..) | Self::Transient { .. } | Self::History(..) | Self::Imported(_) => {
                None
            }
        }
    }

    /// What this resource is known to be as it is declared; `None` for a
    /// surface the helper names, which only a tick resolves.
    pub(super) fn known_at_declaration(&self) -> Option<ResourceKnownAtDeclaration> {
        match self {
            Self::SurfaceId(_) => None,
            Self::Export(_, descriptor)
            | Self::Transient { descriptor, .. }
            | Self::History(_, descriptor) => Some(ResourceKnownAtDeclaration::Texture {
                format: descriptor.format,
                usage: descriptor.usage,
            }),
            Self::Imported(expected) => Some(expected.clone()),
        }
    }

    /// Whether this resource's texture follows the program's extent.
    pub(super) fn follows_the_extent(&self) -> bool {
        self.extent_rule()
            .is_some_and(|rule| rule.follows_the_extent())
    }

    /// The extent rule of the texture the engine holds for this resource;
    /// `None` for a resource the engine holds none for.
    fn extent_rule(&self) -> Option<EscalateRequestExtentRule> {
        match self {
            Self::Export(export, _) => Some(export.shape.extent_rule),
            Self::Transient { extent_rule, .. } => Some(*extent_rule),
            Self::History(history, _) => Some(history.shape.extent_rule),
            Self::SurfaceId(_) | Self::Imported(_) => None,
        }
    }

    /// The size the texture the engine holds for this resource comes to in a
    /// program of `extent`, where its rule follows the program's; `None`
    /// where it follows none. Refused as [`extent_the_rule_comes_to`]
    /// refuses it.
    pub(super) fn size_at_the_extent(
        &self,
        extent: EscalateRequestExtent,
    ) -> Result<Option<EscalateRequestExtent>> {
        let Some(rule) = self.extent_rule().filter(|rule| rule.follows_the_extent()) else {
            return Ok(None);
        };
        extent_the_rule_comes_to(rule, Some(extent), format_args!("a texture of the program"))
            .map(Some)
    }

    /// Size the texture the engine holds for this resource to `size`; a
    /// resource the engine holds none for is left.
    pub(super) fn resize_to(&mut self, size: EscalateRequestExtent) {
        if let Self::Export(_, descriptor)
        | Self::Transient { descriptor, .. }
        | Self::History(_, descriptor) = self
        {
            descriptor.width = size.width;
            descriptor.height = size.height;
        }
    }

    /// The name of the temporal history this resource is the previous view
    /// of; `None` for any other resource.
    pub(super) fn history_a_previous_view_reads(&self) -> Option<&str> {
        match self {
            Self::History(history, _)
                if matches!(history.view, EscalateRequestHistoryView::Previous { .. }) =>
            {
                Some(&history.name)
            }
            Self::SurfaceId(_)
            | Self::Export(..)
            | Self::Transient { .. }
            | Self::History(..)
            | Self::Imported(_) => None,
        }
    }

    /// The name this resource declares the texture the engine holds for the
    /// node's lists under, which a transient sharing an earlier one's texture
    /// keeps from every other list all the same; `None` for a resource it
    /// holds under no name.
    pub(super) fn name_held_under(&self) -> Option<&str> {
        self.held_under_a_name().map(|(name, _)| name)
    }

    /// The name the engine holds this resource's texture under for the
    /// node's lists, and how it holds it; `None` for a resource the engine
    /// holds under no name.
    fn held_under_a_name(&self) -> Option<(&str, HeldUnderANameAs)> {
        match self {
            Self::Transient {
                name,
                extent_rule,
                descriptor,
                ..
            } => Some((
                name,
                HeldUnderANameAs {
                    held_as: HeldForThePassListsAs::Transient,
                    extent_rule: *extent_rule,
                    descriptor: *descriptor,
                },
            )),
            Self::History(history, descriptor) => Some((
                &history.name,
                HeldUnderANameAs {
                    held_as: HeldForThePassListsAs::TemporalHistory,
                    extent_rule: history.shape.extent_rule,
                    descriptor: *descriptor,
                },
            )),
            Self::SurfaceId(_) | Self::Export(..) | Self::Imported(_) => None,
        }
    }
}

/// `refusal` of the resource `index` of a list, prefixed by it.
fn refused_as_the_resource(index: usize, refusal: Error) -> Error {
    match refusal {
        Error::GpuError(message) => {
            Error::GpuError(format!("resource {index} of the list: {message}"))
        }
        other => Error::GpuError(format!("resource {index} of the list: {other}")),
    }
}

/// The descriptor of the texture `subject` declares in `shape`, in the
/// extent its rule comes to in a program of `extent`, `published` through a
/// node output pool or never; refused as [`extent_the_rule_comes_to`] and
/// [`descriptor_of`] refuse it.
fn descriptor_declared(
    shape: &EscalateRequestTextureShapeDeclared,
    extent: Option<EscalateRequestExtent>,
    subject: std::fmt::Arguments<'_>,
    published: PublishedThroughAPool,
) -> Result<DeclaredTextureDescriptor> {
    let in_the_extent = extent_the_rule_comes_to(shape.extent_rule, extent, subject)?;
    descriptor_of(shape.shape_in(in_the_extent), published)
}

/// Each resource of `resources` as the list declares it, each texture the
/// engine holds in the extent its rule comes to in a program of `extent`;
/// refused, before anything is allocated or released, for an extent rule
/// following an extent the declaration does not carry or shifting it past
/// 31 bits, for a texture's format or usage the wire does not name, for a
/// format and usage that disagree about depth, for a depth texture exported
/// through a node output pool, and for one name declared as a transient and
/// as a temporal history, in two shapes or by two extent rules, naming both
/// declarations.
pub(super) fn declared_resources_of_a_list(
    resources: Vec<EscalateRequestFrameProgramResource>,
    extent: Option<EscalateRequestExtent>,
) -> Result<Vec<ResourceDeclared>> {
    let mut declared: Vec<ResourceDeclared> = Vec::with_capacity(resources.len());
    // The place of the first resource declaring each name the engine holds a
    // texture under, which every later one declaring it is checked against.
    let mut first_declaring: HashMap<String, (usize, HeldUnderANameAs)> = HashMap::new();
    for (index, resource) in resources.into_iter().enumerate() {
        let resource_declared = match resource {
            EscalateRequestFrameProgramResource::SurfaceId(surface_id) => {
                Ok(ResourceDeclared::SurfaceId(surface_id))
            }
            EscalateRequestFrameProgramResource::Export(export) => descriptor_declared(
                &export.shape,
                extent,
                format_args!("the export through `{}`", export.output_pool_key),
                PublishedThroughAPool::Published,
            )
            .map(|descriptor| ResourceDeclared::Export(export, descriptor)),
            EscalateRequestFrameProgramResource::Transient(texture) => descriptor_declared(
                &texture.shape,
                extent,
                format_args!("the transient `{}`", texture.name),
                PublishedThroughAPool::NeverPublished,
            )
            .map(|descriptor| ResourceDeclared::Transient {
                held_under: texture.name.clone(),
                held_as: HeldForThePassListsAs::Transient,
                name: texture.name,
                extent_rule: texture.shape.extent_rule,
                descriptor,
            }),
            EscalateRequestFrameProgramResource::History(history) => descriptor_declared(
                &history.shape,
                extent,
                format_args!("the temporal history `{}`", history.name),
                PublishedThroughAPool::NeverPublished,
            )
            .map(|descriptor| ResourceDeclared::History(history, descriptor)),
            EscalateRequestFrameProgramResource::Imported(imported) => {
                imported_frame_expected_of(&imported).map(ResourceDeclared::Imported)
            }
        }
        .map_err(|refusal| refused_as_the_resource(index, refusal))?;
        if let Some((name, held)) = resource_declared.held_under_a_name() {
            match first_declaring.get(name) {
                Some(&(earlier_index, earlier_held)) => refuse_a_name_declared_two_ways(
                    (earlier_index, earlier_held),
                    (index, held),
                    name,
                )?,
                None => {
                    first_declaring.insert(name.to_owned(), (index, held));
                }
            }
        }
        declared.push(resource_declared);
    }
    Ok(declared)
}

/// What every frame `imported` reads is checked to be; refused for a usage
/// named by any kind but a texture, a shape named by any kind but a storage
/// buffer, a format, usage or shape the wire does not name, and a format and
/// usage that disagree about depth.
fn imported_frame_expected_of(
    imported: &EscalateRequestImportedPerFrame,
) -> Result<ResourceKnownAtDeclaration> {
    let kind_named = match imported.kind {
        EscalateRequestImportedKind::Texture => "texture",
        EscalateRequestImportedKind::PixelBuffer => "pixel buffer",
        EscalateRequestImportedKind::StorageBuffer => "storage buffer",
    };
    if imported.kind != EscalateRequestImportedKind::Texture && !imported.usage.is_empty() {
        return Err(Error::GpuError(format!(
            "an imported {kind_named} names the usage {:?}; only a texture names one",
            imported.usage
        )));
    }
    if imported.kind != EscalateRequestImportedKind::StorageBuffer && !imported.shape.is_empty() {
        return Err(Error::GpuError(format!(
            "an imported {kind_named} names the shape {:?}; only a storage buffer names one",
            imported.shape
        )));
    }
    match imported.kind {
        EscalateRequestImportedKind::Texture => {
            let (format, usage) = texture_format_and_usage_of_the_wire(
                &imported.format,
                &imported.usage,
                PublishedThroughAPool::NeverPublished,
            )
            .map_err(Error::GpuError)?;
            Ok(ResourceKnownAtDeclaration::Texture { format, usage })
        }
        EscalateRequestImportedKind::PixelBuffer => {
            let format = PixelFormat::parse_wire_name(&imported.format).map_err(|refusal| {
                Error::GpuError(format!("an imported pixel buffer's format: {refusal}"))
            })?;
            Ok(ResourceKnownAtDeclaration::PixelBuffer { format })
        }
        EscalateRequestImportedKind::StorageBuffer => {
            TensorStorageBufferLayout::from_wire(imported.shape.clone(), &imported.format)
                .map(ResourceKnownAtDeclaration::StorageBuffer)
                .map_err(|refusal| {
                    Error::GpuError(format!("an imported storage buffer's layout: {refusal}"))
                })
        }
    }
}

/// How a refusal names the extent rule `rule`.
fn extent_rule_named(rule: EscalateRequestExtentRule) -> String {
    match rule {
        EscalateRequestExtentRule::Fixed(_) => "at a fixed extent".to_string(),
        EscalateRequestExtentRule::OfTheExtent(shifted) => format!(
            "following the program's extent shifted right by {}",
            shifted.shift
        ),
    }
}

/// Refuse the resource `index` of a list, which declares `name` held as
/// `held`, naming both declarations, where the resource `earlier_index`, the
/// first to declare the name, declares it held as `earlier_held`: as the
/// other kind, in another shape or by another extent rule.
fn refuse_a_name_declared_two_ways(
    (earlier_index, earlier_held): (usize, HeldUnderANameAs),
    (index, held): (usize, HeldUnderANameAs),
    name: &str,
) -> Result<()> {
    if earlier_held == held {
        return Ok(());
    }
    Err(Error::GpuError(format!(
        "resource {earlier_index} of the list declares `{name}` a {} of {} {}, and resource \
         {index} declares it a {} of {} {}; a list declares each name it holds a texture under \
         one way",
        earlier_held.held_as.named(),
        shape_of(earlier_held.descriptor),
        extent_rule_named(earlier_held.extent_rule),
        held.held_as.named(),
        shape_of(held.descriptor),
        extent_rule_named(held.extent_rule),
    )))
}

/// Resolve each resource of `declared`, as [`declared_resources_of_a_list`]
/// declared it, for one tick: a surface id as it is, an imported slot to the
/// frame the tick names for it, to the texture its copy is held in where it is
/// sampled from one, or to none where it names none, an export to
/// the next frame of its node output pool, picked as an `acquire_texture`
/// from that pool picks it, and a transient or a view of a temporal history
/// to the texture the engine holds for the node's lists under its name,
/// allocated, inside the escalate, only the first time the name is named and
/// when its kind or shape changes, what it held before kept in
/// `replaced_by_the_tick`. A texture the engine cannot hold answers
/// [`ResourcesOfAListResolved::TextureNotHeld`], what the resolution held
/// before it left for the tick's settlement to undo.
pub(super) fn resolve_the_resources_of_a_list(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    declared: &[ResourceDeclared],
    imported_frames: &[ImportedFrameOfATick],
    replaced_by_the_tick: &mut ReplacedByOneTick,
) -> Result<ResourcesOfAListResolved> {
    let mut resolved = ResourcesOfAList {
        surfaces: Vec::with_capacity(declared.len()),
        held_by_the_engine: Vec::new(),
        frames_picked_for_its_exports: Vec::new(),
        previous_views_never_written: Vec::new(),
        frames_copied_first: Vec::new(),
    };
    for (index, declared) in declared.iter().enumerate() {
        let refused_as = |refusal: Error| refused_as_the_resource(index, refusal);
        let (surface_id, held) = match declared {
            ResourceDeclared::SurfaceId(surface_id) => (surface_id.clone(), None),
            ResourceDeclared::Imported(_) => {
                let Some(imported) = imported_frames
                    .iter()
                    .find(|imported| imported.resource as usize == index)
                else {
                    resolved
                        .surfaces
                        .push(SurfaceOfAResourceThisTick::ImportedNamingNoFrame);
                    continue;
                };
                match &imported.sampled_from_a_copy {
                    None => (imported.surface_id.clone(), None),
                    Some(copy) => {
                        let held = match held_for_the_pass_lists(
                            sandbox,
                            registry,
                            index,
                            &copy.held_under,
                            HeldForThePassListsAs::Transient,
                            copy.descriptor,
                            replaced_by_the_tick,
                        ) {
                            Ok(held) => held,
                            Err(not_held) => return Ok(not_held),
                        };
                        resolved.frames_copied_first.push(FrameCopiedToBeSampled {
                            resource: imported.resource,
                            frame_surface_id: imported.surface_id.clone(),
                            texture_surface_id: held.current_handle_id.clone(),
                            brought_by_message: copy.brought_by_message,
                            writes_of_brought_frames: copy.writes_of_brought_frames,
                            holds: copy.holds.clone(),
                        });
                        (
                            held.current_handle_id,
                            Some(SurfaceHeldByTheEngine::Transient(copy.descriptor)),
                        )
                    }
                }
            }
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
                        descriptor: *descriptor,
                    })),
                )
            }
            ResourceDeclared::Transient {
                held_under,
                held_as,
                descriptor,
                ..
            } => {
                let held = match held_for_the_pass_lists(
                    sandbox,
                    registry,
                    index,
                    held_under,
                    *held_as,
                    *descriptor,
                    replaced_by_the_tick,
                ) {
                    Ok(held) => held,
                    Err(not_held) => return Ok(not_held),
                };
                (
                    held.current_handle_id,
                    Some(SurfaceHeldByTheEngine::Transient(*descriptor)),
                )
            }
            ResourceDeclared::History(history, descriptor) => {
                let held = match held_for_the_pass_lists(
                    sandbox,
                    registry,
                    index,
                    &history.name,
                    HeldForThePassListsAs::TemporalHistory,
                    *descriptor,
                    replaced_by_the_tick,
                ) {
                    Ok(held) => held,
                    Err(not_held) => return Ok(not_held),
                };
                let (surface_id, view) = match &history.view {
                    EscalateRequestHistoryView::Current => {
                        (held.current_handle_id, HistoryView::Current)
                    }
                    EscalateRequestHistoryView::Previous { .. } => {
                        if !held.previous_view_written {
                            tracing::debug!(
                                history = history.name,
                                "a list reads the previous view of a temporal history no list \
                                 has written"
                            );
                            resolved.previous_views_never_written.push(index);
                        }
                        (
                            held.previous_handle_id.ok_or_else(|| {
                                refused_as(Error::GpuError(format!(
                                    "the temporal history `{}` holds no previous texture",
                                    history.name
                                )))
                            })?,
                            HistoryView::Previous,
                        )
                    }
                };
                (
                    surface_id,
                    Some(SurfaceHeldByTheEngine::TemporalHistory {
                        name: history.name.clone(),
                        view,
                        descriptor: *descriptor,
                    }),
                )
            }
        };
        if let Some(held) = held {
            resolved.held_by_the_engine.push((surface_id.clone(), held));
        }
        resolved
            .surfaces
            .push(SurfaceOfAResourceThisTick::Named(surface_id));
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
    OneOffAcquisitionShape::TextureHeldForThePassLists {
        width: descriptor.width,
        height: descriptor.height,
        format: descriptor.format,
        usage: descriptor.usage,
    }
}

/// The textures the engine holds for the node's lists under `name`, the
/// list's resource at `index`: those it already holds at `descriptor`'s
/// shape, or, inside the escalate, ones it allocates, what it held before
/// kept in `replaced_by_the_tick`. Every texture the registry let go of, by a
/// change of its kind in its shape, a kept texture giving way or a refused
/// allocation, gives up its registrations whether the escalate succeeds or
/// fails, a failed device wait after the registry let go of it included.
/// Refused as [`ResourcesOfAListResolved::TextureNotHeld`].
fn held_for_the_pass_lists(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    index: usize,
    name: &str,
    held_as: HeldForThePassListsAs,
    descriptor: DeclaredTextureDescriptor,
    replaced_by_the_tick: &mut ReplacedByOneTick,
) -> std::result::Result<HeldForAPassList, ResourcesOfAListResolved> {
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
        let mut held_for_the_helper = registry.locked_one_off_acquisitions_held_for_the_helper();
        let held_of_the_shape = held_for_the_helper.handle_ids_held_of_shape(&shape);
        let (held, let_go_of_by_the_registry) = held_for_the_helper.held_for_its_pass_lists(
            name,
            held_as,
            &shape,
            replaced_by_the_tick,
            || {
                let DeclaredTextureDescriptor {
                    width,
                    height,
                    format,
                    usage,
                    ..
                } = descriptor;
                match held_as {
                    HeldForThePassListsAs::TransientOfTheProject => {
                        hold_a_transient_texture_of_the_project(
                            full,
                            &held_of_the_shape,
                            width,
                            height,
                            format,
                            usage,
                        )
                    }
                    HeldForThePassListsAs::Transient | HeldForThePassListsAs::TemporalHistory => {
                        allocate_a_flat_texture_no_other_process_imports(
                            full, width, height, format, usage,
                        )
                    }
                }
            },
        );
        drop(held_for_the_helper);
        let_go_of_whatever_the_escalate_answers = let_go_of_by_the_registry;
        #[cfg(test)]
        {
            if let Ok(held) = &held {
                super::tick_test_hooks::note_the_handle_id_held_for_the_lists(
                    &held.current_handle_id,
                );
            }
            registry.refuse_if_this_escalate_holding_textures_for_the_pass_lists_is_to_fail()?;
        }
        held
    });
    release_each_handle_let_go_of(sandbox, let_go_of_whatever_the_escalate_answers);
    held.map_err(|refusal| ResourcesOfAListResolved::TextureNotHeld {
        resource: index,
        refusal: refused_as_the_resource(index, refusal),
    })
}
