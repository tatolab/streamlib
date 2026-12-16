// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one-off acquisitions one node holds, counted per shape and refused by
//! name once the node holds as many of a shape as one node may.

#[cfg(test)]
mod tests;

/// One-off shapes the counting tests acquire under.
#[cfg(test)]
pub(crate) mod one_off_acquisition_shapes_for_tests {
    use super::OneOffAcquisitionShape;
    use crate::core::rhi::{PixelFormat, TextureFormat, TextureUsages};

    /// A sampled 1280x720 `Rgba8Unorm` texture.
    pub(crate) fn a_1280x720_rgba8_unorm_texture() -> OneOffAcquisitionShape {
        OneOffAcquisitionShape::Texture {
            width: 1280,
            height: 720,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING,
        }
    }

    /// A sampled 1280x720 `Rgba8Unorm` texture a frame program copies into.
    pub(crate) fn a_1280x720_rgba8_unorm_texture_a_frame_program_copies_into()
    -> OneOffAcquisitionShape {
        OneOffAcquisitionShape::TextureAFrameProgramCopiesInto {
            width: 1280,
            height: 720,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING,
        }
    }

    /// A 640x480 `Bgra32` pixel buffer.
    pub(crate) fn a_640x480_bgra32_pixel_buffer() -> OneOffAcquisitionShape {
        OneOffAcquisitionShape::PixelBuffer {
            width: 640,
            height: 480,
            format: PixelFormat::Bgra32,
        }
    }
}

use std::collections::HashMap;

use crate::core::context::texture_pools_and_rings::node_output_surface_pool::NODE_OUTPUT_SURFACE_POOL_CAPACITY;
use crate::core::context::texture_pools_and_rings::texture_pool::TexturePoolDescriptor;
use crate::core::rhi::{
    BufferUsages, PixelFormat, TensorStorageBufferLayout, TextureFormat, TextureShape,
    TextureUsages, texture_usages_to_wire,
};
use crate::core::{Error, Result};

/// The most one-off acquisitions of one shape a node may hold at once. A
/// texture with a mip chain or a cube's faces is not capped: it stays in the
/// engine and is never published, so it is no per-frame output a node could
/// leak, and a node holds one for each image it reads, such as a material's.
/// The device's memory budget bounds it.
pub(crate) const ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE: usize =
    NODE_OUTPUT_SURFACE_POOL_CAPACITY;

/// The most textures of one shape a frame program copies into that one node
/// may hold at once, counted apart from its other one-offs: room for four
/// live inputs each landing its eight newest frames, as Scene Render's four
/// card image slots hold for a later frame to pick among.
pub(crate) const TEXTURES_A_FRAME_PROGRAM_COPIES_INTO_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE: usize = 32;

/// The shape a node's one-off acquisition is counted under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OneOffAcquisitionShape {
    Texture {
        width: u32,
        height: u32,
        format: TextureFormat,
        usage: TextureUsages,
    },
    PixelBuffer {
        width: u32,
        height: u32,
        format: PixelFormat,
    },
    StorageBuffer {
        tensor_layout: TensorStorageBufferLayout,
    },
    Buffer {
        byte_size: u64,
        usages: BufferUsages,
    },
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    RenderTargetImage {
        width: u32,
        height: u32,
        format: TextureFormat,
    },
    /// A flat texture of one level a frame program copies into, as a node
    /// lands the frames of a live input; counted under
    /// [`TEXTURES_A_FRAME_PROGRAM_COPIES_INTO_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE`].
    TextureAFrameProgramCopiesInto {
        width: u32,
        height: u32,
        format: TextureFormat,
        usage: TextureUsages,
    },
    /// A texture with a mip chain, a cube's faces or a volume's slices, which
    /// stays in the engine; counted, never capped.
    TextureKeptInTheEngine {
        width: u32,
        height: u32,
        format: TextureFormat,
        mip_level_count: u32,
        shape: TextureShape,
    },
}

