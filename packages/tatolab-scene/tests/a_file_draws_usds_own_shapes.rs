// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage hands a renderer the `Sphere`, `Cube`, `Cylinder`, `Cone`, `Capsule` and
//! `Plane` prims of a file as meshes, as large and as placed as USD's schema has them, each with
//! its material.

use std::f32::consts::PI;
use std::path::Path;

use _native::scene_drawing::{DrawnMesh, SceneDrawing};
use _native::scene_stage::SceneStage;

fn opened(usda: &str, folder: &Path) -> SceneStage {
    let source = folder.join("shapes.usda");
    std::fs::write(&source, usda).unwrap();
    SceneStage::open(&source, "", &folder.join("scratch")).unwrap()
}

fn drawn(usda: &str) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    opened(usda, folder.path()).drawing().unwrap()
}

/// The one mesh a stage holding a `shape` with `attributes` draws.
fn the_mesh_of(shape: &str, attributes: &str) -> DrawnMesh {
    let drawing = drawn(&format!(
        "#usda 1.0\ndef {shape} \"Shape\"\n{{\n{attributes}\n}}\n"
    ));
    let [mesh] = drawing.meshes.as_slice() else {
        panic!("one mesh of a {shape}: {:?}", drawing.meshes);
    };
    mesh.clone()
}

fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The volume inside `mesh`, which is its shape's own only where it is closed and every triangle
/// is wound counter-clockwise from outside.
fn volume_of(mesh: &DrawnMesh) -> f32 {
    let (triangles, _) = mesh.positions.as_chunks::<3>();
    triangles
        .iter()
        .map(|&[a, b, c]| dot(a, cross(b, c)) / 6.0)
        .sum()
}

/// How far `mesh` reaches along each axis: its least, then its most.
fn reach_of(mesh: &DrawnMesh) -> [[f32; 3]; 2] {
    let along = |axis: usize, pick: fn(f32, f32) -> f32| {
        mesh.positions
            .iter()
            .map(|point| point[axis])
            .reduce(pick)
            .unwrap()
    };
    [
        [0, 1, 2].map(|axis| along(axis, f32::min)),
        [0, 1, 2].map(|axis| along(axis, f32::max)),
    ]
}

#[track_caller]
fn assert_reaches(mesh: &DrawnMesh, half: [f32; 3]) {
    let [least, most] = reach_of(mesh);
    for axis in 0..3 {
        assert!(
            (least[axis] + half[axis]).abs() < 1e-5 && (most[axis] - half[axis]).abs() < 1e-5,
            "reaches {least:?} to {most:?}, not {half:?} each way"
        );
    }
}

/// The sizes are USD's defaults; a round shape drawn by flat sides holds a little less than it.
#[test]
fn each_shape_that_authors_no_size_is_closed_and_as_large_as_usd_defaults_it() {
    for (shape, half, volume) in [
        ("Sphere", [1.0, 1.0, 1.0], 4.0 / 3.0 * PI),
        ("Cube", [1.0, 1.0, 1.0], 8.0),
        ("Cylinder", [1.0, 1.0, 1.0], 2.0 * PI),
        ("Cone", [1.0, 1.0, 1.0], 2.0 / 3.0 * PI),
        ("Capsule", [0.5, 0.5, 1.0], PI / 4.0 + PI / 6.0),
    ] {
        let mesh = the_mesh_of(shape, "");

        assert_reaches(&mesh, half);
        let held = volume_of(&mesh) / volume;
        assert!(
            (0.985..1.0001).contains(&held),
            "{shape} holds {held} of it"
        );
        assert!(!mesh.double_sided, "{shape}");
    }
}

