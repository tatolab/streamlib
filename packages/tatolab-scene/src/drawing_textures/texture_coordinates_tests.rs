// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a material's textures are read reaches the records, and the second set of texture
//! coordinates a few meshes have reaches the deformations texture, whose corners the vertex stage
//! finds by their place in the vertex buffer.

use std::sync::Arc;

use super::displaced_surfaces::MOST_DISPLACED_TRIANGLES;
use super::tests::{a_drawing, a_read_of, texel};
use super::{
    DrawingTextures, EarlierLayout, TEXELS_PER_MATERIAL_INPUT, TEXELS_PER_MESH,
    deformation_texel_count,
};
use crate::scene_drawing::{
    DrawnMaterialX, MaterialInput, MaterialShading, SceneDrawing, SurfaceHeights, TextureChannel,
    TextureCoordinatesRead, TexturePlacement,
};

const PLACED: TexturePlacement = TexturePlacement {
    across: [2.0, -0.5],
    up: [0.25, 3.0],
    moved: [0.125, -1.0],
};

const SECOND: [[f32; 2]; 3] = [[0.5, 0.25], [0.75, 0.25], [0.5, 1.0]];

/// `a_drawing` with two of its triangle, the second of which reads its roughness at a second set of
/// coordinates.
fn of_two_sets() -> SceneDrawing {
    let mut drawing = a_drawing();
    let mut second = drawing.meshes[0].clone();
    second.path = "/World/Second".to_owned();
    second.second_texture_coordinates = Some(SECOND.into());
    second.material = Some(1);
    let mut material = drawing.materials[0].clone();
    material.second_texture_coordinates_primvar = Some("st1".to_owned());
    let mut roughness = a_read_of(1, TextureChannel::G);
    roughness.coordinates = TextureCoordinatesRead {
        of_the_second_set: true,
        placement: Some(PLACED),
    };
    material.roughness = MaterialInput::Texture(roughness);
    drawing.materials.push(material);
    drawing.meshes.push(second);
    drawing
}

/// The second coordinates of each corner of the mesh drawn at `index`, found as the vertex stage
/// finds them.
fn second_coordinates_read(textures: &DrawingTextures, index: usize) -> Vec<[f32; 2]> {
    let [_, _, first, first_corner] = texel(&textures.records, index * TEXELS_PER_MESH + 12);
    let corners = &textures.vertices.grids[index].corners;
    corners
        .clone()
        .map(|corner| {
            let within = corner - first_corner as usize;
            let two = texel(
                &textures.deformations.texture,
                first as usize - 1 + within / 2,
            );
            if within.is_multiple_of(2) {
                [two[0], two[1]]
            } else {
                [two[2], two[3]]
            }
        })
        .collect()
}

#[test]
fn a_texture_read_says_at_which_set_it_is_read_and_how_that_is_placed() {
    let mut drawing = of_two_sets();
    let mut placed = a_read_of(1, TextureChannel::Rgb);
    placed.coordinates.placement = Some(PLACED);
    drawing.materials[1].base_color = MaterialInput::Texture(placed);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let input = |material: usize, input: usize| {
        textures.first_material_texel
            + material * super::TEXELS_PER_MATERIAL
            + 1
            + input * TEXELS_PER_MATERIAL_INPUT
    };
    let as_it_is = input(0, 0);
    assert_eq!(texel(&textures.records, as_it_is + 1), [1.0, 0.0, 0.0, 0.0]);
    for (at, read_at) in [(input(1, 0), 1.0), (input(1, 3), 2.0)] {
        assert_eq!(
            texel(&textures.records, at + 1),
            [1.0, read_at, 0.125, -1.0]
        );
        assert_eq!(texel(&textures.records, at + 5), [2.0, -0.5, 0.25, 3.0]);
    }
}

#[test]
fn a_mesh_reading_a_second_set_finds_each_corners_own_and_another_has_none() {
    let drawing = of_two_sets();

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(texel(&textures.records, 12)[2..], [0.0, 0.0]);
    assert_eq!(second_coordinates_read(&textures, 1), SECOND);
    assert_eq!(deformation_texel_count(&drawing), 2);
}

#[test]
fn a_mesh_laid_out_twice_has_its_second_coordinates_twice() {
    let mut drawing = of_two_sets();
    drawing.materials[1].opacity = MaterialInput::Value(0.5);
    drawing.materials[1].opacity_threshold = 0.0;

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(
        second_coordinates_read(&textures, 1),
        [SECOND, SECOND].concat()
    );
    assert_eq!(deformation_texel_count(&drawing), 3);
}

#[test]
fn an_earlier_deformations_texture_is_kept_only_while_it_holds_the_same_second_coordinates() {
    let mut drawing = of_two_sets();
    drawing.geometry_generation = Some(1);
    let laid_out_after = |first: &DrawingTextures, drawing: &SceneDrawing| {
        let earlier = EarlierLayout {
            vertices: Some(Arc::clone(&first.vertices)),
            deformations: Some(Arc::clone(&first.deformations)),
        };
        DrawingTextures::of(drawing, earlier)
    };
    let first = DrawingTextures::of(&drawing, EarlierLayout::default());

    let again = laid_out_after(&first, &drawing);
    assert!(Arc::ptr_eq(&first.deformations, &again.deformations));

    // Another material's, as a look picked for it reads another primvar.
    drawing.materials[1].second_texture_coordinates_primvar = Some("st2".to_owned());
    drawing.meshes[1].second_texture_coordinates = Some([[0.0, 0.5]; 3].into());
    let of_another = laid_out_after(&first, &drawing);
    assert_ne!(
        first.deformations.generation,
        of_another.deformations.generation
    );
    assert_eq!(second_coordinates_read(&of_another, 1), [[0.0, 0.5]; 3]);
}

/// Fail-without-fix: no room is kept for the corners a document's heights add, as the material's
/// Preview Surface has none.
#[test]
fn a_documents_heights_count_the_corners_they_may_add_to_the_second_coordinates() {
    let mut drawing = of_two_sets();
    drawing.materials[1].shading = MaterialShading::MaterialXDocument(Box::new(DrawnMaterialX {
        document: "looks.mtlx".to_owned(),
        material: None,
        images: Vec::new(),
        reflected_roughness: None,
        heights: Some(SurfaceHeights {
            texture: 1,
            channel: TextureChannel::R,
            scale: 0.05,
            bias: 0.0,
            tiling: [1.0; 2],
            offset: [0.0; 2],
        }),
        given: Vec::new(),
    }));

    assert_eq!(
        deformation_texel_count(&drawing),
        2 + MOST_DISPLACED_TRIANGLES * 3 / 2
    );
}
