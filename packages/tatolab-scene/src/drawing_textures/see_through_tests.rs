// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh whose blended material is partly transparent is drawn after the rest, so the colour
//! pass lays it over what shows through it.

use super::*;
use crate::scene_drawing::{DrawnMaterial, DrawnMesh};

fn a_mesh(path: &str, material: usize) -> DrawnMesh {
    DrawnMesh {
        path: path.to_owned(),
        world: Mat4d::translation([0.0, 0.0, 0.0]),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        texture_coordinates: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        material: Some(material),
        display_color: [0.5, 0.5, 0.5],
        double_sided: true,
        corner_points: Vec::new(),
        blend_shapes: None,
        skin: None,
    }
}

fn a_material(opacity: MaterialInput<f32>, opacity_threshold: f32) -> DrawnMaterial {
    DrawnMaterial {
        path: "/World/Looks/Surface".to_owned(),
        base_color: MaterialInput::Value([0.5, 0.5, 0.5]),
        opacity,
        opacity_threshold,
        metallic: MaterialInput::Value(0.0),
        roughness: MaterialInput::Value(0.5),
        emissive: MaterialInput::Value([0.0; 3]),
        normal: None,
        occlusion: None,
        texture_coordinates_primvar: "st".to_owned(),
    }
}

fn a_read() -> TextureRead {
    TextureRead {
        texture: 0,
        channel: TextureChannel::R,
        scale: [1.0; 4],
        bias: [0.0; 4],
        srgb: false,
        wrap: [TextureWrap::Repeat; 2],
    }
}

/// The lenses, a cut-out leaf, a textured veil and the frame, in that order on the stage.
fn glasses() -> SceneDrawing {
    SceneDrawing {
        meshes: vec![
            a_mesh("/World/Lenses", 0),
            a_mesh("/World/Leaf", 1),
            a_mesh("/World/Veil", 2),
            a_mesh("/World/Frame", 3),
        ],
        materials: vec![
            a_material(MaterialInput::Value(0.3), 0.0),
            a_material(MaterialInput::Value(0.3), 0.5),
            a_material(MaterialInput::Texture(a_read()), 0.0),
            a_material(MaterialInput::Value(1.0), 0.0),
        ],
        ..SceneDrawing::default()
    }
}

#[test]
fn a_partly_transparent_blended_mesh_is_drawn_after_the_opaque_ones_in_stage_order() {
    let textures = DrawingTextures::of(&glasses(), None, None);

    assert_eq!(
        textures.mesh_paths,
        [
            "/World/Leaf",
            "/World/Frame",
            "/World/Lenses",
            "/World/Veil"
        ]
    );
}

#[test]
fn each_corner_names_the_record_of_its_mesh_where_that_mesh_is_drawn() {
    let textures = DrawingTextures::of(&glasses(), None, None);

    let mesh_of_corner = |corner: usize| textures.vertices[corner * FLOATS_PER_CORNER + 3];
    assert_eq!(mesh_of_corner(0), 0.0, "the leaf, first");
    assert_eq!(mesh_of_corner(6), 2.0, "the lenses, after the frame");
    let lenses_material = texel(&textures.records, 2 * TEXELS_PER_MESH + 7)[0];
    assert_eq!(
        lenses_material, 0.0,
        "the lenses' record names their own material"
    );
}

#[test]
fn a_blended_mesh_driven_to_fully_opaque_is_drawn_in_stage_order_again() {
    let mut drawing = glasses();
    drawing.materials[0].opacity = MaterialInput::Value(1.0);

    let textures = DrawingTextures::of(&drawing, None, None);

    assert_eq!(
        textures.mesh_paths[..3],
        ["/World/Lenses", "/World/Leaf", "/World/Frame"]
    );
}

fn texel(texture: &FloatTexture, index: usize) -> [f32; 4] {
    std::array::from_fn(|component| texture.texels[index * 4 + component])
}
