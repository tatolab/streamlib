// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What nodes down the scene wire add to a stage and drive of it: objects, parts,
//! lights, cameras and materials.

use std::path::PathBuf;

use super::{SceneStage, a_new_geometry_generation};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{
    ADDED_CAMERAS_LAYER_FILE_NAME, ADDED_CAMERAS_PRIM_NAME, ADDED_LAYER_FILE_NAME,
    ADDED_LIGHTS_LAYER_FILE_NAME, ADDED_LIGHTS_PRIM_NAME, ADDED_MATERIALS_LAYER_FILE_NAME,
    AddedCamera, AddedLight, AddedMaterial, AddedObject, DRIVEN_LAYER_FILE_NAME, DrivenPart,
    usda_of_the_added_cameras, usda_of_the_added_lights, usda_of_the_added_materials,
    usda_of_the_added_objects, usda_of_the_driven_parts,
};

impl SceneStage {
    /// Replace the objects nodes down the scene wire added with `objects`, each a prim under
    /// `/Added` referencing its file, and the parts of the scene they drive with `parts`,
    /// without reading the scene file again. Hands back the path of each object's prim, in order.
    pub fn replace_added(
        &self,
        objects: &[AddedObject],
        parts: &[DrivenPart],
    ) -> Result<Vec<String>, SceneRefusal> {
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