impl OneOffAcquisitionShape {
    /// The most acquisitions of this shape one node may hold at once; `None`
    /// for a texture kept in the engine, of which a node holds one for each
    /// image it reads.
    pub(crate) fn limit(&self) -> Option<usize> {
        match self {
            Self::Texture { .. }
            | Self::PixelBuffer { .. }
            | Self::StorageBuffer { .. }
            | Self::Buffer { .. }
            | Self::RenderTargetImage { .. } => {
                Some(ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE)
            }
            Self::TextureAFrameProgramCopiesInto { .. } => {
                Some(TEXTURES_A_FRAME_PROGRAM_COPIES_INTO_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE)
            }
            Self::TextureKeptInTheEngine { .. } => None,
        }
    }

    /// The shape a texture acquired from the pool by `descriptor` is counted under.
    pub(crate) fn of_texture_pool_descriptor(descriptor: &TexturePoolDescriptor) -> Self {
        Self::Texture {
            width: descriptor.width,
            height: descriptor.height,
            format: descriptor.format,
            usage: descriptor.usage,
        }
    }
}

impl std::fmt::Display for OneOffAcquisitionShape {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Texture {
                width,
                height,
                format,
                usage,
            } => write!(
                formatter,
                "{width}x{height} {} texture (usage {})",
                format.wire_name(),
                texture_usages_to_wire(*usage).join("|")
            ),
            Self::TextureAFrameProgramCopiesInto {
                width,
                height,
                format,
                usage,
            } => write!(
                formatter,
                "{width}x{height} {} texture a frame program copies into (usage {})",
                format.wire_name(),
                texture_usages_to_wire(*usage).join("|")
            ),
            Self::PixelBuffer {
                width,
                height,
                format,
            } => write!(
                formatter,
                "{width}x{height} {} pixel buffer",
                format.wire_name()
            ),
            Self::StorageBuffer { tensor_layout } => write!(
                formatter,
                "{:?} {} storage buffer",
                tensor_layout.shape(),
                tensor_layout.element_type().wire_name()
            ),
            Self::Buffer { byte_size, usages } => {
                write!(formatter, "{byte_size}-byte {usages} buffer")
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::RenderTargetImage {
                width,
                height,
                format,
            } => write!(
                formatter,
                "{width}x{height} {} render-target image",
                format.wire_name()
            ),
            Self::TextureKeptInTheEngine {
                width,
                height,
                format,
                mip_level_count,
                shape,
            } => match shape {
                TextureShape::Volume { depth } => write!(
                    formatter,
                    "{width}x{height}x{depth} {} volume",
                    format.wire_name()
                ),
                TextureShape::Cube | TextureShape::Flat => write!(
                    formatter,
                    "{width}x{height} {} {} of {mip_level_count} mip levels",
                    format.wire_name(),
                    if *shape == TextureShape::Cube {
                        "cube"
                    } else {
                        "texture"
                    }
                ),
            },
        }
    }
}

/// How many one-off acquisitions of each shape one node holds or has reserved.
#[derive(Default)]
pub(crate) struct OneOffAcquisitionCountsByShapeOfOneNode {
    /// A shape leaves the map when its count reaches zero.
    held_or_reserved_count_by_shape: HashMap<OneOffAcquisitionShape, usize>,
}

impl OneOffAcquisitionCountsByShapeOfOneNode {
    /// Count one more acquisition of `shape`, refused by name when the node
    /// already holds or has reserved as many of it as one node may.
    pub(crate) fn reserve_one_more_of_shape(
        &mut self,
        shape: &OneOffAcquisitionShape,
    ) -> Result<()> {
        let held_or_reserved_count = self.held_or_reserved_count_of_shape(shape);
        if let Some(limit) = shape.limit()
            && held_or_reserved_count >= limit
        {
            return Err(
                Error::EveryOneOffAcquisitionOfThisShapeTheNodeMayHoldIsHeld {
                    acquisition_shape: shape.to_string(),
                    one_off_acquisitions_one_node_may_hold_of_one_shape: limit,
                },
            );
        }
        *self
            .held_or_reserved_count_by_shape
            .entry(shape.clone())
            .or_insert(0) += 1;
        Ok(())
    }

    /// Hand back one count of `shape`.
    pub(crate) fn count_one_fewer_of_shape(&mut self, shape: &OneOffAcquisitionShape) {
        let Some(held_or_reserved_count) = self.held_or_reserved_count_by_shape.get_mut(shape)
        else {
            return;
        };
        *held_or_reserved_count -= 1;
        if *held_or_reserved_count == 0 {
            self.held_or_reserved_count_by_shape.remove(shape);
        }
    }

