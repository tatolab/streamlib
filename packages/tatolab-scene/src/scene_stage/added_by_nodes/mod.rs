// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What nodes down the scene wire add to a stage and drive of it: objects, parts,
//! lights, cameras and materials.

use std::collections::HashSet;
use std::path::PathBuf;

use openusd::gf;

use super::{SceneStage, a_new_geometry_generation};
use crate::scene_drawing::is_face_anchor;
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{
    ADDED_CAMERAS_LAYER_FILE_NAME, ADDED_CAMERAS_PRIM_NAME, ADDED_LAYER_FILE_NAME,
    ADDED_LIGHTS_LAYER_FILE_NAME, ADDED_LIGHTS_PRIM_NAME, ADDED_MATERIALS_LAYER_FILE_NAME,
    AddedCamera, AddedLight, AddedMaterial, AddedObject, DRIVEN_LAYER_FILE_NAME, DrivenPart,
    PLACEMENT_OPERATION, TRANSFORM_OPERATION, defined_prim, is_finite, layer_path, rows_of,
    usda_of_the_added_cameras, usda_of_the_added_lights, usda_of_the_added_materials,
    usda_of_the_added_objects, usda_of_the_driven_parts,
};

/// Whether `now` are those `before` but for where each is, which `unplace` takes out of one.
fn only_moved<T: Clone + PartialEq>(before: &[T], now: &[T], unplace: impl Fn(&mut T)) -> bool {
    let but_where_it_is = |each: &T| {
        let mut each = each.clone();
        unplace(&mut each);
        each
    };
    before.len() == now.len()
        && (before.iter().zip(now)).all(|(was, now)| but_where_it_is(was) == but_where_it_is(now))
}

/// Where a prim is placed: its path, the transform operation that places it and the rows of its
/// matrix.
type Placed<'a> = (&'a str, &'a str, [[f64; 4]; 4]);

impl SceneStage {
    /// Place the objects and parts nodes added last where `objects` and `parts` have them, and hand
    /// back whether that is all they change.
    fn place_what_nodes_added_again(
        &self,
        objects: &[AddedObject],
        parts: &[DrivenPart],
    ) -> Result<bool, SceneRefusal> {
        let last = self.added_last.borrow();
        let Some(added) = &*last else {
            return Ok(false);
        };
        let only_move = only_moved(&added.0, objects, |object| {
            object.placement = Default::default();
        }) && only_moved(&added.1, parts, |part| {
            part.placement = part.placement.map(|_| Default::default());
        });
        // Of two nodes that drive one part the later places it.
        let mut driven = HashSet::new();
        if !only_move || !parts.iter().all(|part| driven.insert(&part.path)) {
            return Ok(false);
        }
        let prims = self.added_prims.borrow();
        let objects_moved: Vec<Placed> = (added.0.iter().zip(objects).zip(&*prims))
            .filter(|((was, now), _)| was.placement != now.placement)
            .map(|((_, now), (path, ..))| (&**path, PLACEMENT_OPERATION, now.placement))
            .collect();
        let parts_moved: Vec<Placed> = (added.1.iter().zip(parts))
            .filter(|(was, now)| was.placement != now.placement)
            .filter_map(|(_, now)| Some((&*now.path, TRANSFORM_OPERATION, now.placement?)))
            .collect();
        for (path, ..) in &parts_moved {
            self.take_in_what_places(path)?;
        }
        let mut placed = objects_moved.iter().chain(&parts_moved);
        if !placed.all(|(_, _, rows)| is_finite(rows))
            || !self.place_in_the_layer(ADDED_LAYER_FILE_NAME, &objects_moved)?
            || !self.place_in_the_layer(DRIVEN_LAYER_FILE_NAME, &parts_moved)?
        {
            return Ok(false);
        }
        drop(last);
        (self.added_last).replace(Some((objects.to_vec(), parts.to_vec())));
        Ok(true)
    }

