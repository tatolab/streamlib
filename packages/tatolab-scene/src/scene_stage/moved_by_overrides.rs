// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The override layer replaced while the stage is open, and which prims another one only moves, so
//! what follows the stage reads and places those alone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use openusd::{pcp, sdf, usd};

use super::kept_geometry::LayerOpinions;
use super::{SceneStage, a_new_geometry_generation, every_composed_path};
use crate::scene_drawing::{TRANSFORM_OPERATION_NAMESPACE, XFORM_OP_ORDER, ancestors_and_self};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{
    AN_EMPTY_OVERRIDE_LAYER, REPLACING_OVERRIDE_LAYER_FILE_NAME, layer_path,
    refuse_an_unreadable_override_layer, written_into,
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
    fn scratch_folder(&self) -> &Path {
        self.override_layer_file.parent().unwrap_or(Path::new("."))
    }

    /// The file `overrides_usda` is written to beside the override layer's, before it replaces that
    /// one or is only compared with it.
    fn candidate_override_layer(&self, overrides_usda: &str) -> Result<PathBuf, SceneRefusal> {
        written_into(
            self.scratch_folder(),
            REPLACING_OVERRIDE_LAYER_FILE_NAME,
            override_layer_text(overrides_usda),
        )
    }

    /// Replace the override layer with `overrides_usda`, as when the node's `overrides` input
    /// changes, without reading the scene file again. A broken layer is refused and the stage
    /// keeps the one it had.
    pub fn replace_overrides(&self, overrides_usda: &str) -> Result<(), SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        refuse_an_unreadable_override_layer(layer_path(&candidate)?)?;
        std::fs::rename(&candidate, &self.override_layer_file)
            .map_err(|failure| SceneRefusal::scratch_folder(self.scratch_folder(), failure))?;
        let layer = self.override_layer_handle()?;
        let before = LayerOpinions::of(&layer.borrow())?;
        layer.reload(true).map_err(SceneRefusal::stage)?;
        let now = LayerOpinions::of(&layer.borrow())?;
        if !now.differs_in_no_geometry_from(&before) {
            self.geometry_generation.set(a_new_geometry_generation());
        }
        let Some(places) = now.places_differing_from(&before) else {
            self.forget_the_moved_prims();
            self.forget_the_shared_prims();
            return Ok(());
        };
        for (prim, attribute) in &places {
            // The prims that move are kept with the order of their operations.
            if attribute == XFORM_OP_ORDER {
                self.forget_the_moved_prims();
            } else {
                self.note_a_value_set(prim, attribute);
            }
        }
        Ok(())
    }

    /// Each `(prim, attribute)` that places a prim `overrides_usda` has otherwise than the override
    /// layer the stage holds, where that is all it changes of the stage; `None` where it changes
    /// anything else, moves a prim the stage does not define, one that an animation plays or one
    /// that others compose too, or does not open.
    pub fn prims_alone_moved_by_overrides(
        &self,
        overrides_usda: &str,
    ) -> Result<Option<Vec<(String, String)>>, SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        let Ok(layer) = sdf::Layer::open(layer_path(&candidate)?) else {
            return Ok(None);
        };
        let held = LayerOpinions::of(&self.override_layer_handle()?.borrow())?;
        let Some(places) = LayerOpinions::of(&layer)?.places_differing_from(&held) else {
            return Ok(None);
        };
        let moved: HashSet<&str> = places.iter().map(|(prim, _)| prim.as_str()).collect();
        for path in moved {
            let prim = match self.defined_prim(path) {
                Ok(prim) => prim,
                Err(SceneRefusal::NoSuchPrim { .. }) => return Ok(None),
                Err(refusal) => return Err(refusal),
            };
            if has_animated_operations(&prim)? || self.is_shared(prim.path())? {
                return Ok(None);
            }
        }
        Ok(Some(places))
    }

    /// Whether another prim of the stage composes the one at `path`.
    fn is_shared(&self, path: &sdf::Path) -> Result<bool, SceneRefusal> {
        self.find_the_shared_prims()?;
        let found = self.shared_prims.borrow();
        Ok(found.as_ref().is_none_or(|shared| shared.holds(path)))
    }

    /// Find the prims others compose, where they are not known since the last edit that may have
    /// changed which they are.
    pub(super) fn find_the_shared_prims(&self) -> Result<(), SceneRefusal> {
        if self.shared_prims.borrow().is_none() {
            let shared = SharedPrims::of(self.stage()?)?;
            self.shared_prims.replace(Some(shared));
        }
        Ok(())
    }

    /// Drop which prims others compose, after an edit that may have changed it.
    pub(super) fn forget_the_shared_prims(&self) {
        self.shared_prims.replace(None);
    }
}

/// Whether any layer animates a transform operation of `prim`, one an edit hides included.
fn has_animated_operations(prim: &usd::Prim) -> Result<bool, SceneRefusal> {
    let operations = prim
        .attributes_in_namespace(&format!("{TRANSFORM_OPERATION_NAMESPACE}:"))
        .map_err(SceneRefusal::stage)?;
    for operation in operations {
        if operation
            .might_be_time_varying()
            .map_err(SceneRefusal::stage)?
        {
            return Ok(true);
        }
        let holds_time_samples = (operation.property_stack())
            .map_err(SceneRefusal::stage)?
            .iter()
            .any(|spec| {
                let layer = spec.layer.borrow();
                layer.data().field(&spec.path, TIME_SAMPLES_FIELD).is_ok()
            });
        if holds_time_samples {
            return Ok(true);
        }
    }
    Ok(false)
}