    /// How many acquisitions of `shape` are held or reserved.
    pub(crate) fn held_or_reserved_count_of_shape(&self, shape: &OneOffAcquisitionShape) -> usize {
        self.held_or_reserved_count_by_shape
            .get(shape)
            .copied()
            .unwrap_or(0)
    }
}

/// The one-off acquisitions one node holds under handle ids, and how many of
/// each shape it holds or has reserved, the textures the engine holds for the
/// node's pass lists among them.
pub(crate) struct OneOffAcquisitionsHeldForOneNode<HeldAcquisition> {
    held_by_handle_id: HashMap<String, HeldUnderAHandleId<HeldAcquisition>>,
    counts_by_shape: OneOffAcquisitionCountsByShapeOfOneNode,
    /// What the engine holds for the node's pass lists, by the name a list
    /// declares it under; each texture is also held, and counted, under a
    /// handle id of its own in `held_by_handle_id`.
    held_for_its_pass_lists: HashMap<String, HeldForThePassListsOfOneNode>,
    /// The generation the next allocation for the node's pass lists is held
    /// under; counted up by every allocation, so no two allocations share one.
    next_generation_held_for_its_pass_lists: HeldForThePassListsGeneration,
    /// The registration the next acquisition held under a handle id is held
    /// as; counted up by every hold, so no two holds share one.
    next_registration: OneOffRegistration,
}

/// One acquisition held under a handle id: the shape it is counted under,
/// what is held, and the registration it is held as.
struct HeldUnderAHandleId<HeldAcquisition> {
    shape: OneOffAcquisitionShape,
    held: HeldAcquisition,
    registration: OneOffRegistration,
}

/// Which hold of a handle id an acquisition is: each hold of any id is
/// another, so an id released and held again is held as another
/// registration, which whatever was resolved against the first tells apart
/// from it by number alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OneOffRegistration(u64);

impl OneOffRegistration {
    fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl<HeldAcquisition> Default for OneOffAcquisitionsHeldForOneNode<HeldAcquisition> {
    fn default() -> Self {
        Self {
            held_by_handle_id: HashMap::new(),
            counts_by_shape: OneOffAcquisitionCountsByShapeOfOneNode::default(),
            held_for_its_pass_lists: HashMap::new(),
            next_generation_held_for_its_pass_lists: HeldForThePassListsGeneration::default(),
            next_registration: OneOffRegistration::default(),
        }
    }
}

/// How long a texture the engine holds for a node's pass lists lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldForThePassListsAs {
    /// One texture, which a list writes and reads within itself.
    Transient,
    /// Two textures flipped each frame: a list writes the current one and
    /// reads the one the frame before wrote.
    TemporalHistory,
}

impl HeldForThePassListsAs {
    /// What a refusal calls this kind.
    pub(crate) fn named(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::TemporalHistory => "temporal history",
        }
    }
}

/// The texture or textures the engine holds for one name a node's pass lists
/// declare, each of `shape`, and the generation they were allocated under.
struct HeldForThePassListsOfOneNode {
    shape: OneOffAcquisitionShape,
    textures: TexturesHeldForThePassLists,
    generation: HeldForThePassListsGeneration,
}

/// The handle id of each texture the engine holds for one name a node's pass
/// lists declare.
enum TexturesHeldForThePassLists {
    /// The one texture of a transient.
    Transient(String),
    /// The two textures of a temporal history, whether the first is the one
    /// this frame writes, and whether a list has written each.
    TemporalHistory {
        textures: [String; 2],
        current_is_first: bool,
        written: [bool; 2],
    },
}

impl TexturesHeldForThePassLists {
    fn held_as(&self) -> HeldForThePassListsAs {
        match self {
            Self::Transient(_) => HeldForThePassListsAs::Transient,
            Self::TemporalHistory { .. } => HeldForThePassListsAs::TemporalHistory,
        }
    }

