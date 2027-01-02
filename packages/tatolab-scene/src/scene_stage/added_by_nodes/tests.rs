// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const A_CAR_USDA: &str = r#"#usda 1.0
(defaultPrim = "Car")
def Xform "Car"
{
    def Mesh "Body"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }
}
"#;

#[test]
fn the_prims_that_move_are_found_once_while_nodes_only_place_them_elsewhere() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("car.usda");
    std::fs::write(&file, A_CAR_USDA).unwrap();
    let stage = SceneStage::open(&file, "", &folder.path().join("scratch")).unwrap();
    let place = |x: f64, visible| {
        let mut placement = [[0.0; 4]; 4];
        (0..4).for_each(|at| placement[at][at] = 1.0);
        placement[3][0] = x;
        let part = DrivenPart {
            path: "/Car".to_owned(),
            placement: Some(placement),
            visible,
            material: None,
        };
        let camera = AddedCamera {
            name: "Chase".to_owned(),
            placement: Some(std::array::from_fn(
                |at| if at % 5 == 0 { x + 1.0 } else { 0.0 },
            )),
            field_of_view: 40.0,
        };
        stage.replace_added(&[], &[part]).unwrap();
        stage.replace_added_cameras(&[camera]).unwrap();
    };
    let moved = [
        ("/Car", "xformOp:transform"),
        ("/AddedCameras/Chase", "xformOp:transform"),
    ]
    .map(|(path, name)| (path.to_owned(), name.to_owned()));
    place(1.0, None);
    stage.drawing().unwrap();
    stage.prims_moved(&moved).unwrap().unwrap();

    place(2.0, None);

    assert!(stage.moved_prims.borrow().is_some());
    let worlds = stage.prims_moved(&moved).unwrap().unwrap().worlds;
    assert_eq!(worlds["/Car/Body"].0[12], 2.0);
    assert_eq!(worlds["/AddedCameras/Chase"].0[0], 3.0);

    place(2.0, Some(false));

    assert!(stage.moved_prims.borrow().is_none());
}

#[test]
fn a_part_placed_back_where_it_was_first_is_there_again_as_an_object_arrives() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("car.usda");
    std::fs::write(&file, A_CAR_USDA).unwrap();
    let stage = SceneStage::open(&file, "", &folder.path().join("scratch")).unwrap();
    let place = |x: f64, objects: &[AddedObject]| {
        let mut placement = [[0.0; 4]; 4];
        (0..4).for_each(|at| placement[at][at] = 1.0);
        placement[3][0] = x;
        let part = DrivenPart {
            path: "/Car".to_owned(),
            placement: Some(placement),
            visible: None,
            material: None,
        };
        stage.replace_added(objects, &[part]).unwrap();
        let moved = [("/Car".to_owned(), "xformOp:transform".to_owned())];
        stage.drawing().unwrap();
        stage.prims_moved(&moved).unwrap().unwrap().worlds["/Car/Body"].0[12]
    };
    let arriving = AddedObject {
        name: "Crate".to_owned(),
        shape: file.clone(),
        placement: std::array::from_fn(|row| {
            std::array::from_fn(|column| f64::from(row == column))
        }),
        visible: true,
        material: None,
        instanced: false,
    };

    assert_eq!(place(1.0, &[]), 1.0);
    assert_eq!(place(2.0, &[]), 2.0);
    assert_eq!(place(1.0, &[arriving]), 1.0);
}

#[test]
fn a_place_refused_leaves_everything_else_where_it_was() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("car.usda");
    std::fs::write(&file, A_CAR_USDA).unwrap();
    let stage = SceneStage::open(&file, "", &folder.path().join("scratch")).unwrap();
    let at = |x: f64| {
        let mut rows: [[f64; 4]; 4] = Default::default();
        (0..4).for_each(|at| rows[at][at] = 1.0);
        rows[3][0] = x;
        rows
    };
    let place = |object: f64, part: f64| {
        stage.replace_added(
            &[AddedObject {
                name: "Crate".to_owned(),
                shape: file.clone(),
                placement: at(object),
                visible: true,
                material: None,
                instanced: false,
            }],
            &[DrivenPart {
                path: "/Car".to_owned(),
                placement: Some(at(part)),
                visible: None,
                material: None,
            }],
        )
    };
    let crate_prim = place(0.0, 0.0).unwrap().remove(0);

    place(1.0, f64::NAN).unwrap_err();
    place(0.0, 0.0).unwrap();

    let world = stage.world_transform_of_at(&crate_prim, 0.0).unwrap();
    assert_eq!(world.0[..], at(0.0).concat()[..]);
}

#[test]
fn a_face_anchor_let_go_of_stands_where_its_file_has_it_again() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("face.usda");
    std::fs::write(
        &file,
        r#"#usda 1.0
def FaceAnchor "Face"
{
    double3 xformOp:translate = (7, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"#,
    )
    .unwrap();
    let stage = SceneStage::open(&file, "", &folder.path().join("scratch")).unwrap();
    let own = stage.world_transform_of_at("/Face", 0.0).unwrap();
    let mut placement: [[f64; 4]; 4] = Default::default();
    (0..4).for_each(|at| placement[at][at] = 1.0);
    let driven = DrivenPart {
        path: "/Face".to_owned(),
        placement: Some(placement),
        visible: None,
        material: None,
    };

    stage.replace_added(&[], &[driven]).unwrap();
    assert_ne!(stage.world_transform_of_at("/Face", 0.0).unwrap(), own);
    stage.replace_added(&[], &[]).unwrap();

    assert_eq!(stage.world_transform_of_at("/Face", 0.0).unwrap(), own);
}
