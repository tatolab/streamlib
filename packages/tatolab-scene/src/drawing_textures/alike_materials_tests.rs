// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The materials of a drawing drawn alike are taken as one, those told apart left out.

use super::tests::{a_material, a_triangle};
use crate::scene_drawing::{DrawnMaterial, MaterialInput, SceneDrawing};

fn a_scene_of_props(roughnesses: [f32; 4]) -> SceneDrawing {
    SceneDrawing {
        materials: roughnesses
            .iter()
            .enumerate()
            .map(|(index, roughness)| DrawnMaterial {
                path: format!("/World/Prop{index}/Paint"),
                roughness: MaterialInput::Value(*roughness),
                ..a_material(MaterialInput::Value(1.0), 0.0)
            })
            .collect(),
        meshes: (0..4)
            .map(|index| a_triangle(&format!("/World/Prop{index}/Shell"), Some(index)))
            .chain([a_triangle("/World/Bare", None)])
            .collect(),
        ..SceneDrawing::default()
    }
}

fn bound(drawing: &SceneDrawing) -> Vec<Option<&str>> {
    drawing
        .meshes
        .iter()
        .map(|mesh| Some(drawing.materials[mesh.material?].path.as_str()))
        .collect()
}

#[test]
fn a_prop_brought_in_many_times_is_drawn_with_one_material() {
    let mut drawing = a_scene_of_props([0.5, 0.2, 0.5, 0.5]);

    drawing.take_the_materials_drawn_alike_as_one(&[]);

    let (first, other) = (Some("/World/Prop0/Paint"), Some("/World/Prop1/Paint"));
    assert_eq!(bound(&drawing), [first, other, first, first, None]);
    assert_eq!(drawing.materials.len(), 2);
}

#[test]
fn a_material_told_apart_stays_its_own_whichever_comes_first() {
    for told_apart in [0, 2] {
        let mut drawing = a_scene_of_props([0.5; 4]);
        let path = format!("/World/Prop{told_apart}/Paint");

        drawing.take_the_materials_drawn_alike_as_one(std::slice::from_ref(&path));

        let of_the_rest = format!("/World/Prop{}/Paint", if told_apart == 0 { 1 } else { 0 });
        let expected: Vec<_> = (0..4)
            .map(|index| {
                Some(if index == told_apart {
                    path.as_str()
                } else {
                    of_the_rest.as_str()
                })
            })
            .chain([None])
            .collect();
        assert_eq!(bound(&drawing), expected);
    }
}
