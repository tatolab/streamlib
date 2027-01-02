// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing whose meshes moved, placed from the one before, is the drawing a layout of the moved
//! meshes makes: a see-through mesh's middle moves with it, the bounds take in where each mesh
//! stands now, and one posed anew holds its new pose. An instanced object's mesh is placed only by
//! laying the drawing out again.

use std::collections::HashMap;

use super::glowing_objects::FLOATS_PER_GLOWING_PART;
use super::tests::{a_material, a_triangle};
use super::*;
use crate::scene_drawing::{
    DrawnBlendShapes, DrawnLight, DrawnLightKind, DrawnMaterial, DrawnMesh, DrawnSkin,
    INFLUENCES_PER_POINT, MaterialShading,
};

/// Each mesh, light or camera of `worlds` moved there.
pub(super) fn placed_at(worlds: &HashMap<String, Mat4d>) -> PrimsMoved {
    PrimsMoved {
        worlds: worlds.clone(),
        ..PrimsMoved::default()
    }
}

/// A floor, a glass pane drawn see-through, and a dot added as an object drawn as copies, each
/// placed where `worlds` names it, else at the origin.
fn a_floor_a_pane_and_a_dot(worlds: &HashMap<String, Mat4d>) -> SceneDrawing {
    let placed = |mut mesh: DrawnMesh| {
        mesh.world = worlds.get(&mesh.path).copied().unwrap_or(Mat4d::IDENTITY);
        mesh
    };
    SceneDrawing {
        meshes: vec![
            placed(a_triangle("/World/Floor", None)),
            placed(a_triangle("/World/Pane", Some(0))),
            placed(a_triangle("/Added/Dot/Mesh", None)),
        ],
        materials: vec![a_material(MaterialInput::Value(0.5), 0.0)],
        instanced: vec!["/Added/Dot".to_owned()],
        ..SceneDrawing::default()
    }
}

#[test]
fn moved_meshes_are_placed_as_a_layout_of_them_where_they_stand_now() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([
        (
            "/World/Floor".to_owned(),
            Mat4d::translation([0.0, -1.0, 0.0]),
        ),
        (
            "/World/Pane".to_owned(),
            Mat4d::scale([2.0; 3]) * Mat4d::translation([3.0, 0.0, 4.0]),
        ),
    ]);

    let moved = first
        .with_prims_moved(&placed_at(&worlds))
        .expect("neither is instanced");

    assert_eq!(
        moved,
        DrawingTextures::of(&a_floor_a_pane_and_a_dot(&worlds), first.earlier_layout())
    );
    assert_ne!(moved.see_through[0].middle, first.see_through[0].middle);
}

/// Mental-revert: a see-through mesh bound to a Preview Surface translated to MaterialX keeps the
/// middle it had before the move in its Preview Surface copy, so see-through meshes crossing in
/// depth draw in the order of where they stood.
#[test]
fn a_moved_preview_surface_mesh_drawn_see_through_stands_where_a_layout_puts_it() {
    let with_a_preview_surface = |worlds: &HashMap<String, Mat4d>| {
        let mut drawing = a_floor_a_pane_and_a_dot(worlds);
        drawing.materials[0].shading = MaterialShading::PreviewSurfaceInMaterialX;
        drawing
    };
    let first = DrawingTextures::of(
        &with_a_preview_surface(&HashMap::new()),
        EarlierLayout::default(),
    );
    let the_panes_middle = |drawing: &DrawingTextures| {
        let of_a_material = |each: &&PreviewSurfaceCorners| each.material.is_some();
        let corners = drawing.preview_surface_corners.iter().find(of_a_material);
        corners.expect("the pane's material").corners.see_through[0].middle
    };
    let worlds = HashMap::from([(
        "/World/Pane".to_owned(),
        Mat4d::translation([3.0, 0.0, 4.0]),
    )]);

    let moved = first
        .with_prims_moved(&placed_at(&worlds))
        .expect("the pane moves with its prim");

    assert_eq!(
        moved.preview_surface_corners,
        DrawingTextures::of(&with_a_preview_surface(&worlds), first.earlier_layout())
            .preview_surface_corners
    );
    assert_ne!(the_panes_middle(&moved), the_panes_middle(&first));
}