    /// Place the cameras nodes added last where `cameras` has them, and hand back whether that is
    /// all it changes.
    fn place_the_cameras_again(&self, cameras: &[AddedCamera]) -> Result<bool, SceneRefusal> {
        let mut last = self.cameras_added_last.borrow_mut();
        let Some((added, paths)) = &mut *last else {
            return Ok(false);
        };
        if !only_moved(added, cameras, |camera| {
            camera.placement = camera.placement.map(|_| Default::default());
        }) {
            return Ok(false);
        }
        let moved: Vec<Placed> = (added.iter().zip(cameras).zip(&*paths))
            .filter(|((was, now), _)| was.placement != now.placement)
            .filter_map(|((_, now), path)| {
                Some((&**path, TRANSFORM_OPERATION, rows_of(now.placement?)))
            })
            .collect();
        if !moved.iter().all(|(_, _, rows)| is_finite(rows))
            || !self.place_in_the_layer(ADDED_CAMERAS_LAYER_FILE_NAME, &moved)?
        {
            return Ok(false);
        }
        *added = cameras.to_vec();
        Ok(true)
    }

    /// Set where each of `placed`, which the layer `file_name` places already, is, without the stage
    /// reading that layer again, and hand back whether it did: not for a number that is not finite.
    fn place_in_the_layer(&self, file_name: &str, placed: &[Placed]) -> Result<bool, SceneRefusal> {
        if placed.is_empty() {
            return Ok(true);
        }
        let file = self.scratch_folder().join(file_name);
        let mut are_all_placed = true;
        self.but_for_what_waits
            .edit_layer(layer_path(&file)?, |layer| {
                for (path, operation, rows) in placed {
                    let matrix = gf::Mat4d(std::array::from_fn(|at| rows[at / 4][at % 4]));
                    match layer.attribute_mut(format!("{path}.{operation}").as_str())? {
                        Some(mut place) => place.set_default(matrix)?,
                        None => are_all_placed = false,
                    }
                }
                Ok(())
            })
            .map_err(SceneRefusal::authoring)?;
        self.layers_in_memory.is_edited(file);
        for (path, operation, _) in placed {
            self.note_a_value_set(path, operation);
        }
        Ok(are_all_placed)
    }

    /// Replace the objects nodes down the scene wire added with `objects`, each a prim under
    /// `/Added` referencing its file, and the parts of the scene they drive with `parts`,
    /// without reading the scene file again. Hands back the path of each object's prim, in order.
    pub fn replace_added(
        &self,
        objects: &[AddedObject],
        parts: &[DrivenPart],
    ) -> Result<Vec<String>, SceneRefusal> {
        if self.place_what_nodes_added_again(objects, parts)? {
            return Ok((self.added_prims.borrow().iter())
                .take(objects.len())
                .map(|(path, ..)| path.clone())
                .collect());
        }
        // A refusal halfway leaves layers that hold something else than they did.
        self.added_last.replace(None);
        self.forget_the_moved_prims();
        let folder = self.scratch_folder();
        let added = {
            let mut converted = self.added_files.borrow_mut();
            usda_of_the_added_objects(objects, folder, &mut converted)?
        };
        for part in parts {
            self.take_in_what_places(&part.path)?;
        }
        let stage = self.stage_but_for_places_waiting()?;
        let driven = usda_of_the_driven_parts(parts, stage)?;
        self.layers_in_memory
            .replace(stage, folder, DRIVEN_LAYER_FILE_NAME, &driven)?;
        self.layers_in_memory
            .replace(stage, folder, ADDED_LAYER_FILE_NAME, &added.usda)?;
        // Its head places a face anchor too, so the whole layer says where one driven is each time.
        let mut placed_alone = true;
        for part in parts {
            placed_alone &= !is_face_anchor(&defined_prim(stage, &part.path)?)?;
        }
        (self.added_last).replace(placed_alone.then(|| (objects.to_vec(), parts.to_vec())));
        // An object or part moved keeps the meshes drawn and their layout; one added, let go
        // of, given another file or material, hidden or shown changes them.
        let paths = added.prims.iter().map(|(path, ..)| path.clone()).collect();
        let mut drawn = added.prims;
        let more_than_placed = parts.iter().filter(|part| !part.is_only_placed());
        drawn.extend(more_than_placed.map(|part| {
            (
                part.path.clone(),
                PathBuf::new(),
                part.visible,
                part.material.clone(),
            )
        }));
        // Drawing an object as copies, or no longer, moves its meshes in the layout.
        if *self.added_prims.borrow() != drawn || *self.instanced_prims.borrow() != added.instanced
        {
            self.geometry_generation.set(a_new_geometry_generation());
            self.forget_the_shared_prims();
            self.forget_the_drawn_prims();
            self.added_prims.replace(drawn);
            self.instanced_prims.replace(added.instanced);
        }
        Ok(paths)
    }

