// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage reports and edits a prim's position, rotation and scale, whatever
//! transform operations the prim has, reports where its pivot and axes lie in the stage, and
//! reports and edits the Preview Surface inputs of the material it is bound to, each edit kept in
//! the override layer and drawn.

use std::path::{Path, PathBuf};

use _native::scene_drawing::MaterialInput;
use _native::scene_drawing::PivotAndAxes;
use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::{MaterialInputValue, MaterialValue, PoseEdit, PrimPose, SceneStage};
use openusd::gf::{self, Mat4d, Vec3d};

fn written(folder: &Path, name: &str, text: &str) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// `matrix` as a USDA `matrix4d` value, row by row.
fn usda_matrix(matrix: Mat4d) -> String {
    let rows: Vec<String> = (0..4)
        .map(|row| {
            let cells: Vec<String> = (0..4)
                .map(|column| format!("{:.17}", matrix[(row, column)]))
                .collect();
            format!("({})", cells.join(", "))
        })
        .collect();
    format!("( {} )", rows.join(", "))
}

/// The matrix a pose composes to, as USD's `translate, rotateXYZ, scale` do for a row vector.
fn matrix_of(pose: PrimPose) -> Mat4d {
    let [x, y, z] = pose.rotate.map(f64::to_radians);
    Mat4d::scale(pose.scale)
        * Mat4d::rotation_x(x)
        * Mat4d::rotation_y(y)
        * Mat4d::rotation_z(z)
        * Mat4d::translation(pose.translate)
}

fn assert_close(found: [f64; 3], expected: [f64; 3], what: &str) {
    for (found, expected) in found.into_iter().zip(expected) {
        assert!(
            (found - expected).abs() < 1e-6,
            "{what}: found {found:?}, expected {expected:?}"
        );
    }
}

fn assert_same_matrix(found: Mat4d, expected: Mat4d) {
    assert!(
        found.is_close(expected, 1e-6),
        "found {found:?}, expected {expected:?}"
    );
}

/// A stage of prims with each kind of transform: USD's common operations, one matrix as a glTF
/// node is read into, a matrix that resets its parents' transforms, and a mirroring one.
fn a_stage_of_transforms(folder: &Path, matrices: [Mat4d; 3]) -> PathBuf {
    let [gltf_like, resetting, mirroring] = matrices.map(usda_matrix);
    written(
        folder,
        "transforms.usda",
        &format!(
            r#"#usda 1.0
def Xform "World"
{{
    double3 xformOp:translate = (0, 0, 10)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Xform "Common"
    {{
        double3 xformOp:translate = (1, 2, 3)
        float3 xformOp:scale = (2, 2, 2)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:scale"]
    }}

    def Xform "Matrix"
    {{
        matrix4d xformOp:transform = {gltf_like}
        uniform token[] xformOpOrder = ["xformOp:transform"]
    }}

    def Xform "Detached"
    {{
        matrix4d xformOp:transform = {resetting}
        uniform token[] xformOpOrder = ["!resetXformStack!", "xformOp:transform"]
    }}

    def Xform "Mirrored"
    {{
        matrix4d xformOp:transform = {mirroring}
        uniform token[] xformOpOrder = ["xformOp:transform"]
    }}

    def Xform "Bare"
    {{
    }}

    def Scope "Looks"
    {{
    }}
}}
"#
        ),
    )
}

const A_GLTF_LIKE_POSE: PrimPose = PrimPose {
    translate: [4.0, -5.0, 6.0],
    rotate: [30.0, 45.0, 60.0],
    scale: [2.0, 3.0, 4.0],
};

const A_RESETTING_POSE: PrimPose = PrimPose {
    translate: [0.0, 1.0, 0.0],
    rotate: [0.0, 0.0, 90.0],
    scale: [1.0; 3],
};

const A_MIRRORING_POSE: PrimPose = PrimPose {
    translate: [0.0; 3],
    rotate: [10.0, -20.0, 30.0],
    scale: [-1.0, 2.0, 0.5],
};

fn the_transforms_stage(folder: &Path) -> (PathBuf, SceneStage) {
    let source = a_stage_of_transforms(
        folder,
        [A_GLTF_LIKE_POSE, A_RESETTING_POSE, A_MIRRORING_POSE].map(matrix_of),
    );
    let stage = SceneStage::open(&source, "", &folder.join("scratch")).unwrap();
    (source, stage)
}