#[test]
fn an_instanced_objects_mesh_is_placed_only_by_a_layout() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([(
        "/Added/Dot/Mesh".to_owned(),
        Mat4d::translation([1.0, 0.0, 0.0]),
    )]);

    assert_eq!(first.with_prims_moved(&placed_at(&worlds)), None);
}

/// A quarter turn about Z, then a move by `by`.
fn turned_and_moved(by: [f64; 3]) -> Mat4d {
    let turned = Mat4d::from([
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    turned * Mat4d::translation(by)
}

/// The floor skinned to two joints that stand at `joints`, and moved by two blend shapes weighed at
/// `weights`, its skeleton standing at `world`; a pane and a dot beside it, the dot skinned as it is.
fn a_posed_floor(world: Mat4d, joints: [Mat4d; 2], weights: [f32; 2]) -> SceneDrawing {
    let mut drawing = a_floor_a_pane_and_a_dot(&HashMap::new());
    let skin = DrawnSkin {
        skeleton: "/World/Skeleton".to_owned(),
        joint_indices: vec![[0; INFLUENCES_PER_POINT], [0, 1, 0, 0], [1, 7, 0, 0]].into(),
        joint_weights: vec![
            [1.0, 0.0, 0.0, 0.0],
            [0.25, 0.75, 0.0, 0.0],
            [0.5, 0.5, 0.0, 0.0],
        ]
        .into(),
        joint_transforms: joints.to_vec(),
    };
    for mesh in [0, 2] {
        drawing.meshes[mesh].corner_points = vec![0, 1, 2].into();
        drawing.meshes[mesh].skin = Some(skin.clone());
    }
    drawing.meshes[0].world = world;
    drawing.meshes[0].blend_shapes = Some(DrawnBlendShapes {
        names: vec!["Up".to_owned(), "Out".to_owned()],
        point_count: 3,
        offsets: vec![
            [0.0, 1.0, 0.0],
            [0.0; 3],
            [0.0, 2.0, 0.0],
            [0.0; 3],
            [3.0, 0.0, -1.0],
            [0.0; 3],
        ]
        .into(),
        normal_offsets: vec![[0.0; 3]; 6].into(),
        weights: weights.to_vec(),
    });
    drawing.geometry_generation = Some(3);
    drawing
}

/// Mental-revert: without its joints and weights written over those of the drawing before, a posed
/// mesh stays in its last pose; without its box found anew, what draws it only where it is, the
/// picture, its shadows and its copies, leaves it out once it walked out of the old one.
#[test]
fn a_posed_mesh_is_drawn_as_a_layout_of_its_pose_and_lies_within_its_box() {
    let still = [Mat4d::IDENTITY; 2];
    let joints = [
        turned_and_moved([4.0, 0.0, 0.0]),
        Mat4d::scale([2.0; 3]) * turned_and_moved([0.0, -3.0, 5.0]),
    ];
    let first = DrawingTextures::of(
        &a_posed_floor(Mat4d::IDENTITY, still, [0.0; 2]),
        EarlierLayout::default(),
    );
    let world = Mat4d::translation([0.0, 7.0, 0.0]);
    let after = a_posed_floor(world, joints, [0.5, -1.5]);
    let posed = |joints: &[Mat4d]| {
        ["/World/Floor", "/Added/Dot/Mesh"].map(|mesh| (mesh.to_owned(), joints.to_vec()))
    };
    let prims = PrimsMoved {
        worlds: HashMap::from([("/World/Floor".to_owned(), world)]),
        joints: HashMap::from(posed(&joints)),
        weights: HashMap::from([("/World/Floor".to_owned(), vec![0.5, -1.5])]),
        ..PrimsMoved::default()
    };

    let moved = first.with_prims_moved(&prims).expect("nothing else moved");

    assert_eq!(moved, DrawingTextures::of(&after, first.earlier_layout()));
    assert!(Arc::ptr_eq(&moved.vertices, &first.vertices));
    assert!(Arc::ptr_eq(&moved.deformations, &first.deformations));
    let shown = |textures: &DrawingTextures| textures.grids_shown().collect::<Vec<_>>();
    let (floor, dot) = (shown(&moved)[0], shown(&moved)[1]);
    assert_eq!(
        (floor.1, dot.1),
        (ShownWhere::InItsBox, ShownWhere::Nowhere)
    );
    assert!(floor.2 != shown(&first)[0].2 && floor.2 != 0);
    assert_ne!(dot.2, shown(&first)[1].2);
    assert_eq!(shown(&moved)[2], shown(&first)[2], "the pane");

    // Each point as the vertex stage takes it: by its blend shapes, then its joints, one past the
    // mesh's as its last, then where the skeleton stands.
    let mesh = &after.meshes[0];
    let (skin, shapes) = (
        mesh.skin.as_ref().unwrap(),
        mesh.blend_shapes.as_ref().unwrap(),
    );
    for point in 0..3 {
        let mut at = mesh.positions[point];
        for (shape, weight) in shapes.weights.iter().enumerate() {
            let offset = shapes.offsets[shape * 3 + point];
            at = std::array::from_fn(|axis| at[axis] + weight * offset[axis]);
        }
        let mut landed = [0.0; 3];
        for (joint, share) in skin.joint_indices[point]
            .iter()
            .zip(skin.joint_weights[point])
        {
            let by = joints[(*joint as usize).min(1)];
            let to: [f64; 3] = by.transform(at.map(f64::from).into()).into();
            landed = std::array::from_fn(|axis| landed[axis] + f64::from(share) * to[axis]);
        }
        let landed: [f64; 3] = world.transform(landed.into()).into();
        let [x, y, z, wide, high, deep] = floor.3;
        for (at, (middle, half)) in landed.into_iter().zip([(x, wide), (y, high), (z, deep)]) {
            assert!(
                (at - middle).abs() <= half + 1e-6,
                "{landed:?} is not in {:?}",
                floor.3
            );
        }
    }

    // Another number of joints or weights is another mesh's.
    let one_joint = PrimsMoved {
        joints: HashMap::from(posed(&joints[..1])),
        ..PrimsMoved::default()
    };
    assert_eq!(first.with_prims_moved(&one_joint), None);
}

/// Mental-revert: without the camera's move here, dragging a camera lays the whole drawing out
/// again for each step of the drag.
#[test]
fn a_moved_camera_is_placed_unless_a_face_anchor_stands_where_the_first_sees_the_face() {
    let with_two_cameras = |second: Mat4d, holds_a_face_anchor: bool| SceneDrawing {
        cameras: [("/World/A", Mat4d::IDENTITY), ("/World/B", second)]
            .map(|(path, world)| DrawnCamera {
                path: path.to_owned(),
                world,
                orthographic: false,
                focal_length: 50.0,
                horizontal_aperture: 36.0,
                vertical_aperture: 24.0,
                clipping_range: [0.1, 1000.0],
                f_stop: 0.0,
                focus_distance: 0.0,
            })
            .to_vec(),
        holds_a_face_anchor,
        ..a_floor_a_pane_and_a_dot(&HashMap::new())
    };
    let first = |holds_a_face_anchor| {
        DrawingTextures::of(
            &with_two_cameras(Mat4d::IDENTITY, holds_a_face_anchor),
            EarlierLayout::default(),
        )
    };
    let place = Mat4d::translation([3.0, 0.0, 4.0]);
    let moving = |path: &str| HashMap::from([(path.to_owned(), place)]);

    let plain = first(false);
    let moved = plain.with_prims_moved(&placed_at(&moving("/World/B")));
    assert_eq!(
        moved,
        Some(DrawingTextures::of(
            &with_two_cameras(place, false),
            plain.earlier_layout()
        ))
    );
    assert!(
        plain
            .with_prims_moved(&placed_at(&moving("/World/A")))
            .is_some()
    );
    let with_a_face = first(true);
    assert!(
        with_a_face
            .with_prims_moved(&placed_at(&moving("/World/B")))
            .is_some()
    );
    assert_eq!(
        with_a_face.with_prims_moved(&placed_at(&moving("/World/A"))),
        None
    );
}

#[test]
fn a_mesh_is_shown_in_its_box_where_it_stands_now_and_an_instanced_objects_nowhere() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([(
        "/World/Floor".to_owned(),
        Mat4d::translation([0.0, -5.0, 0.0]),
    )]);

    let moved = first
        .with_prims_moved(&placed_at(&worlds))
        .expect("it is not instanced");

    let shown = |textures: &DrawingTextures| textures.grids_shown().collect::<Vec<_>>();
    let [floor, dot, pane] = shown(&first)[..] else {
        panic!("three meshes, the see-through one last");
    };
    assert_eq!([floor.0, dot.0, pane.0], [0, 3, 6]);
    assert_eq!(
        [floor.1, dot.1, pane.1],
        [
            ShownWhere::InItsBox,
            ShownWhere::Nowhere,
            ShownWhere::InItsBox
        ]
    );
    assert_eq!(shown(&moved)[0].3[1], floor.3[1] - 5.0);
    assert_eq!(shown(&moved)[2], pane);
}

/// Mental-revert: without the look at what each light stands on, a light dragged onto a glowing
/// screen adds its light to the screen's own, and one dragged off leaves the screen lighting
/// nothing. Laid out again for it, a large scene stops for as long as that takes.
#[test]
fn a_moved_light_is_placed_as_it_comes_to_stand_on_a_glow_and_leaves_one() {
    let lit_from = |light: Mat4d, screen: Mat4d| {
        let mut glowing = a_material(MaterialInput::Value(1.0), 0.0);
        glowing.emissive = MaterialInput::Value([2.0; 3]);
        let mut mesh = a_triangle("/World/Screen", Some(0));
        mesh.world = screen;
        SceneDrawing {
            meshes: vec![mesh],
            materials: vec![glowing],
            lights: vec![DrawnLight {
                path: "/World/Light".to_owned(),
                kind: DrawnLightKind::Rect {
                    width: 1.0,
                    height: 1.0,
                },
                // Facing +Z, as the screen does.
                world: Mat4d::rotation_y(std::f64::consts::PI) * light,
                color: [1.0; 3],
                intensity: 3.0,
                cone_angle_degrees: None,
                cone_softness: 0.0,
                casts_shadow: true,
                shadow_softness: 1.0,
                mirrored: 1.0,
                texture: None,
            }],
            ..SceneDrawing::default()
        }
    };
    let laid_out = |drawing: &SceneDrawing| DrawingTextures::of(drawing, EarlierLayout::default());
    let at = |x: f64| Mat4d::translation([x, 0.3, 0.01]);
    let there = Mat4d::translation([5.0, 0.0, 0.0]);
    let moving = |to: &SceneDrawing| {
        HashMap::from([
            ("/World/Light".to_owned(), to.lights[0].world),
            ("/World/Screen".to_owned(), to.meshes[0].world),
        ])
    };
    let placed = |from: &SceneDrawing, to: &SceneDrawing| {
        let placed = laid_out(from).with_prims_moved(&placed_at(&moving(to)))?;
        // Each drawing laid out alone numbers its vertices anew.
        let mut again = laid_out(to);
        again.vertices = Arc::clone(&placed.vertices);
        again.deformations = Arc::clone(&placed.deformations);
        assert_eq!(placed, again);
        Some(placed.floats_of_the_glowing_parts().len() / FLOATS_PER_GLOWING_PART)
    };
    let off = lit_from(at(3.0), Mat4d::IDENTITY);
    let on = lit_from(at(0.3), Mat4d::IDENTITY);

    // A light stands on a hidden screen no more, and again once it shows.
    let hiding = |is_hidden| PrimsMoved {
        hidden: HashMap::from([("/World/Screen".to_owned(), is_hidden)]),
        ..PrimsMoved::default()
    };
    let stood_on = laid_out(&on);
    let hidden = stood_on.with_prims_moved(&hiding(true)).unwrap();
    assert_ne!(hidden.lights_on_glows, stood_on.lights_on_glows);
    assert_eq!(hidden.with_prims_moved(&hiding(false)), Some(stood_on));

    let glow_stood_on = |drawing: &SceneDrawing| {
        let textures = laid_out(drawing);
        let texel = textures.first_light_texel + light_records::TEXEL_OF_THE_IMAGE_OR_GLOW;
        <[f32; 4]>::try_from(&textures.records.texels[texel * 4..][..4]).expect("four floats")
    };
    assert_eq!(glow_stood_on(&off), [0.0; 4]);
    assert_eq!(glow_stood_on(&on), [0.0, 1.5, 0.0, 1.0]);
    let (told, left_to_the_light) = (Some(1), Some(0));
    assert_eq!(placed(&off, &lit_from(at(4.0), Mat4d::IDENTITY)), told);
    assert_eq!(
        placed(&on, &lit_from(at(5.3), there)),
        left_to_the_light,
        "both move together"
    );
    assert_eq!(placed(&off, &on), left_to_the_light);
    assert_eq!(placed(&on, &off), told);
    assert_eq!(
        placed(&on, &lit_from(at(0.3), there)),
        told,
        "the screen moves from under it"
    );
    assert_eq!(
        placed(
            &off,
            &lit_from(Mat4d::scale([2.0; 3]) * at(3.0), Mat4d::IDENTITY)
        ),
        None,
        "its size is what its brightness was worked out from"
    );
}

/// Mental-revert: with the glows found again only for a light that moves, a screen's light made wider,
/// brighter or dark leaves the screen as bright as before, or dark with no light of its own.
#[test]
fn a_light_that_shines_otherwise_stands_on_a_glow_as_a_layout_has_it() {
    let glowing = DrawnMaterial {
        emissive: MaterialInput::Value([2.0; 3]),
        ..a_material(MaterialInput::Value(1.0), 0.0)
    };
    let lit_by = |width: f32, intensity: f32| SceneDrawing {
        meshes: vec![a_triangle("/World/Screen", Some(0))],
        materials: vec![glowing.clone()],
        lights: vec![DrawnLight {
            path: "/World/Light".to_owned(),
            kind: DrawnLightKind::Rect { width, height: 1.0 },
            world: Mat4d::rotation_y(std::f64::consts::PI) * Mat4d::translation([0.9, 0.3, 0.01]),
            color: [1.0, 0.5, 0.5],
            intensity,
            cone_angle_degrees: None,
            cone_softness: 0.0,
            casts_shadow: true,
            shadow_softness: 1.0,
            mirrored: 1.0,
            texture: None,
        }],
        ..SceneDrawing::default()
    };
    let laid_out = |drawing: &SceneDrawing| DrawingTextures::of(drawing, EarlierLayout::default());
    let mut drawn = laid_out(&lit_by(0.1, 3.0));
    let mut stood_on = Vec::new();
    for (width, intensity) in [(2.0, 3.0), (2.0, 6.0), (2.0, 0.0), (2.0, 1.0), (0.1, 1.0)] {
        let wanted = lit_by(width, intensity);
        let light = wanted.lights[0].clone();
        drawn = drawn
            .with_prims_moved(&PrimsMoved {
                shining: HashMap::from([(
                    light.path.clone(),
                    LightShining {
                        light,
                        is_hidden: false,
                    },
                )]),
                ..PrimsMoved::default()
            })
            .unwrap();
        let mut again = laid_out(&wanted);
        again.vertices = Arc::clone(&drawn.vertices);
        again.deformations = Arc::clone(&drawn.deformations);
        assert_eq!(drawn, again, "{width} wide, {intensity} bright");
        stood_on.push(drawn.lights_on_glows.has_one_on(0));
    }
    assert_eq!(stood_on, [true, true, false, true, false]);
}

/// Mental-revert: told by the first glowing surface the light lies over instead of the nearest, a
/// sign in front of lit windows is mirrored as a black hole, as its light and its picture each
/// leave its reflection to the other.
#[test]
fn a_light_over_two_glows_shines_as_the_one_it_is_nearest_to() {
    let glowing = |color: [f32; 3]| DrawnMaterial {
        emissive: MaterialInput::Value(color),
        ..a_material(MaterialInput::Value(1.0), 0.0)
    };
    let placed_at = |path: &str, material: usize, z: f64| {
        let mut mesh = a_triangle(path, Some(material));
        mesh.world = Mat4d::translation([0.0, 0.0, z]);
        mesh
    };
    let stood_on = |meshes: Vec<DrawnMesh>| {
        let drawing = SceneDrawing {
            meshes,
            materials: vec![glowing([2.0; 3]), glowing([6.0; 3])],
            lights: vec![DrawnLight {
                path: "/World/Light".to_owned(),
                kind: DrawnLightKind::Rect {
                    width: 1.0,
                    height: 1.0,
                },
                world: Mat4d::rotation_y(std::f64::consts::PI)
                    * Mat4d::translation([0.3, 0.3, 0.01]),
                color: [1.0; 3],
                intensity: 3.0,
                cone_angle_degrees: None,
                cone_softness: 0.0,
                casts_shadow: true,
                shadow_softness: 1.0,
                mirrored: 1.0,
                texture: None,
            }],
            ..SceneDrawing::default()
        };
        let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
        let texel = textures.first_light_texel + light_records::TEXEL_OF_THE_IMAGE_OR_GLOW;
        <[f32; 4]>::try_from(&textures.records.texels[texel * 4..][..4]).expect("four floats")
    };
    let (windows, sign) = (
        placed_at("/World/Windows", 0, -0.05),
        placed_at("/World/Sign", 1, 0.0),
    );
    assert_eq!(
        stood_on(vec![windows.clone(), sign.clone()]),
        [0.0, 0.5, 0.0, 2.0]
    );
    assert_eq!(stood_on(vec![sign, windows]), [0.0, 0.5, 0.0, 2.0]);
}

/// Mental-revert: without the hidden mesh passed over by each of these, what an edit hides keeps
/// its light, holds the light standing on it, and has the bounds and shadows reach where it was.
#[test]
fn a_hidden_mesh_is_left_out_of_everything_a_layout_without_it_leaves_it_out_of() {
    let mut glowing = a_material(MaterialInput::Value(1.0), 0.0);
    glowing.emissive = MaterialInput::Value([2.0; 3]);
    let mut screen = a_triangle("/World/Screen", Some(0));
    screen.world = Mat4d::translation([9.0, 0.0, 0.0]);
    let with_the_screen = SceneDrawing {
        meshes: vec![a_triangle("/World/Floor", None), screen],
        materials: vec![glowing],
        ..SceneDrawing::default()
    };
    let mut without = with_the_screen.clone();
    without.meshes.pop();
    let first = DrawingTextures::of(&with_the_screen, EarlierLayout::default());
    let without = DrawingTextures::of(&without, EarlierLayout::default());
    let hiding = |is_hidden| PrimsMoved {
        hidden: HashMap::from([("/World/Screen".to_owned(), is_hidden)]),
        ..PrimsMoved::default()
    };

    let hidden = first.with_prims_moved(&hiding(true)).unwrap();

    let spheres = |textures: &DrawingTextures| textures.mesh_spheres().collect::<Vec<_>>();
    assert_eq!(hidden.bounds, without.bounds);
    assert_eq!(spheres(&hidden), spheres(&without));
    assert!(!first.floats_of_the_glowing_parts().is_empty());
    assert!(hidden.floats_of_the_glowing_parts().is_empty());
    let shown = |textures: &DrawingTextures| -> Vec<_> {
        textures.grids_shown().map(|(_, shown, ..)| shown).collect()
    };
    assert_eq!(shown(&hidden), [ShownWhere::InItsBox, ShownWhere::Nowhere]);
    let in_a_draw_of_copies = |textures: &DrawingTextures, record: usize| {
        textures.records.texels[(record * TEXELS_PER_MESH + 10) * 4 + 3]
            > textures.instanced.len() as f32
    };
    assert!(!in_a_draw_of_copies(&hidden, 0) && in_a_draw_of_copies(&hidden, 1));
    assert!(Arc::ptr_eq(&hidden.vertices, &first.vertices));

    // Moved while it is hidden, it is shown where it was moved to.
    let there = HashMap::from([("/World/Screen".to_owned(), Mat4d::IDENTITY)]);
    let moved = hidden.with_prims_moved(&placed_at(&there)).unwrap();
    assert_eq!(moved.bounds, without.bounds);
    assert_eq!(
        moved.with_prims_moved(&hiding(false)),
        first.with_prims_moved(&placed_at(&there))
    );
    assert_eq!(hidden.with_prims_moved(&hiding(false)), Some(first));
}

#[test]
fn an_instanced_objects_mesh_is_hidden_only_by_a_layout() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let hidden = PrimsMoved {
        hidden: HashMap::from([("/Added/Dot/Mesh".to_owned(), true)]),
        ..PrimsMoved::default()
    };
    assert_eq!(first.with_prims_moved(&hidden), None);
}