    /// The handle ids a list naming these textures this frame resolves,
    /// allocated under `generation`.
    fn as_held_for_a_pass_list(
        &self,
        generation: HeldForThePassListsGeneration,
    ) -> HeldForAPassList {
        match self {
            Self::Transient(handle_id) => HeldForAPassList {
                current_handle_id: handle_id.clone(),
                previous_handle_id: None,
                previous_view_written: false,
                generation,
            },
            Self::TemporalHistory {
                textures: [first, second],
                current_is_first,
                written: [first_written, second_written],
            } => {
                let (current, previous, previous_written) = if *current_is_first {
                    (first, second, *second_written)
                } else {
                    (second, first, *first_written)
                };
                HeldForAPassList {
                    current_handle_id: current.clone(),
                    previous_handle_id: Some(previous.clone()),
                    previous_view_written: previous_written,
                    generation,
                }
            }
        }
    }

    /// The handle id of every texture held.
    fn into_handle_ids(self) -> Vec<String> {
        match self {
            Self::Transient(handle_id) => vec![handle_id],
            Self::TemporalHistory { textures, .. } => textures.into(),
        }
    }
}

/// The handle ids of the textures the engine holds for one name a node's pass
/// lists declare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldForAPassList {
    /// The texture this frame writes.
    pub(crate) current_handle_id: String,
    /// The texture the frame before wrote, for a temporal history; `None` for
    /// a transient.
    pub(crate) previous_handle_id: Option<String>,
    /// Whether a list has written the texture `previous_handle_id` names:
    /// false from the history's allocation until a list writes its current
    /// view and the history is flipped, and always false for a transient.
    pub(crate) previous_view_written: bool,
    /// The generation the textures were allocated under: the same for every
    /// list naming them, and another once the name is allocated again.
    pub(crate) generation: HeldForThePassListsGeneration,
}

/// A generation of the textures the engine holds for a node's pass lists:
/// each allocation, and each reallocation, holds its textures under its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HeldForThePassListsGeneration(u64);