#[test]
fn a_prim_with_the_common_operations_reports_them_as_they_are_authored() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_transforms_stage(folder.path());

    let pose = stage.pose_of("/World/Common").unwrap().unwrap();

    assert_eq!(pose.translate, [1.0, 2.0, 3.0]);
    assert_eq!(
        pose.rotate, [0.0; 3],
        "an operation it lacks is the identity"
    );
    assert_eq!(pose.scale, [2.0; 3]);
    assert_eq!(
        stage.pose_of("/World/Bare").unwrap(),
        Some(PrimPose::IDENTITY),
        "an Xform with no operations sits where its parent does"
    );
}

#[test]
fn a_prim_with_a_matrix_reports_the_pose_the_matrix_composes_to() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_transforms_stage(folder.path());

    for (prim, expected) in [
        ("/World/Matrix", A_GLTF_LIKE_POSE),
        ("/World/Detached", A_RESETTING_POSE),
        ("/World/Mirrored", A_MIRRORING_POSE),
    ] {
        let pose = stage.pose_of(prim).unwrap().unwrap();
        assert_close(pose.translate, expected.translate, prim);
        assert_close(pose.scale, expected.scale, prim);
        assert_close(pose.rotate, expected.rotate, prim);
    }
}

#[test]
fn a_rotation_a_quarter_turn_about_y_is_reported_as_one_that_composes_to_the_same_matrix() {
    let folder = tempfile::tempdir().unwrap();
    let locked = PrimPose {
        translate: [0.0; 3],
        rotate: [20.0, 90.0, 35.0],
        scale: [1.0; 3],
    };
    let source = a_stage_of_transforms(
        folder.path(),
        [locked, A_RESETTING_POSE, A_MIRRORING_POSE].map(matrix_of),
    );
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let pose = stage.pose_of("/World/Matrix").unwrap().unwrap();

    assert!(
        (pose.rotate[1] - 90.0).abs() < 1e-6,
        "the turn about Y: {pose:?}"
    );
    assert_same_matrix(matrix_of(pose), matrix_of(locked));
}

#[test]
fn a_prim_with_no_transform_of_its_own_reports_none_and_refuses_a_pose() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_transforms_stage(folder.path());

    let refusal = stage
        .set_pose(
            "/World/Looks",
            PoseEdit {
                translate: Some([1.0; 3]),
                ..PoseEdit::default()
            },
        )
        .unwrap_err();

    assert_eq!(stage.pose_of("/World/Looks").unwrap(), None);
    assert!(
        matches!(refusal, SceneRefusal::NotTransformable { .. }),
        "{refusal}"
    );
}

const A_SPINNER_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    double3 xformOp:translate = (0, 0, 10)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Xform "Spinner"
    {
        double3 xformOp:translate = (2, 1, 0)
        float xformOp:rotateZ = 90
        float3 xformOp:scale = (2, 2, 2)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateZ", "xformOp:scale"]

        def Mesh "Blade"
        {
            double3 xformOp:translate = (1, 0, 0)
            uniform token[] xformOpOrder = ["xformOp:translate"]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        }
    }

    def Xform "Flattened"
    {
        float3 xformOp:scale = (2, 0, 1)
        uniform token[] xformOpOrder = ["xformOp:scale"]
    }

    def Scope "Looks"
    {
    }
}
"#;

fn assert_close_point(found: Vec3d, expected: [f64; 3], what: &str) {
    assert_close([found.x, found.y, found.z], expected, what);
}

#[test]
fn an_xform_holding_a_mesh_reports_its_own_origin_and_axes_in_the_stage_at_their_scaled_lengths() {
    let folder = tempfile::tempdir().unwrap();
    let source = written(folder.path(), "spinner.usda", A_SPINNER_USDA);
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let PivotAndAxes { pivot, axes } = stage.pivot_and_axes_of("/World/Spinner").unwrap().unwrap();

    assert_close_point(
        pivot,
        [2.0, 1.0, 10.0],
        "the pivot, under the parent's move",
    );
    assert_close_point(axes[0], [0.0, 2.0, 0.0], "X, turned and scaled");
    assert_close_point(axes[1], [-2.0, 0.0, 0.0], "Y, turned and scaled");
    assert_close_point(axes[2], [0.0, 0.0, 2.0], "Z, scaled");

    let blade = stage
        .pivot_and_axes_of("/World/Spinner/Blade")
        .unwrap()
        .unwrap();
    assert_close_point(
        blade.pivot,
        [2.0, 3.0, 10.0],
        "the mesh, moved along its parent's X",
    );
}

