// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The render graph of one list's lowered passes: each image and buffer they
//! name, the state it enters the list in, and each pass's accesses of it.

use vulkanalia::vk::Handle as _;

use super::*;

use super::pass_lowering::{LoweredAccess, LoweredPass, LoweredPassNamed};
use super::render_graph_compile::{
    AfterTheGraph, GraphAccess, GraphPassKind, GraphResource, GraphResourceKey, PassOfTheGraph,
    RenderGraphOfOneCompile, RenderGraphRefused, SubresourceState, SubresourcesWritten,
    where_a_later_reader_reads_an_image_in,
};
use crate::core::rhi::BufferUsages;
use crate::vulkan::rhi::{ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// The state each image the lists submitted ahead of a list leave behind is
/// in, with which of its levels and layers anything wrote, by its raw handle.
pub(super) type StatesTheListsBeforeLeave =
    HashMap<GraphResourceKey, (SubresourceState, SubresourcesWritten)>;

/// One list's render graph, with the registrations naming each of its images.
pub(super) struct RenderGraphOfAPassList {
    pub(super) graph: RenderGraphOfOneCompile,
    /// Every registration naming each resource's image, by the resource's
    /// place among the graph's; none for a buffer. The first is the one whose
    /// state the image enters the list in.
    registrations_of_each_image: Vec<Vec<TextureRegistration>>,
}

/// The place among the graph's of each resource the passes named so far, by
/// what it is and, so that the hundreds of textures each of many draws
/// samples are looked up without a hash, by its place in the list's table.
#[derive(Default)]
struct PlacesOfTheResourcesNamed {
    by_key: HashMap<GraphResourceKey, usize>,
    by_place_in_the_list: Vec<Option<usize>>,
}

impl RenderGraphOfAPassList {
    /// The graph of `passes`, each image entering as its registration reads
    /// now. A pass naming a texture with no image is refused by name.
    pub(super) fn of_the_lowered_passes(passes: &[LoweredPassNamed]) -> Result<Self> {
        let mut built = Self {
            graph: RenderGraphOfOneCompile::default(),
            registrations_of_each_image: Vec::new(),
        };
        let mut places = PlacesOfTheResourcesNamed::default();
        let mut touched_by_more_than_copies: Vec<bool> = Vec::new();
        for named in passes {
            let kind = named.pass.kind_to_the_graph();
            let mut accesses = Vec::with_capacity(named.accesses.len());
            for access in &named.accesses {
                let resource = built
                    .place_of_the_resource(&mut places, access)
                    .ok_or_else(|| {
                        named.refusal_in_this_pass(refusal_of_a_texture_with_no_image(
                            &named.pass,
                            access,
                        ))
                    })?;
                touched_by_more_than_copies.resize(built.graph.resources.len(), false);
                touched_by_more_than_copies[resource] |= kind != GraphPassKind::Copy;
                accesses.push(GraphAccess {
                    resource,
                    kind: access.kind,
                    shader_stages: access.shader_stages,
                    levels: access.levels.clone(),
                    layers: access.layers.clone(),
                    leaves_texels_alone: access.leaves_texels_alone,
                    volume_slice: access.volume_slice,
                });
                if access.after_the_list == AfterTheGraph::LeftForLaterReaders {
                    built.graph.resources[resource].after_the_graph = access.after_the_list;
                }
            }
            built.graph.passes.push(PassOfTheGraph {
                #[cfg(test)]
                name: named.name.clone(),
                kind,
                accesses,
            });
        }
        built.read_the_state_each_image_enters_in(&StatesTheListsBeforeLeave::new());
        for (resource, touched_by_more_than_copies) in built
            .graph
            .resources
            .iter_mut()
            .zip(touched_by_more_than_copies)
        {
            if !touched_by_more_than_copies
                && resource.is_an_image()
                && resource.after_the_graph == AfterTheGraph::KeptAsLeft
            {
                resource.after_the_graph = AfterTheGraph::LeftInTheLayoutItEnteredIn;
            }
        }
        Ok(built)
    }

    /// The place among the graph's of the resource `access` names, added
    /// where no access before it named it; `None` for a texture with no
    /// image.
    fn place_of_the_resource(
        &mut self,
        places: &mut PlacesOfTheResourcesNamed,
        access: &LoweredAccess,
    ) -> Option<usize> {
        if let Some(place_in_the_list) = access.place_in_the_list
            && let Some(Some(place)) = places.by_place_in_the_list.get(place_in_the_list)
        {
            return Some(*place);
        }
        let registration = access.resource().texture_registration();
        let key = match registration {
            Some(registration) => key_of_the_image_of(registration)?,
            None => key_of_the_buffer_of(access.resource())?,
        };
        let place = *places.by_key.entry(key).or_insert_with(|| {
            self.graph.resources.push(match registration {
                Some(registration) => an_image_of_the_graph(key, access, registration),
                None => a_buffer_of_the_graph(key, access),
            });
            self.registrations_of_each_image.push(Vec::new());
            self.graph.resources.len() - 1
        });
        if let Some(registration) = registration {
            let registrations = &mut self.registrations_of_each_image[place];
            if !registrations
                .iter()
                .any(|noted| noted.handle == registration.handle)
            {
                registrations.push(registration.clone());
            }
        }
        if let Some(place_in_the_list) = access.place_in_the_list {
            if places.by_place_in_the_list.len() <= place_in_the_list {
                places
                    .by_place_in_the_list
                    .resize(place_in_the_list + 1, None);
            }
            places.by_place_in_the_list[place_in_the_list] = Some(place);
        }
        Some(place)
    }

    /// What `refused` says of the pass of `passes` it refused, naming it and
    /// the surface it names by the graph's places for them.
    pub(super) fn refusal_naming_its_pass_and_surface(
        &self,
        passes: &[LoweredPassNamed],
        refused: RenderGraphRefused,
    ) -> Error {
        let Some(named) = passes.get(refused.pass) else {
            return Error::GpuError(refused.why.said_of("a surface of no pass"));
        };
        let surface_id = self.graph.passes[refused.pass]
            .accesses
            .iter()
            .position(|access| access.resource == refused.why.resource)
            .map_or("a surface the pass does not name", |access| {
                named.accesses[access].surface_id()
            });
        named.refusal_in_this_pass(Error::GpuError(refused.why.said_of(surface_id)))
    }

    /// Set the state each image enters the list in, the one
    /// `states_the_lists_before_leave` holds for it, else as its registration
    /// reads now, answering whether any is another than the graph held.
    pub(super) fn read_the_state_each_image_enters_in(
        &mut self,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> bool {
        let mut any_moved = false;
        for (resource, registrations) in self
            .graph
            .resources
            .iter_mut()
            .zip(&self.registrations_of_each_image)
        {
            let Some(registration) = registrations.first() else {
                continue;
            };
            let (entry, written_before) = states_the_lists_before_leave
                .get(&resource.key)
                .cloned()
                .unwrap_or_else(|| registration.state_the_graph_finds_it_in());
            any_moved |= resource.entry != entry || resource.written_before != written_before;
            resource.entry = entry;
            resource.written_before = written_before;
        }
        any_moved
    }

    /// Each image of the graph, by its place among the graph's resources,
    /// with every registration naming it.
    pub(super) fn images_with_their_registrations(
        &self,
    ) -> impl Iterator<Item = (usize, GraphResourceKey, &[TextureRegistration])> {
        self.graph
            .resources
            .iter()
            .zip(&self.registrations_of_each_image)
            .enumerate()
            .filter(|(_, (_, registrations))| !registrations.is_empty())
            .map(|(place, (resource, registrations))| {
                (place, resource.key, registrations.as_slice())
            })
    }
}

fn key_of_the_image_of(registration: &TextureRegistration) -> Option<GraphResourceKey> {
    let image = registration.texture().vulkan_inner().image()?;
    Some(GraphResourceKey::Image(image.as_raw()))
}

fn key_of_the_buffer_of(resource: &BoundResource) -> Option<GraphResourceKey> {
    let handle = resource.vulkan_buffer()?.as_raw();
    Some(match resource {
        BoundResource::AccelerationStructure(_) => GraphResourceKey::AccelerationStructure(handle),
        _ => GraphResourceKey::Buffer(handle),
    })
}

/// `registration`'s image, which `access` names, as a resource of the graph;
/// its entry is read once every pass is named.
fn an_image_of_the_graph(
    key: GraphResourceKey,
    access: &LoweredAccess,
    registration: &TextureRegistration,
) -> GraphResource {
    let texture = registration.texture();
    let host_texture = texture.vulkan_inner();
    GraphResource {
        key,
        #[cfg(test)]
        name: access.surface_id().to_owned(),
        mip_levels: host_texture.mip_level_count(),
        array_layers: host_texture.array_layer_count(),
        aspect: ImageAspect::of_the_format(texture.format()),
        entry: SubresourceState::never_written(),
        written_before: SubresourcesWritten::default(),
        rests_in: the_layout_a_texture_rests_in_for_its_readers(texture),
        after_the_graph: access.after_the_list,
    }
}

/// The layout a texture rests in for its readers: read only by a shader where
/// it can be sampled, else `GENERAL`, which a storage image is read in. A
/// reader of an export recorded before the list writing it is submitted
/// knows from this the layout it will find it in.
fn the_layout_a_texture_rests_in_for_its_readers(texture: &Texture) -> VulkanLayout {
    if texture.supports_sampled_read() {
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    } else {
        VulkanLayout::GENERAL
    }
}

/// The buffer `access` names as a resource of the graph.
///
/// Nothing keeps what a buffer was last left in, so each enters as the
/// writers it can have leave it. A list, a trace and a write of a geometry
/// buffer all close behind a barrier its later readers read through, and
/// what the host wrote, submitting makes visible. A dispatch or a copy
/// recorded outside a list closes behind none, so the first access of a
/// buffer either can write waits for them, and makes visible what another
/// process wrote. A scene's build and its placing outside a list close behind
/// a barrier too.
fn a_buffer_of_the_graph(key: GraphResourceKey, access: &LoweredAccess) -> GraphResource {
    let written_by_dispatches_or_copies = match access.resource() {
        BoundResource::StorageBuffer(buffer) | BoundResource::GeometryBuffer(buffer) => {
            buffer.usages().contains(BufferUsages::STORAGE)
        }
        BoundResource::PixelBuffer(_) | BoundResource::Texture(_) => true,
        BoundResource::AccelerationStructure(_) => false,
    };
    let is_built_over = matches!(access.resource(), BoundResource::GeometryBuffer(buffer)
        if buffer.usages().contains(BufferUsages::ACCELERATION_STRUCTURE_INPUT));
    let mut reads = key.where_a_later_reader_reads_it();
    if is_built_over {
        reads = reads.and(StagesAndAccesses::of(
            VulkanStage::ACCELERATION_STRUCTURE_BUILD,
            VulkanAccess::SHADER_READ,
        ));
    }
    let entry = if written_by_dispatches_or_copies {
        SubresourceState::written_in(
            VulkanLayout::UNDEFINED,
            StagesAndAccesses::of(
                VulkanStage::VERTEX_SHADER
                    | VulkanStage::FRAGMENT_SHADER
                    | VulkanStage::COMPUTE_SHADER
                    | VulkanStage::ALL_TRANSFER,
                VulkanAccess::SHADER_STORAGE_WRITE | VulkanAccess::TRANSFER_WRITE,
            ),
        )
    } else {
        SubresourceState::visible_to_every_later_command(VulkanLayout::UNDEFINED)
    };
    GraphResource {
        key,
        #[cfg(test)]
        name: access.surface_id().to_owned(),
        mip_levels: 1,
        array_layers: 1,
        aspect: ImageAspect::Color,
        entry: SubresourceState { reads, ..entry },
        written_before: SubresourcesWritten::default(),
        rests_in: VulkanLayout::UNDEFINED,
        after_the_graph: access.after_the_list,
    }
}

/// Why `pass` cannot run with `access`, whose texture has no image.
fn refusal_of_a_texture_with_no_image(pass: &LoweredPass, access: &LoweredAccess) -> Error {
    let surface_id = access.surface_id();
    Error::GpuError(match pass {
        LoweredPass::MipChainFill(_) => {
            format!(
                "surface {surface_id} names a texture with no image, which has no chain to fill"
            )
        }
        LoweredPass::Clear(_) => {
            format!(
                "surface {surface_id} names a texture with no image, which has nothing to clear"
            )
        }
        LoweredPass::Raster(_) | LoweredPass::Compute(_) | LoweredPass::MeshesBuiltAgain(_) => {
            format!(
                "surface {surface_id} names a texture with no image, which a pass can neither bind \
             nor draw into"
            )
        }
        LoweredPass::Copy(_) => {
            format!("surface {surface_id} names a texture with no image, which holds no pixels")
        }
    })
}

impl TextureRegistration {
    /// The state a pass list finds the texture in, with which of its levels
    /// and layers anything wrote, where no list ahead of it in the submission
    /// moved it.
    ///
    /// A macOS texture another process may hold is an IOSurface, which a CPU
    /// lock or a Metal write fills without Vulkan, so its registration can
    /// still name nothing written while it holds pixels. The IOSurface's
    /// memory has no layout of its own, and MoltenVK keeps what it holds
    /// across a barrier from `GENERAL`, so it enters in that.
    fn state_the_graph_finds_it_in(&self) -> (SubresourceState, SubresourcesWritten) {
        let (state, written) = self.state_left_and_subresources_written();
        if state.was_never_written() && !self.holds_nothing_left_in(state) {
            let filled_without_vulkan = SubresourceState {
                reads: where_a_later_reader_reads_an_image_in(VulkanLayout::GENERAL),
                ..SubresourceState::written_outside_every_queue(VulkanLayout::GENERAL)
            };
            return (filled_without_vulkan, SubresourcesWritten::default());
        }
        (state, written)
    }
}