impl HeldForThePassListsGeneration {
    /// The generation after this one.
    pub(crate) fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl<HeldAcquisition> OneOffAcquisitionsHeldForOneNode<HeldAcquisition> {
    /// Count one more acquisition of `shape`, refused by name when the node
    /// already holds or has reserved as many of it as one node may.
    pub(crate) fn reserve_one_more_of_shape(
        &mut self,
        shape: &OneOffAcquisitionShape,
    ) -> Result<()> {
        self.counts_by_shape.reserve_one_more_of_shape(shape)
    }

    /// Hand back the count of a reservation of `shape` that was never held.
    pub(crate) fn hand_back_an_unheld_reservation_of_shape(
        &mut self,
        shape: &OneOffAcquisitionShape,
    ) {
        self.counts_by_shape.count_one_fewer_of_shape(shape);
    }

    /// Hold an acquisition a reservation of `shape` already counted, under
    /// `handle_id`, answering one it replaced there, whose count goes back.
    pub(crate) fn hold_a_reserved_acquisition(
        &mut self,
        handle_id: String,
        shape: OneOffAcquisitionShape,
        held: HeldAcquisition,
    ) -> Option<HeldAcquisition> {
        let registration = self.next_registration;
        self.next_registration = registration.next();
        let replaced = self.held_by_handle_id.insert(
            handle_id,
            HeldUnderAHandleId {
                shape,
                held,
                registration,
            },
        )?;
        self.counts_by_shape
            .count_one_fewer_of_shape(&replaced.shape);
        Some(replaced.held)
    }

    /// Release the acquisition held under `handle_id`, handing its count
    /// back; `None` when the id names none.
    pub(crate) fn release_held_acquisition(&mut self, handle_id: &str) -> Option<HeldAcquisition> {
        let HeldUnderAHandleId { shape, held, .. } = self.held_by_handle_id.remove(handle_id)?;
        self.counts_by_shape.count_one_fewer_of_shape(&shape);
        Some(held)
    }

    /// Release every held acquisition, ids included, handing back each count
    /// it held; a reservation not yet held keeps its count.
    pub(crate) fn release_every_held_acquisition(&mut self) -> Vec<(String, HeldAcquisition)> {
        self.held_for_its_pass_lists.clear();
        let released: Vec<(String, HeldUnderAHandleId<HeldAcquisition>)> =
            self.held_by_handle_id.drain().collect();
        released
            .into_iter()
            .map(|(handle_id, HeldUnderAHandleId { shape, held, .. })| {
                self.counts_by_shape.count_one_fewer_of_shape(&shape);
                (handle_id, held)
            })
            .collect()
    }

    /// How many acquisitions are held.
    #[cfg(test)]
    pub(crate) fn held_count(&self) -> usize {
        self.held_by_handle_id.len()
    }

    /// How many acquisitions of `shape` are held or reserved.
    #[cfg(test)]
    pub(crate) fn held_or_reserved_count_of_shape(&self, shape: &OneOffAcquisitionShape) -> usize {
        self.counts_by_shape.held_or_reserved_count_of_shape(shape)
    }

    /// The acquisition held under `handle_id`.
    pub(crate) fn held_acquisition(&self, handle_id: &str) -> Option<&HeldAcquisition> {
        self.held_by_handle_id
            .get(handle_id)
            .map(|held_under_it| &held_under_it.held)
    }

    /// The registration the acquisition held under `handle_id` is held as;
    /// `None` when the id names none.
    pub(crate) fn registration_held_under(&self, handle_id: &str) -> Option<OneOffRegistration> {
        self.held_by_handle_id
            .get(handle_id)
            .map(|held_under_it| held_under_it.registration)
    }

    /// Whether the engine holds textures for the node's pass lists under
    /// `name`, in any shape.
    pub(crate) fn holds_textures_for_its_pass_lists_under(&self, name: &str) -> bool {
        self.held_for_its_pass_lists.contains_key(name)
    }

    /// Let go of the textures the engine holds for the node's pass lists
    /// under `name`, answering each with the handle id it was held under, each
    /// owed its release; none where the name holds none.
    pub(crate) fn let_go_of_what_its_pass_lists_hold_under(
        &mut self,
        name: &str,
    ) -> Vec<(String, HeldAcquisition)> {
        match self.held_for_its_pass_lists.remove(name) {
            Some(held) => self.release_held_acquisitions(held.textures.into_handle_ids()),
            None => Vec::new(),
        }
    }

    /// Release each acquisition held under `handle_ids`, handing its count
    /// back, answering each released with its id.
    fn release_held_acquisitions(
        &mut self,
        handle_ids: impl IntoIterator<Item = String>,
    ) -> Vec<(String, HeldAcquisition)> {
        handle_ids
            .into_iter()
            .filter_map(|handle_id| {
                self.release_held_acquisition(&handle_id)
                    .map(|held| (handle_id, held))
            })
            .collect()
    }

    /// Reserve, allocate through `allocate` and hold one texture of `shape`,
    /// answering the handle id it is held under; the reservation handed back
    /// when the allocation fails.
    fn hold_one_more_of_shape(
        &mut self,
        shape: &OneOffAcquisitionShape,
        allocate: &mut impl FnMut() -> Result<(String, HeldAcquisition)>,
    ) -> Result<String> {
        self.reserve_one_more_of_shape(shape)?;
        let (handle_id, held) =
            allocate().inspect_err(|_| self.hand_back_an_unheld_reservation_of_shape(shape))?;
        self.hold_a_reserved_acquisition(handle_id.clone(), shape.clone(), held);
        Ok(handle_id)
    }

    /// The textures the engine holds for the name `name` the node's pass
    /// lists declare, `held_as` a transient or a temporal history of `shape`:
    /// allocated through `allocate`, each under the handle id it answers, the
    /// first time the name is declared, and again when the name is declared
    /// with another shape or as the other kind. Two names never share a
    /// texture. What the name held in the same shape as the other kind is let
    /// go of before anything is allocated, so it never counts against the
    /// shape's limit; what it held in another shape is let go of once the new
    /// textures are held. Refused, holding nothing new, when the node already
    /// holds as many of the shape as one node may or an allocation fails.
    /// Answers, refused or not, every texture let go of, each owed its
    /// release: those the name held before, and those a refused allocation
    /// made before it.
    pub(crate) fn held_for_its_pass_lists(
        &mut self,
        name: &str,
        held_as: HeldForThePassListsAs,
        shape: &OneOffAcquisitionShape,
        mut allocate: impl FnMut() -> Result<(String, HeldAcquisition)>,
    ) -> (Result<HeldForAPassList>, Vec<(String, HeldAcquisition)>) {
        if let Some(held) = self.already_held_for_its_pass_lists(name, held_as, shape) {
            return (Ok(held), Vec::new());
        }
        let mut let_go_of = Vec::new();
        let held_in_this_shape_as_the_other_kind = self
            .held_for_its_pass_lists
            .get(name)
            .is_some_and(|before| before.shape == *shape);
        if held_in_this_shape_as_the_other_kind
            && let Some(before) = self.held_for_its_pass_lists.remove(name)
        {
            let_go_of.extend(self.release_held_acquisitions(before.textures.into_handle_ids()));
        }
        let textures = match held_as {
            HeldForThePassListsAs::Transient => self
                .hold_one_more_of_shape(shape, &mut allocate)
                .map(TexturesHeldForThePassLists::Transient),
            HeldForThePassListsAs::TemporalHistory => {
                match self.hold_one_more_of_shape(shape, &mut allocate) {
                    Err(refusal) => Err(refusal),
                    Ok(first) => match self.hold_one_more_of_shape(shape, &mut allocate) {
                        Ok(second) => Ok(TexturesHeldForThePassLists::TemporalHistory {
                            textures: [first, second],
                            current_is_first: true,
                            written: [false, false],
                        }),
                        Err(refusal) => {
                            let_go_of.extend(self.release_held_acquisitions([first]));
                            Err(refusal)
                        }
                    },
                }
            }
        };
        let textures = match textures {
            Ok(textures) => textures,
            Err(refusal) => {
                tracing::debug!(
                    name,
                    held_as = held_as.named(),
                    %shape,
                    "a texture for the node's pass lists could not be held"
                );
                return (Err(refusal), let_go_of);
            }
        };
        let generation = self.next_generation_held_for_its_pass_lists;
        self.next_generation_held_for_its_pass_lists = generation.next();
        let held = textures.as_held_for_a_pass_list(generation);
        if let Some(before) = self.held_for_its_pass_lists.insert(
            name.to_owned(),
            HeldForThePassListsOfOneNode {
                shape: shape.clone(),
                textures,
                generation,
            },
        ) {
            let_go_of.extend(self.release_held_acquisitions(before.textures.into_handle_ids()));
        }
        (Ok(held), let_go_of)
    }

    /// The textures the engine already holds for the name `name`, `held_as`
    /// a transient or a temporal history of `shape`; `None` when the name
    /// holds none of that kind and shape, which
    /// [`Self::held_for_its_pass_lists`] allocates.
    pub(crate) fn already_held_for_its_pass_lists(
        &self,
        name: &str,
        held_as: HeldForThePassListsAs,
        shape: &OneOffAcquisitionShape,
    ) -> Option<HeldForAPassList> {
        self.held_for_its_pass_lists
            .get(name)
            .filter(|held| held.textures.held_as() == held_as && held.shape == *shape)
            .map(|held| held.textures.as_held_for_a_pass_list(held.generation))
    }

    /// Note that a list submitted a write of the current texture of the
    /// temporal history the node's pass lists declare as `name`, which
    /// [`Self::flip_the_temporal_history`] then makes the previous one. A
    /// name held as a transient, or not held, is left as it is.
    pub(crate) fn note_the_current_view_of_the_temporal_history_written(&mut self, name: &str) {
        if let Some(HeldForThePassListsOfOneNode {
            textures:
                TexturesHeldForThePassLists::TemporalHistory {
                    current_is_first,
                    written,
                    ..
                },
            ..
        }) = self.held_for_its_pass_lists.get_mut(name)
        {
            written[usize::from(!*current_is_first)] = true;
        }
    }

    /// Flip the temporal history the node's pass lists declare as `name`
    /// once a frame writing it was submitted: the texture it wrote is the
    /// next frame's previous one. A name held as a transient, or not held,
    /// is left as it is.
    pub(crate) fn flip_the_temporal_history(&mut self, name: &str) {
        if let Some(HeldForThePassListsOfOneNode {
            textures:
                TexturesHeldForThePassLists::TemporalHistory {
                    current_is_first, ..
                },
            ..
        }) = self.held_for_its_pass_lists.get_mut(name)
        {
            *current_is_first = !*current_is_first;
        }
    }
}