#[test]
fn an_axis_scaled_to_nothing_points_along_the_stages_own_and_a_prim_with_no_transform_or_none_at_all_reports_none()
 {
    let folder = tempfile::tempdir().unwrap();
    let source = written(folder.path(), "spinner.usda", A_SPINNER_USDA);
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let PivotAndAxes { axes, .. } = stage
        .pivot_and_axes_of("/World/Flattened")
        .unwrap()
        .unwrap();

    assert_eq!(axes[1], Vec3d::from([0.0, 1.0, 0.0]));
    assert_close_point(axes[0], [2.0, 0.0, 0.0], "X, scaled");
    assert_eq!(stage.pivot_and_axes_of("/World/Looks").unwrap(), None);
    assert_eq!(stage.pivot_and_axes_of("/World/Nowhere").unwrap(), None);
}

#[test]
fn turning_a_prim_with_the_common_operations_keeps_its_other_parts_and_lists_the_rotation_in_its_place()
 {
    let folder = tempfile::tempdir().unwrap();
    let (source, stage) = the_transforms_stage(folder.path());

    stage
        .set_pose(
            "/World/Common",
            PoseEdit {
                rotate: Some([0.0, 0.0, 90.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&source, &overrides, &folder.path().join("scratch again")).unwrap();

    let expected = PrimPose {
        translate: [1.0, 2.0, 3.0],
        rotate: [0.0, 0.0, 90.0],
        scale: [2.0; 3],
    };
    assert_eq!(reopened.pose_of("/World/Common").unwrap(), Some(expected));
    assert!(
        overrides.contains(r#"["xformOp:translate", "xformOp:rotateXYZ", "xformOp:scale"]"#),
        "{overrides}"
    );
    assert!(
        !overrides.contains("xformOp:scale ="),
        "a scale the edit leaves alone is not written: {overrides}"
    );
    assert_same_matrix(
        reopened.world_transform_of("/World/Common").unwrap(),
        matrix_of(expected) * Mat4d::translation([0.0, 0.0, 10.0]),
    );
}

#[test]
fn scaling_a_prim_with_a_matrix_writes_its_whole_pose_as_the_common_operations() {
    let folder = tempfile::tempdir().unwrap();
    let (source, stage) = the_transforms_stage(folder.path());

    stage
        .set_pose(
            "/World/Matrix",
            PoseEdit {
                scale: Some([1.0; 3]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&source, &overrides, &folder.path().join("scratch again")).unwrap();

    let pose = reopened.pose_of("/World/Matrix").unwrap().unwrap();
    assert_close(pose.translate, A_GLTF_LIKE_POSE.translate, "translate");
    assert_close(pose.rotate, A_GLTF_LIKE_POSE.rotate, "rotate");
    assert_eq!(pose.scale, [1.0; 3]);
    assert_same_matrix(
        reopened.world_transform_of("/World/Matrix").unwrap(),
        matrix_of(PrimPose {
            scale: [1.0; 3],
            ..A_GLTF_LIKE_POSE
        }) * Mat4d::translation([0.0, 0.0, 10.0]),
    );
    assert!(
        !overrides.contains("xformOp:transform ="),
        "the matrix itself is left as the file has it: {overrides}"
    );
}

#[test]
fn moving_a_prim_that_resets_its_parents_transforms_keeps_the_reset() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_transforms_stage(folder.path());

    stage
        .set_pose(
            "/World/Detached",
            PoseEdit {
                translate: Some([7.0, 8.0, 9.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();

    let world = stage.world_transform_of("/World/Detached").unwrap();
    let origin = world.transform(gf::Vec3d::from([0.0; 3]));
    assert_close(
        [origin.x, origin.y, origin.z],
        [7.0, 8.0, 9.0],
        "the parent's move to z 10 still does not reach it",
    );
}

#[test]
fn a_mirroring_matrix_keeps_mirroring_after_an_edit() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_transforms_stage(folder.path());

    stage
        .set_pose(
            "/World/Mirrored",
            PoseEdit {
                translate: Some([0.0, 3.0, 0.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();

    assert_same_matrix(
        stage.world_transform_of("/World/Mirrored").unwrap(),
        matrix_of(PrimPose {
            translate: [0.0, 3.0, 0.0],
            ..A_MIRRORING_POSE
        }) * Mat4d::translation([0.0, 0.0, 10.0]),
    );
}

const A_TEXTURED_ROOM_USDA: &str = r#"#usda 1.0
def Xform "Room"
{
    rel material:binding = </Looks/Painted>

    def Mesh "Wall"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }

    def Mesh "Floor"
    {
        rel material:binding = </Looks/Plain>
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 0, 1)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }
}

def Mesh "Unbound"
{
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
}

def Scope "Looks"
{
    def Material "Painted"
    {
        token outputs:surface.connect = </Looks/Painted/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (0.8, 0.1, 0.1)
            float inputs:roughness.connect = </Looks/Painted/Rough.outputs:r>
            float inputs:metallic = 0.25
            color3f inputs:emissiveColor.connect = </Looks/Painted/Glow.outputs:rgb>
            token outputs:surface
        }

        def Shader "Glow"
        {
            uniform token info:id = "UsdUVTexture"
            float3 outputs:rgb
        }

        def Shader "Rough"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @textures/rough.png@
            float outputs:r
        }
    }

    def Material "Plain"
    {
        token outputs:surface.connect = </Looks/Plain/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            token outputs:surface
        }
    }
}
"#;

fn the_textured_room(folder: &Path) -> (PathBuf, SceneStage) {
    let source = written(folder, "room.usda", A_TEXTURED_ROOM_USDA);
    let stage = SceneStage::open(&source, "", &folder.join("scratch")).unwrap();
    (source, stage)
}

#[test]
fn a_prim_reports_the_inputs_of_the_material_its_parent_binds_and_which_a_texture_feeds() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_textured_room(folder.path());

    let inputs = stage.material_inputs_of("/Room/Wall").unwrap().unwrap();

    assert_eq!(inputs.len(), 5);
    let value_of = |name: &str| {
        inputs
            .iter()
            .find(|(input, _)| *input == name)
            .map(|(_, value)| value.clone())
            .unwrap()
    };
    let MaterialInputValue::Value(MaterialValue::Color(diffuse)) = value_of("diffuseColor") else {
        panic!("{inputs:?}");
    };
    assert_close(diffuse, [0.8, 0.1, 0.1], "diffuseColor");
    assert_eq!(
        value_of("roughness"),
        MaterialInputValue::Texture("textures/rough.png".to_owned())
    );
    assert_eq!(
        value_of("metallic"),
        MaterialInputValue::Value(MaterialValue::Number(0.25))
    );
    assert_eq!(
        value_of("opacity"),
        MaterialInputValue::Value(MaterialValue::Number(1.0)),
        "an input with no value takes the Preview Surface's own"
    );
    assert_eq!(
        value_of("emissiveColor"),
        MaterialInputValue::Value(MaterialValue::Color([0.0; 3])),
        "a texture read of no file draws the input's own value, which is reported"
    );
    assert_eq!(stage.material_inputs_of("/Unbound").unwrap(), None);
    stage
        .set_material_input(
            "/Room/Wall",
            "emissiveColor",
            MaterialValue::Color([1.0; 3]),
        )
        .expect("an input a texture read of no file feeds takes a value");
}

#[test]
fn a_material_input_set_on_a_prim_is_drawn_and_survives_a_reopen() {
    let folder = tempfile::tempdir().unwrap();
    let (source, stage) = the_textured_room(folder.path());

    stage
        .set_material_input(
            "/Room/Floor",
            "diffuseColor",
            MaterialValue::Color([0.0, 0.5, 1.0]),
        )
        .unwrap();
    stage
        .set_material_input("/Room/Floor", "roughness", MaterialValue::Number(0.9))
        .unwrap();
    let drawing = stage.drawing().unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&source, &overrides, &folder.path().join("scratch again")).unwrap();

    let plain = drawing
        .materials
        .iter()
        .find(|material| material.path == "/Looks/Plain")
        .unwrap();
    assert_eq!(plain.base_color, MaterialInput::Value([0.0, 0.5, 1.0]));
    assert_eq!(plain.roughness, MaterialInput::Value(0.9));
    let inputs = reopened.material_inputs_of("/Room/Floor").unwrap().unwrap();
    assert!(
        inputs.contains(&(
            "roughness",
            MaterialInputValue::Value(MaterialValue::Number(0.9f32.into()))
        )),
        "{inputs:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        A_TEXTURED_ROOM_USDA
    );
}

#[test]
fn a_material_input_that_cannot_take_the_value_is_refused_saying_why() {
    let folder = tempfile::tempdir().unwrap();
    let (_, stage) = the_textured_room(folder.path());
    let before = stage.overrides_usda().unwrap();

    let fed = stage
        .set_material_input("/Room/Wall", "roughness", MaterialValue::Number(0.2))
        .unwrap_err();
    let unbound = stage
        .set_material_input("/Unbound", "metallic", MaterialValue::Number(1.0))
        .unwrap_err();
    let unknown = stage
        .set_material_input("/Room/Wall", "ior", MaterialValue::Number(1.5))
        .unwrap_err();
    let misshapen = stage
        .set_material_input("/Room/Wall", "metallic", MaterialValue::Color([1.0; 3]))
        .unwrap_err();

    assert!(
        matches!(fed, SceneRefusal::InputFedByATexture { .. }),
        "{fed}"
    );
    assert!(fed.to_string().contains("textures/rough.png"), "{fed}");
    assert!(
        matches!(unbound, SceneRefusal::NoBoundSurface { .. }),
        "{unbound}"
    );
    assert!(
        matches!(unknown, SceneRefusal::NotAnEditableInput { .. }),
        "{unknown}"
    );
    assert_eq!(
        misshapen.to_string(),
        "a material's metallic takes one number"
    );
    assert!(
        unknown.to_string().contains("diffuseColor (three numbers)"),
        "{unknown}"
    );
    assert_eq!(
        stage.overrides_usda().unwrap(),
        before,
        "nothing refused is written"
    );
}

#[test]
fn a_quarter_turn_about_y_stored_as_floats_reads_as_one() {
    let folder = tempfile::tempdir().unwrap();
    let source = written(
        folder.path(),
        "turned.usda",
        r#"#usda 1.0
def Xform "Turned"
{
    quatf xformOp:orient = (0.7071068, 0, 0.7071068, 0)
    uniform token[] xformOpOrder = ["xformOp:orient"]
}
"#,
    );
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let pose = stage.pose_of("/Turned").unwrap().unwrap();

    assert_close(pose.rotate, [0.0, 90.0, 0.0], "rotate");
}

#[test]
fn moving_a_prim_whose_matrix_scales_an_axis_to_nothing_keeps_the_rest_of_its_matrix() {
    for flattened in [
        PrimPose {
            translate: [1.0, 0.0, 0.0],
            rotate: [10.0, 20.0, 30.0],
            scale: [0.0, 2.0, 3.0],
        },
        PrimPose {
            translate: [1.0, 0.0, 0.0],
            rotate: [10.0, 20.0, 30.0],
            scale: [0.0, 0.0, 3.0],
        },
        PrimPose {
            translate: [1.0, 0.0, 0.0],
            rotate: [0.0; 3],
            scale: [0.0; 3],
        },
    ] {
        let folder = tempfile::tempdir().unwrap();
        let source = a_stage_of_transforms(
            folder.path(),
            [flattened, A_RESETTING_POSE, A_MIRRORING_POSE].map(matrix_of),
        );
        let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

        stage
            .set_pose(
                "/World/Matrix",
                PoseEdit {
                    translate: Some([7.0, 8.0, 9.0]),
                    ..PoseEdit::default()
                },
            )
            .unwrap();

        assert_same_matrix(
            stage.world_transform_of("/World/Matrix").unwrap(),
            matrix_of(PrimPose {
                translate: [7.0, 8.0, 9.0],
                ..flattened
            }) * Mat4d::translation([0.0, 0.0, 10.0]),
        );
    }
}

#[test]
fn an_edit_that_would_rewrite_operations_a_wire_drives_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let source = written(
        folder.path(),
        "spun.usda",
        r#"#usda 1.0
def Xform "Spun"
{
    double3 xformOp:translate = (1, 2, 3)
    float xformOp:rotateZ = 30
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateZ"]
}

def Xform "Pivoted"
{
    double3 xformOp:translate:pivot = (1, 0, 0)
    uniform token[] xformOpOrder = ["!invert!xformOp:translate:pivot"]
}
"#,
    );
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();
    stage.drive("/Spun", "xformOp:translate", 5.0).unwrap();
    stage
        .drive("/Pivoted", "xformOp:translate:pivot", 1.0)
        .unwrap();
    let before = stage.overrides_usda().unwrap();
    let pivoted = stage
        .set_pose(
            "/Pivoted",
            PoseEdit {
                rotate: Some([0.0, 0.0, 90.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(&pivoted, SceneRefusal::PoseDrivenByAWire { attribute, .. } if attribute == "xformOp:translate:pivot"),
        "an operation listed only inverted is checked by its attribute: {pivoted}"
    );

    let refusal = stage
        .set_pose(
            "/Spun",
            PoseEdit {
                rotate: Some([0.0, 0.0, 90.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap_err();

    assert!(
        matches!(&refusal, SceneRefusal::PoseDrivenByAWire { attribute, .. } if attribute == "xformOp:translate"),
        "{refusal}"
    );
    assert_eq!(
        stage.overrides_usda().unwrap(),
        before,
        "the wired value is not saved"
    );
    stage.stop_driving("/Spun", "xformOp:translate").unwrap();
    stage
        .set_pose(
            "/Spun",
            PoseEdit {
                rotate: Some([0.0, 0.0, 90.0]),
                ..PoseEdit::default()
            },
        )
        .expect("with the wire gone the edit is made");
    let pose = stage.pose_of("/Spun").unwrap().unwrap();
    assert_close(pose.translate, [1.0, 2.0, 3.0], "translate");
}

#[test]
fn an_edit_of_an_operation_that_holds_no_triple_or_of_an_order_a_wire_drives_is_refused_and_writes_nothing()
 {
    let folder = tempfile::tempdir().unwrap();
    let source = written(
        folder.path(),
        "spun.usda",
        r#"#usda 1.0
def Xform "Spun"
{
    double3 xformOp:translate = (1, 2, 3)
    float xformOp:rotateZ = 30
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateZ"]
}

def Xform "Common"
{
    double3 xformOp:translate = (1, 2, 3)
    float xformOp:scale = 2
    uniform token[] xformOpOrder = ["xformOp:translate"]
}

def Xform "Flat"
{
    double3 xformOp:translate = (1, 2, 3)
    float xformOp:rotateZ = 30
    float xformOp:scale = 2
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateZ"]
}

def Xform "Bare"
{
}
"#,
    );
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();
    stage.drive("/Spun", "xformOp:rotateXYZ", 45.0).unwrap();
    stage.drive("/Common", "xformOp:rotateXYZ", 45.0).unwrap();
    stage.drive("/Common", "xformOp:translate", 5.0).unwrap();
    stage.drive("/Bare", "xformOpOrder", 1.0).unwrap();
    let before = stage.overrides_usda().unwrap();
    let moved = PoseEdit {
        translate: Some([7.0, 8.0, 9.0]),
        ..PoseEdit::default()
    };
    let turned = PoseEdit {
        rotate: Some([0.0, 0.0, 90.0]),
        ..PoseEdit::default()
    };

    let refused = [
        ("/Spun", moved, "xformOp:rotateXYZ"),
        ("/Common", turned, "xformOp:rotateXYZ"),
        ("/Flat", moved, "xformOp:scale"),
        (
            "/Common",
            PoseEdit {
                scale: Some([3.0; 3]),
                ..PoseEdit::default()
            },
            "xformOp:scale",
        ),
    ];
    for (path, edit, operation_named) in refused {
        let refusal = stage.set_pose(path, edit).unwrap_err();
        assert!(
            matches!(&refusal, SceneRefusal::OperationHoldsNoTriple { operation, .. } if operation == operation_named),
            "{path}: {refusal}"
        );
    }
    let reordered = stage.set_pose("/Bare", moved).unwrap_err();
    assert!(
        matches!(&reordered, SceneRefusal::PoseDrivenByAWire { attribute, .. } if attribute == "xformOpOrder"),
        "{reordered}"
    );

    assert_eq!(
        stage.overrides_usda().unwrap(),
        before,
        "nothing refused is written"
    );
    stage
        .set_pose("/Common", moved)
        .expect("an operation it already uses keeps taking edits while a wire drives it");
}