    /// Replace the lights Light nodes down the scene wire added with `lights`, each a prim under
    /// `/AddedLights`, without reading anything else of the stage again. Hands back the path of
    /// each light's prim, in order.
    pub fn replace_added_lights(&self, lights: &[AddedLight]) -> Result<Vec<String>, SceneRefusal> {
        self.forget_the_moved_prims();
        let folder = self.scratch_folder();
        let (usda, paths) = usda_of_the_added_lights(lights)?;
        let mut drawn = Vec::with_capacity(lights.len());
        for (path, light) in paths.iter().zip(lights).filter(|(_, light)| light.visible) {
            drawn.push((path.as_str(), light.type_name()?));
        }
        self.forget_the_drawn_prims_unless_they_add(ADDED_LIGHTS_PRIM_NAME, &drawn);
        self.layers_in_memory.replace(
            self.stage_but_for_places_waiting()?,
            folder,
            ADDED_LIGHTS_LAYER_FILE_NAME,
            &usda,
        )?;
        Ok(paths)
    }

    /// Replace the cameras Scene Camera nodes down the scene wire added with `cameras`, each a
    /// prim under `/AddedCameras`, without reading anything else of the stage again. Hands back
    /// the path of each camera's prim, in order.
    pub fn replace_added_cameras(
        &self,
        cameras: &[AddedCamera],
    ) -> Result<Vec<String>, SceneRefusal> {
        if self.place_the_cameras_again(cameras)? {
            let last = self.cameras_added_last.borrow();
            return Ok((last.iter().flat_map(|(_, paths)| paths.clone())).collect());
        }
        // A refusal halfway leaves layers that hold something else than they did.
        self.cameras_added_last.replace(None);
        self.forget_the_moved_prims();
        let folder = self.scratch_folder();
        let (usda, paths) = usda_of_the_added_cameras(cameras)?;
        let drawn: Vec<_> = paths.iter().map(|path| (path.as_str(), "Camera")).collect();
        self.forget_the_drawn_prims_unless_they_add(ADDED_CAMERAS_PRIM_NAME, &drawn);
        self.layers_in_memory.replace(
            self.stage_but_for_places_waiting()?,
            folder,
            ADDED_CAMERAS_LAYER_FILE_NAME,
            &usda,
        )?;
        (self.cameras_added_last).replace(Some((cameras.to_vec(), paths.clone())));
        Ok(paths)
    }

    /// Replace the materials Material nodes down the scene wire handed on with `materials`, each a
    /// prim under `/AddedMaterials`, without reading anything else of the stage again. Hands back
    /// the path of each one's prim, in order, for an object to be drawn with.
    pub fn replace_added_materials(
        &self,
        materials: &[AddedMaterial],
    ) -> Result<Vec<String>, SceneRefusal> {
        self.forget_the_moved_prims();
        let folder = self.scratch_folder();
        let (usda, paths) = {
            let mut converted = self.added_files.borrow_mut();
            usda_of_the_added_materials(materials, folder, &mut converted)?
        };
        self.layers_in_memory.replace(
            self.stage_but_for_places_waiting()?,
            folder,
            ADDED_MATERIALS_LAYER_FILE_NAME,
            &usda,
        )?;
        // Another value keeps the meshes drawn and their layout, and another document may lay its
        // textures over them by another primvar.
        let drawn_through = paths
            .iter()
            .zip(materials)
            .map(|(path, each)| (path.clone(), each.document.clone(), each.material.clone()))
            .collect();
        if *self.added_materials.borrow() != drawn_through {
            self.geometry_generation.set(a_new_geometry_generation());
            self.added_materials.replace(drawn_through);
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests;