#[test]
fn every_corner_faces_out_and_has_a_place_on_a_picture_that_is_not_mirrored() {
    for shape in ["Sphere", "Cube", "Cylinder", "Cone", "Capsule", "Plane"] {
        for axis in ["X", "Y", "Z"] {
            let mesh = the_mesh_of(shape, &format!("uniform token axis = \"{axis}\""));
            let (triangles, _) = mesh.positions.as_chunks::<3>();
            let (normals, _) = mesh.normals.as_chunks::<3>();
            let (places, _) = mesh.texture_coordinates.as_chunks::<3>();
            for ((&[a, b, c], normals), &[s, t, r]) in triangles.iter().zip(normals).zip(places) {
                let faces = cross(minus(b, a), minus(c, a));
                for &normal in normals {
                    assert!(
                        (dot(normal, normal) - 1.0).abs() < 1e-5,
                        "{shape}: {normal:?}"
                    );
                    assert!(
                        dot(faces, normal) > 0.9 * dot(faces, faces).sqrt(),
                        "{shape} along {axis}: {normal:?} on {a:?} {b:?} {c:?}"
                    );
                }
                let turned = (t[0] - s[0]) * (r[1] - s[1]) - (t[1] - s[1]) * (r[0] - s[0]);
                assert!(turned > 0.0, "{shape} along {axis}: {s:?} {t:?} {r:?}");
                for place in [s, t, r].as_flattened() {
                    assert!((-1e-6..=1.000_001).contains(place), "{shape}: {place}");
                }
            }
        }
    }
}

#[test]
fn a_shape_is_as_large_as_it_authors_along_the_axis_it_names() {
    for (axis, half) in [
        ("X", [3.0, 0.5, 0.5]),
        ("Y", [0.5, 3.0, 0.5]),
        ("Z", [0.5, 0.5, 3.0]),
    ] {
        for shape in ["Cylinder", "Cone"] {
            let sized =
                format!("uniform token axis = \"{axis}\"\ndouble radius = 0.5\ndouble height = 6");
            assert_reaches(&the_mesh_of(shape, &sized), half);
        }
        // A capsule's height leaves out its round ends.
        let sized =
            format!("uniform token axis = \"{axis}\"\ndouble radius = 0.5\ndouble height = 5");
        assert_reaches(&the_mesh_of("Capsule", &sized), half);
    }
    assert_reaches(&the_mesh_of("Sphere", "double radius = 0.25"), [0.25; 3]);
    assert_reaches(&the_mesh_of("Cube", "double size = 3"), [1.5; 3]);
}

#[test]
fn a_cone_comes_to_its_point_at_the_far_end_of_its_axis() {
    let cone = the_mesh_of("Cone", "uniform token axis = \"Y\"\ndouble height = 4");

    for point in cone.positions.iter().filter(|point| point[1] > 0.0) {
        assert_eq!(*point, [0.0, 2.0, 0.0]);
    }
}

/// USD lays a plane's width along X, or along Z where it faces X, and its length along Y, or along
/// Z where it faces Y.
#[test]
fn a_plane_faces_its_axis_and_is_drawn_from_both_sides_unless_it_says() {
    for (axis, half, normal) in [
        ("X", [0.0, 3.0, 1.0], [1.0, 0.0, 0.0]),
        ("Y", [1.0, 0.0, 3.0], [0.0, 1.0, 0.0]),
        ("Z", [1.0, 3.0, 0.0], [0.0, 0.0, 1.0]),
    ] {
        let sized = format!("uniform token axis = \"{axis}\"\ndouble width = 2\ndouble length = 6");
        let plane = the_mesh_of("Plane", &sized);

        assert_reaches(&plane, half);
        assert_eq!(*plane.normals, vec![normal; 6]);
        assert!(plane.double_sided);
    }
    assert!(!the_mesh_of("Plane", "uniform bool doubleSided = 0").double_sided);
}

