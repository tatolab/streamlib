// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The meshes a stage places by instancing: prims marked `instanceable` that compose the same
//! share one prototype, and each mesh inside one is drawn where every instance places it, its
//! geometry and material read once for all of them.
//!
//! A stage can place far more this way than is drawn, so they are drawn after everything else,
//! in the room it leaves: those with the fewest triangles first, which draws the most of them.

use std::collections::HashMap;

use openusd::{sdf, usd};

use super::{
    BoundGeometry, DecodedTextures, DrawnMesh, MaterialsDrawn, SceneDrawing, ancestors_and_self,
    array_of, drawn_parts_with_their_materials,
};
use crate::drawing_textures::{
    MOST_DEFORMATION_TEXELS, MOST_TEXELS_OF_DIVIDED_SECOND_COORDINATES, deformation_texel_count,
    deformation_texels_of, divides_second_coordinates, second_coordinate_texels_of, triangle_count,
    triangles_laid_out,
};
use crate::scene_refusal::SceneRefusal;

/// The meshes inside a stage's instances a drawing leaves out, as it has no room for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LeftOutOfInstances {
    pub meshes: usize,
    pub triangles: usize,
}

/// The path of the prim in a prototype that `prim`, inside an instance, stands for, the same for
/// each instance of it; its own path for a prim inside none.
pub(super) fn shared_path(prim: &usd::Prim) -> Result<String, SceneRefusal> {
    Ok(prim
        .prim_in_prototype()
        .map_err(SceneRefusal::stage)?
        .map_or_else(
            || prim.path().to_string(),
            |shared| shared.path().to_string(),
        ))
}

/// The path of the outermost instance `path` is inside, if it is inside one.
fn instance_placing(stage: &usd::Stage, path: &sdf::Path) -> Result<Option<String>, SceneRefusal> {
    let mut outermost = None;
    for above in ancestors_and_self(path).skip(1) {
        let prim = stage.prim(above).map_err(SceneRefusal::stage)?;
        if prim.is_instance().map_err(SceneRefusal::stage)? {
            outermost = Some(prim.path().to_string());
        }
    }
    Ok(outermost)
}

/// How many triangles the polygons of the mesh `prim` fan into, without reading its points.
fn triangles_of_the_faces(prim: &usd::Prim) -> usize {
    array_of::<i32>(prim, "faceVertexCounts")
        .into_iter()
        .map(|corners| {
            usize::try_from(corners)
                .unwrap_or_default()
                .saturating_sub(2)
        })
        .sum()
}

/// Draw each of `meshes`, the meshes inside `stage`'s instances with the prim each stands for,
/// into `drawing`, up to `most_triangles` in all and what the deformations texture holds, and
/// count those left out there. One left out, or with no faces, leaves no material, texture, blend
/// shape or skin of its own behind.
pub(super) fn draw_the_meshes_in_instances(
    stage: &usd::Stage,
    meshes: Vec<(usd::Prim, String)>,
    drawing: &mut SceneDrawing,
    materials: &mut MaterialsDrawn,
    decoded: &mut DecodedTextures,
    bound: &mut BoundGeometry,
    most_triangles: usize,
) -> Result<(), SceneRefusal> {
    let mut triangles_of_each_shared: HashMap<String, usize> = HashMap::new();
    let mut fewest_first: Vec<(usize, usize, usd::Prim)> = meshes
        .into_iter()
        .enumerate()
        .map(|(place, (prim, shared))| {
            let triangles = *triangles_of_each_shared
                .entry(shared)
                .or_insert_with(|| triangles_of_the_faces(&prim));
            (triangles, place, prim)
        })
        .collect();
    fewest_first.sort_by_key(|(triangles, place, _)| (*triangles, *place));

    let mut room = most_triangles.saturating_sub(triangle_count(drawing));
    let mut deformation_room =
        MOST_DEFORMATION_TEXELS.saturating_sub(deformation_texel_count(drawing));
    // What height maps add to second coordinates is counted once, with the first mesh they divide.
    let mut counts_the_divided =
        (drawing.meshes.iter()).any(|mesh| divides_second_coordinates(drawing, mesh));
    let mut drawn: Vec<(usize, DrawnMesh)> = Vec::new();
    for (triangles, place, prim) in fewest_first {
        let path = prim.path().to_string();
        let has_room_for_its_deformations = bound
            .deformation_texels_of_each_left_out
            .get(&path)
            .is_none_or(|texels| *texels <= deformation_room);
        if triangles <= room && has_room_for_its_deformations {
            let materials_before = drawing.materials.len();
            let textures_before = drawing.textures.len();
            let parts =
                drawn_parts_with_their_materials(stage, &prim, drawing, materials, decoded, bound)?;
            // The parts of a mesh share its deformations, and each has its own second coordinates.
            let of_its_geometry = parts.first().map_or(0, deformation_texels_of);
            let is_divided = (parts.iter()).any(|part| divides_second_coordinates(drawing, part));
            let added_by_height_maps = if is_divided && !counts_the_divided {
                MOST_TEXELS_OF_DIVIDED_SECOND_COORDINATES
            } else {
                0
            };
            let deformations = of_its_geometry
                + added_by_height_maps
                + parts
                    .iter()
                    .map(|part| second_coordinate_texels_of(drawing, part))
                    .sum::<usize>();
            // A see-through mesh drawn from both sides is laid out twice.
            let laid_out: usize = parts
                .iter()
                .map(|part| triangles_laid_out(drawing, part))
                .sum();
            if !parts.is_empty() && laid_out <= room && deformations <= deformation_room {
                room -= laid_out;
                deformation_room -= deformations;
                counts_the_divided |= is_divided;
                if let Some(instance) = instance_placing(stage, prim.path())? {
                    drawing.instance_of_mesh.insert(path, instance);
                }
                drawn.extend(parts.into_iter().map(|part| (place, part)));
                continue;
            }
            drawing.materials.truncate(materials_before);
            drawing.textures.truncate(textures_before);
            materials.forget_those_past(materials_before, textures_before);
            if parts.is_empty() {
                bound.meshes.remove(&path);
                continue;
            }
            bound
                .deformation_texels_of_each_left_out
                .insert(path.clone(), of_its_geometry);
        }
        bound.meshes.remove(&path);
        drawing.left_out_of_instances.meshes += 1;
        drawing.left_out_of_instances.triangles += triangles;
    }
    drawn.sort_by_key(|(place, _)| *place);
    drawing
        .meshes
        .extend(drawn.into_iter().map(|(_, mesh)| mesh));
    Ok(())
}

#[cfg(test)]
mod tests;
