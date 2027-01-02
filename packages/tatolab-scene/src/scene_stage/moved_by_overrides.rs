// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The override layer replaced while the stage is open, and which prims another one only moves, so
//! what follows the stage reads and places those alone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use openusd::{pcp, sdf, usd};

use super::kept_geometry::LayerOpinions;
use super::{SceneStage, a_new_geometry_generation, every_composed_path};
use crate::scene_drawing::{
    TRANSFORM_OPERATION_NAMESPACE, VISIBILITY, XFORM_OP_ORDER, ancestors_and_self,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{
    AN_EMPTY_OVERRIDE_LAYER, DRIVEN_LAYER_FILE_NAME, REPLACING_OVERRIDE_LAYER_FILE_NAME,
    defined_prim, layer_path, refuse_an_unreadable_override_layer, written_into,
};

/// The field of an attribute that holds its time samples.
const TIME_SAMPLES_FIELD: &str = "timeSamples";

/// What the override layer's file holds for the text `overrides_usda`.
pub(super) fn override_layer_text(overrides_usda: &str) -> &str {
    if overrides_usda.trim().is_empty() {
        AN_EMPTY_OVERRIDE_LAYER
    } else {
        overrides_usda
    }
}

/// The layers the stage composes as its own: its session's, its scene file and their sublayers, and
/// none of what they reference; `None` where the stage does not say.
fn layers_of_the_stage_itself(
    stage: &usd::Stage,
) -> Result<Option<HashSet<pcp::LayerId>>, SceneRefusal> {
    let root = (stage.prim_index(sdf::Path::abs_root()))
        .map_err(SceneRefusal::stage)?
        .graph()
        .map_err(SceneRefusal::stage)?;
    let layers = (root.root()).and_then(|node| stage.node_layer_stack(root.node(node)));
    Ok(layers.map(|layers| layers.into_iter().map(|(layer, _)| layer).collect()))
}

/// The prims of a stage that others compose too, by a reference, an inherit or a specialize within
/// its own layers: an edit of one reaches each of those as well. `None` where any prim may be one.
pub(super) struct SharedPrims(Option<HashSet<String>>);

impl SharedPrims {
    fn of(stage: &usd::Stage) -> Result<Self, SceneRefusal> {
        let Some(own_layers) = layers_of_the_stage_itself(stage)? else {
            return Ok(Self(None));
        };
        let mut shared = HashSet::new();
        for path in every_composed_path(stage)? {
            let index = stage
                .prim_index(path.clone())
                .map_err(SceneRefusal::stage)?;
            let composed_from = index
                .with(|composed| {
                    (composed.all_nodes())
                        .filter(|node| own_layers.contains(&node.layer_id()))
                        .map(|node| node.path().strip_variant_selections())
                        .filter(|composed_from| *composed_from != path)
                        .map(|composed_from| composed_from.to_string())
                        .collect::<Vec<_>>()
                })
                .map_err(SceneRefusal::stage)?;
            shared.extend(composed_from);
        }
        Ok(Self(Some(shared)))
    }

    /// Whether an edit of the prim at `path` reaches another.
    fn holds(&self, path: &sdf::Path) -> bool {
        (self.0.as_ref())
            .is_none_or(|shared| ancestors_and_self(path).any(|at| shared.contains(at.as_str())))
    }
}

impl SceneStage {
    /// The folder that holds the override layer's file.
    pub(super) fn scratch_folder(&self) -> &Path {
        self.override_layer_file.parent().unwrap_or(Path::new("."))
    }

    /// The file `overrides_usda` is written to beside the override layer's, before it replaces that
    /// one or is only compared with it.
    pub(super) fn candidate_override_layer(
        &self,
        overrides_usda: &str,
    ) -> Result<PathBuf, SceneRefusal> {
        written_into(
            self.scratch_folder(),
            REPLACING_OVERRIDE_LAYER_FILE_NAME,
            override_layer_text(overrides_usda),
        )
    }

    /// Make `candidate` the override layer's file, which the stage reads once it takes it in.
    pub(super) fn keep_as_the_override_layers_file(
        &self,
        candidate: &Path,
    ) -> Result<(), SceneRefusal> {
        std::fs::rename(candidate, &self.override_layer_file)
            .map_err(|failure| SceneRefusal::scratch_folder(self.scratch_folder(), failure))
    }

    /// What the override layer the stage has taken in says.
    pub(super) fn override_opinions_the_stage_holds(&self) -> Result<LayerOpinions, SceneRefusal> {
        LayerOpinions::of(&self.held_override_layer()?.borrow())
    }

    /// Replace the override layer with `overrides_usda`, as when the node's `overrides` input
    /// changes, without reading the scene file again. A broken layer is refused and the stage
    /// keeps the one it had.
    pub fn replace_overrides(&self, overrides_usda: &str) -> Result<(), SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        refuse_an_unreadable_override_layer(layer_path(&candidate)?)?;
        self.keep_as_the_override_layers_file(&candidate)?;
        let layer = self.held_override_layer()?;
        let before = LayerOpinions::of(&layer.borrow())?;
        layer.reload(true).map_err(SceneRefusal::stage)?;
        // It says every place the last one did.
        self.forget_the_places_waiting();
        let now = LayerOpinions::of(&layer.borrow())?;
        if !now.differs_in_no_geometry_from(&before) {
            self.geometry_generation.set(a_new_geometry_generation());
        }
        let Some(places) = now.places_differing_from(&before) else {
            self.forget_the_moved_prims();
            self.forget_the_shared_prims();
            self.forget_the_drawn_prims();
            return Ok(());
        };
        for (prim, attribute) in &places {
            match attribute.as_str() {
                // The prims that move are kept with the order of their operations.
                XFORM_OP_ORDER => self.forget_the_moved_prims(),
                VISIBILITY => {
                    self.forget_the_moved_prims();
                    self.forget_the_drawn_prims();
                }
                _ => self.note_a_value_set(prim, attribute),
            }
        }
        Ok(())
    }

    /// Each `(prim, attribute)` that places, hides or shows a prim, or says how a light shines, `overrides_usda`
    /// has otherwise than the override layer the stage holds, where that is all it changes of the stage; `None` where it changes
    /// anything else, moves a prim the stage does not define, one that an animation plays or one
    /// that others compose too, or does not open.
    pub fn prims_alone_moved_by_overrides(
        &self,
        overrides_usda: &str,
    ) -> Result<Option<Vec<(String, String)>>, SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        let Some(wanted) = LayerOpinions::of_the_file(&candidate)? else {
            return Ok(None);
        };
        match self.places_waiting.borrow().overrides() {
            Some(newest) => self.places_alone_differing(&wanted, newest),
            None => {
                self.places_alone_differing(&wanted, &self.override_opinions_the_stage_holds()?)
            }
        }
    }

    /// Each `(prim, attribute)` that places, hides or shows a prim, or says how a light shines, an override layer saying `wanted` has otherwise
    /// than one saying `other`; `None` where anything else differs, or one of those prims does not
    /// stand alone.
    pub(super) fn places_alone_differing(
        &self,
        wanted: &LayerOpinions,
        other: &LayerOpinions,
    ) -> Result<Option<Vec<(String, String)>>, SceneRefusal> {
        let Some(places) = wanted.places_differing_from(other) else {
            return Ok(None);
        };
        Ok(self.stand_alone(&places)?.then_some(places))
    }

    /// Whether the stage defines each prim `places` names, as `(prim, attribute)`, takes opinions of
    /// it, as it does of none inside an instance, no animation plays where it stands or whether it shows and no other
    /// prim composes it.
    fn stand_alone(&self, places: &[(String, String)]) -> Result<bool, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        let moved: HashSet<&str> = places.iter().map(|(prim, _)| prim.as_str()).collect();
        for path in moved {
            let prim = match defined_prim(stage, path) {
                Ok(prim) => prim,
                Err(SceneRefusal::NoSuchPrim { .. }) => return Ok(false),
                Err(refusal) => return Err(refusal),
            };
            let is_in_an_instance = prim.is_instance_proxy().map_err(SceneRefusal::stage)?;
            if is_in_an_instance
                || is_placed_or_hidden_by_an_animation(&prim)?
                || self.is_shared(prim.path())?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The first of `attributes`, each `(prim, attribute)`, that a wire drives over the override
    /// layer.
    pub(super) fn driven_among<'a>(
        &self,
        mut attributes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<Option<(&'a str, &'a str)>, SceneRefusal> {
        let stage = &self.but_for_what_waits;
        let wired_layer = stage.session_layer().ok_or(SceneRefusal::NoWiredLayer)?;
        let driven_layer = stage
            .layer(layer_path(
                &self.scratch_folder().join(DRIVEN_LAYER_FILE_NAME),
            )?)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoAddedLayer)?;
        let layers = [wired_layer, driven_layer];
        let layers = layers
            .iter()
            .map(|layer| layer.try_borrow().map_err(SceneRefusal::stage))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(attributes.find(|(prim, attribute)| {
            let path = sdf::Path::new(prim).and_then(|prim| prim.append_property(*attribute));
            path.is_ok_and(|path| {
                layers
                    .iter()
                    .any(|layer| layer.attribute(path.clone()).ok().flatten().is_some())
            })
        }))
    }

    /// Whether the prim at `prim_path` is at or under one others compose, so a move of it moves
    /// them too.
    pub fn is_composed_by_others(&self, prim_path: &str) -> Result<bool, SceneRefusal> {
        self.is_shared(defined_prim(self.stage_but_for_places_waiting()?, prim_path)?.path())
    }

    /// Whether another prim of the stage composes the one at `path`.
    pub(super) fn is_shared(&self, path: &sdf::Path) -> Result<bool, SceneRefusal> {
        self.find_the_shared_prims()?;
        let found = self.shared_prims.borrow();
        Ok(found.as_ref().is_none_or(|shared| shared.holds(path)))
    }

    /// Find the prims others compose, where they are not known since the last edit that may have
    /// changed which they are.
    pub(super) fn find_the_shared_prims(&self) -> Result<(), SceneRefusal> {
        if self.shared_prims.borrow().is_none() {
            let shared = SharedPrims::of(self.stage_but_for_places_waiting()?)?;
            self.shared_prims.replace(Some(shared));
        }
        Ok(())
    }

    /// Drop which prims others compose, after an edit that may have changed it.
    pub(super) fn forget_the_shared_prims(&self) {
        self.shared_prims.replace(None);
    }
}

/// Whether any layer animates a transform operation of `prim` or its visibility, one an edit hides
/// included.
fn is_placed_or_hidden_by_an_animation(prim: &usd::Prim) -> Result<bool, SceneRefusal> {
    let operations = prim
        .attributes_in_namespace(&format!("{TRANSFORM_OPERATION_NAMESPACE}:"))
        .map_err(SceneRefusal::stage)?;
    for attribute in (operations.into_iter()).chain([prim.attribute(VISIBILITY)]) {
        if is_animated(&attribute)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether any layer animates `attribute`, one an edit hides included.
pub(super) fn is_animated(attribute: &usd::Attribute) -> Result<bool, SceneRefusal> {
    if (attribute.might_be_time_varying()).map_err(SceneRefusal::stage)? {
        return Ok(true);
    }
    let specs = attribute.property_stack().map_err(SceneRefusal::stage)?;
    Ok(specs.iter().any(|spec| {
        let layer = spec.layer.borrow();
        layer.data().field(&spec.path, TIME_SAMPLES_FIELD).is_ok()
    }))
}