/// Seen from ahead of it with Y up, a picture on a plane or a cube's side is upright, its width
/// along the width; on a floor, its top is away along -Z.
#[test]
fn a_picture_on_a_flat_face_stands_upright_where_y_is_up() {
    let corner_at = |mesh: &DrawnMesh, normal: [f32; 3], place: [f32; 2]| {
        (0..mesh.positions.len())
            .find(|&at| mesh.normals[at] == normal && mesh.texture_coordinates[at] == place)
            .map(|at| mesh.positions[at])
            .expect("a corner there")
    };
    let cube = the_mesh_of("Cube", "");
    for (normal, right, up) in [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ] {
        let first = corner_at(&cube, normal, [0.0, 0.0]);
        let along = |place| minus(corner_at(&cube, normal, place), first).map(|far| far / 2.0);
        assert_eq!(along([1.0, 0.0]), right, "{normal:?}");
        assert_eq!(along([0.0, 1.0]), up, "{normal:?}");
    }

    let floor = the_mesh_of("Plane", "uniform token axis = \"Y\"\ndouble width = 6");
    let up = [0.0, 1.0, 0.0];
    assert_eq!(corner_at(&floor, up, [0.0, 0.0]), [-3.0, 0.0, 1.0]);
    assert_eq!(corner_at(&floor, up, [1.0, 1.0]), [3.0, 0.0, -1.0]);
}

#[test]
fn a_shape_of_a_size_below_zero_is_not_drawn() {
    let drawing = drawn("#usda 1.0\ndef Sphere \"Inside\"\n{\n    double radius = -1\n}\n");

    assert!(drawing.meshes.is_empty(), "{:?}", drawing.meshes);
}

/// A painted ball under a moved stand, holding a subset, which only a mesh's faces can be in, and
/// two instances of a marker.
const A_BALL_AND_TWO_MARKERS_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def Xform "Stand"
    {
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Sphere "Ball"
        {
            double radius = 0.5
            color3f[] primvars:displayColor = [(0.25, 0.5, 0.75)]
            rel material:binding = </World/Looks/Paint>

            def GeomSubset "Faces"
            {
                uniform token elementType = "face"
                uniform token familyName = "materialBind"
                int[] indices = [0]
            }
        }
    }

    def Xform "First" (
        inherits = </_marker>
        instanceable = true
    )
    {
    }

    def Xform "Second" (
        inherits = </_marker>
        instanceable = true
    )
    {
        double3 xformOp:translate = (5, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Scope "Looks"
    {
        def Material "Paint"
        {
            token outputs:surface.connect = </World/Looks/Paint/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (0.25, 0, 0)
                token outputs:surface
            }
        }
    }
}

class Xform "_marker"
{
    def Cone "Cone"
    {
    }
}
"#;

#[test]
fn a_shape_is_drawn_with_its_material_and_its_color_where_it_stands() {
    let drawing = drawn(A_BALL_AND_TWO_MARKERS_USDA);

    let ball = (drawing.meshes.iter())
        .find(|mesh| mesh.path == "/World/Stand/Ball")
        .expect("the ball");
    assert_eq!(ball.material, Some(0));
    assert_eq!(drawing.materials.len(), 1);
    assert_eq!(ball.display_color, [0.25, 0.5, 0.75]);
    assert_eq!(ball.world[(3, 1)], 2.0);
}

#[test]
fn the_instances_of_a_shape_share_its_triangles() {
    let drawing = drawn(A_BALL_AND_TWO_MARKERS_USDA);

    let cones: Vec<_> = (drawing.meshes.iter())
        .filter(|mesh| mesh.path.ends_with("/Cone"))
        .collect();
    let [first, second] = cones.as_slice() else {
        panic!("two cones: {cones:?}");
    };
    assert!(std::sync::Arc::ptr_eq(&first.positions, &second.positions));
    assert_eq!(second.world[(3, 0)], 5.0);
}

/// A wire that moves a shape places it without a new layout, and one that sizes it draws it again.
#[test]
fn a_wire_moves_a_shape_and_sizes_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(A_BALL_AND_TWO_MARKERS_USDA, folder.path());
    stage.drawing().unwrap();

    let moved = [("/World/Stand".to_owned(), "xformOp:translate".to_owned())];
    let prims = stage.prims_moved(&moved).unwrap().expect("only placed");
    assert_eq!(prims.worlds["/World/Stand/Ball"][(3, 1)], 2.0);

    stage.drive("/World/Stand/Ball", "radius", 3.0).unwrap();
    let drawing = stage.drawing().unwrap();
    let ball = (drawing.meshes.iter())
        .find(|mesh| mesh.path == "/World/Stand/Ball")
        .expect("the ball");
    assert_reaches(ball, [3.0; 3]);
}