#[test]
fn a_hidden_light_gives_off_nothing_and_casts_no_shadow_until_it_is_shown() {
    let light = |path: &str| DrawnLight {
        path: path.to_owned(),
        kind: DrawnLightKind::Sphere { radius: 0.5 },
        world: Mat4d::IDENTITY,
        color: [1.0; 3],
        intensity: 3.0,
        cone_angle_degrees: None,
        cone_softness: 0.0,
        casts_shadow: true,
        shadow_softness: 0.25,
        mirrored: 1.0,
        texture: None,
    };
    let drawing = SceneDrawing {
        lights: vec![light("/World/A"), light("/World/B")],
        ..SceneDrawing::default()
    };
    let first = DrawingTextures::of(&drawing, EarlierLayout::default());
    let hiding = |paths: &[&str], is_hidden| PrimsMoved {
        hidden: (paths.iter())
            .map(|path| ((*path).to_owned(), is_hidden))
            .collect(),
        ..PrimsMoved::default()
    };

    let hidden = first
        .with_prims_moved(&hiding(&["/World/B"], true))
        .unwrap();

    let told = |textures: &DrawingTextures, light: usize| {
        let at = (textures.first_light_texel + light * TEXELS_PER_LIGHT) * 4;
        // Its intensity, and how soft its shadow is, below 0 for none.
        [at + 1, at + 3 * 4 + 3].map(|float| textures.records.texels[float])
    };
    assert_eq!(
        [told(&hidden, 0), told(&hidden, 1)],
        [[3.0, 0.25], [0.0, -1.0]]
    );
    assert_eq!(hidden.hidden_lights(), ["/World/B"]);
    let there = HashMap::from([("/World/B".to_owned(), Mat4d::translation([1.0, 0.0, 0.0]))]);
    let moved = hidden.with_prims_moved(&placed_at(&there)).unwrap();
    assert_eq!(told(&moved, 1), [0.0, -1.0], "moved while hidden");
    assert_eq!(
        hidden.with_prims_moved(&hiding(&["/World/B"], false)),
        Some(first.clone())
    );
    // A scene without a light is lit from the eye, which a layout alone does.
    assert_eq!(
        first.with_prims_moved(&hiding(&["/World/A", "/World/B"], true)),
        None
    );
    assert_eq!(hidden.with_prims_moved(&hiding(&["/World/A"], true)), None);
}

#[test]
fn a_mesh_or_light_shown_that_was_hidden_as_the_drawing_was_laid_out_takes_a_layout() {
    let without_faces = "/World/Empty".to_owned();
    let drawing = SceneDrawing {
        drawn_as_nothing: [without_faces.clone()].into(),
        ..a_floor_a_pane_and_a_dot(&HashMap::new())
    };
    let first = DrawingTextures::of(&drawing, EarlierLayout::default());
    let saying = |path: &str, is_hidden| PrimsMoved {
        hidden: HashMap::from([(path.to_owned(), is_hidden)]),
        ..PrimsMoved::default()
    };
    assert_eq!(first.with_prims_moved(&saying("/World/Lamp", false)), None);
    for (path, is_hidden) in [(&*without_faces, false), ("/World/Lamp", true)] {
        let placed = first.with_prims_moved(&saying(path, is_hidden));
        assert_eq!(placed.as_ref(), Some(&first), "{path}");
    }
}
