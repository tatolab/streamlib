// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const TRANSFORMS_USDA: &str = r#"#usda 1.0
def Xform "Parent"
{
    double3 xformOp:translate = (10, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Xform "Spun"
    {
        double3 xformOp:translate = (0, 1, 0)
        float3 xformOp:rotateXYZ = (90, 0, 90)
        float3 xformOp:scale = (2, 2, 2)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ", "xformOp:scale"]
    }

    def Xform "Oriented"
    {
        quatf xformOp:orient = (0.70710677, 0, 0.70710677, 0)
        uniform token[] xformOpOrder = ["xformOp:orient"]
    }

    def Xform "Pivoted"
    {
        double3 xformOp:translate:pivot = (1, 0, 0)
        float xformOp:rotateZ = 90
        uniform token[] xformOpOrder = ["xformOp:translate:pivot", "xformOp:rotateZ", "!invert!xformOp:translate:pivot"]
    }

    def Xform "Detached"
    {
        double3 xformOp:translate = (0, 0, 5)
        uniform token[] xformOpOrder = ["!resetXformStack!", "xformOp:translate"]
    }
}
"#;

fn the_stage() -> (tempfile::TempDir, usd::Stage) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("transforms.usda");
    std::fs::write(&path, TRANSFORMS_USDA).unwrap();
    let stage = usd::Stage::open(path.to_str().unwrap()).unwrap();
    (folder, stage)
}

fn where_lands(stage: &usd::Stage, prim: &str, point: [f64; 3]) -> [f64; 3] {
    let world = world_transform(stage, &sdf::Path::new(prim).unwrap()).unwrap();
    transformed_point(&world, point).map(|component| (component * 1e5).round() / 1e5)
}

#[test]
fn the_last_listed_operation_applies_first_and_a_parent_applies_after_its_child() {
    let (_folder, stage) = the_stage();
    // (1, 0, 0) is scaled to (2, 0, 0), turned 90° about X (no change) then 90° about Z to
    // (0, 2, 0), moved up 1 to (0, 3, 0), then by the parent to (10, 3, 0).
    assert_eq!(
        where_lands(&stage, "/Parent/Spun", [1.0, 0.0, 0.0]),
        [10.0, 3.0, 0.0]
    );
    // (0, 1, 0) is scaled to (0, 2, 0), turned about X to (0, 0, 2), and about Z stays.
    assert_eq!(
        where_lands(&stage, "/Parent/Spun", [0.0, 1.0, 0.0]),
        [10.0, 1.0, 2.0]
    );
}

#[test]
fn an_orient_turns_by_its_quaternion() {
    let (_folder, stage) = the_stage();
    // A quarter turn about +Y takes +X to -Z.
    assert_eq!(
        where_lands(&stage, "/Parent/Oriented", [1.0, 0.0, 0.0]),
        [10.0, 0.0, -1.0]
    );
}

#[test]
fn an_inverted_operation_undoes_itself_about_a_pivot() {
    let (_folder, stage) = the_stage();
    // A quarter turn about Z around the pivot (1, 0, 0) leaves the pivot where it is and takes
    // (2, 0, 0) to (1, 1, 0).
    assert_eq!(
        where_lands(&stage, "/Parent/Pivoted", [1.0, 0.0, 0.0]),
        [11.0, 0.0, 0.0]
    );
    assert_eq!(
        where_lands(&stage, "/Parent/Pivoted", [2.0, 0.0, 0.0]),
        [11.0, 1.0, 0.0]
    );
}

#[test]
fn a_reset_transform_stack_drops_the_parents_transform() {
    let (_folder, stage) = the_stage();
    assert_eq!(
        where_lands(&stage, "/Parent/Detached", [0.0; 3]),
        [0.0, 0.0, 5.0]
    );
}

#[test]
fn a_matrix_times_its_inverse_is_the_identity_and_a_flat_one_has_none() {
    let turned_and_moved = multiplied(&rotation_about(1, 30.0), &translation([1.0, 2.0, 3.0]));
    let inverse = inverted(&turned_and_moved).unwrap();
    let product = multiplied(&turned_and_moved, &inverse);
    for (got, want) in product.iter().zip(IDENTITY) {
        assert!((got - want).abs() < 1e-12, "{product:?}");
    }
    assert_eq!(inverted(&scaling([1.0, 0.0, 1.0])), None);
}
