// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A character that walks, by its file's animation or by wires, is drawn from the drawing before
//! by its joints, its blend shapes' weights and its places alone, and each such drawing is the one
//! a layout of the whole stage makes.

use std::path::Path;
use std::sync::Arc;

use _native::drawing_textures::{DrawingTextures, EarlierLayout, PrimsMoved};
use _native::scene_stage::{SceneStage, WiredValue};

/// A walker of three joints, animated all three ways, who is carried along and turned as they
/// walk, with a body that names its joints in its own order, a hand made of glass and a face whose
/// two blend shapes are weighed by the animation and by itself; and a tile that stays, with a
/// second skeleton at rest beside it.
const A_WALKER_USDA: &str = r#"#usda 1.0
(
    timeCodesPerSecond = 1
)
def Xform "World"
{
    def Mesh "Tile"
    {
        point3f[] points = [(0, 0, 0), (9, 0, 0), (0, 0, 9)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }

    def Material "Glass"
    {
        token outputs:surface.connect = </World/Glass/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            float inputs:opacity = 0.5
            token outputs:surface
        }
    }

    def SkelRoot "Walker"
    {
        double3 xformOp:translate.timeSamples = { 0: (2, 0, 0), 4: (2, 0, 20) }
        float xformOp:rotateY.timeSamples = { 0: 0, 2: 0, 4: 90 }
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateY"]

        def Skeleton "Skeleton" (
            prepend apiSchemas = ["SkelBindingAPI"]
        )
        {
            double3 xformOp:scale = (0.5, 0.5, 0.5)
            uniform token[] xformOpOrder = ["xformOp:scale"]
            rel skel:animationSource = </World/Walker/Walk>
            uniform token[] joints = ["Hip", "Hip/Knee", "Hip/Knee/Foot"]
            uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 3, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 2, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 1, 0, 1) )]
            uniform matrix4d[] restTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 3, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
        }

        def SkelAnimation "Walk"
        {
            uniform token[] joints = ["Hip/Knee", "Hip"]
            float3[] translations.timeSamples = { 0: [(0, -1, 0), (0, 3, 0)], 4: [(0, -1, 0), (0, 4, 1)] }
            quatf[] rotations.timeSamples = { 0: [(1, 0, 0, 0), (1, 0, 0, 0)], 2: [(0.7071068, 0.7071068, 0, 0), (0.9238795, 0.3826834, 0, 0)], 4: [(1, 0, 0, 0), (0, 0, 0, 1)] }
            half3[] scales.timeSamples = { 0: [(1, 1, 1), (1, 1, 1)], 4: [(1, 2, 1), (1, 1, 1)] }
            uniform token[] blendShapes = ["Blink", "Smile"]
            float[] blendShapeWeights.timeSamples = { 0: [0, 1], 3: [1, 0] }
        }

        def Mesh "Body"
        {
            double3 xformOp:translate = (0, 50, 0)
            uniform token[] xformOpOrder = ["xformOp:translate"]
            rel skel:skeleton = </World/Walker/Skeleton>
            uniform token[] skel:joints = ["Hip/Knee/Foot", "Hip", "Hip/Knee"]
            int[] primvars:skel:jointIndices = [1, 2, 2, 0, 0, 0] (
                elementSize = 2
                interpolation = "vertex"
            )
            float[] primvars:skel:jointWeights = [0.5, 0.5, 0.25, 0.75, 1, 0] (
                elementSize = 2
                interpolation = "vertex"
            )
            matrix4d primvars:skel:geomBindTransform = ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0.5, 0, 1) )
            point3f[] points = [(0, 2, 0), (1, 1, 0), (0, 0, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }

        def Mesh "Hand"
        {
            rel skel:skeleton = </World/Walker/Skeleton>
            rel material:binding = </World/Glass>
            int[] primvars:skel:jointIndices = [1] (
                elementSize = 1
                interpolation = "constant"
            )
            float[] primvars:skel:jointWeights = [1] (
                elementSize = 1
                interpolation = "constant"
            )
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }

        def Mesh "Face"
        {
            rel skel:skeleton = </World/Walker/Skeleton>
            uniform token[] skel:blendShapes = ["Smile", "Blink", "Frown"]
            rel skel:blendShapeTargets = [</World/Walker/Face/Smile>, </World/Walker/Face/Blink>, </World/Walker/Face/Frown>]
            double blendShape:Frown.timeSamples = { 0: 0, 4: 2 }
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            def BlendShape "Smile"
            {
                uniform vector3f[] offsets = [(0, 0, 1), (0, 0, 1), (0, 2, 0)]
            }
            def BlendShape "Blink"
            {
                uniform vector3f[] offsets = [(0, -1, 0)]
                uniform int[] pointIndices = [2]
            }
            def BlendShape "Frown"
            {
                uniform vector3f[] offsets = [(-3, 0, 0), (0, 0, 0), (0, 0, 0)]
            }
        }
    }

    def SkelRoot "Sitter"
    {
        def Skeleton "Skeleton"
        {
            uniform token[] joints = ["Hip"]
            uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) )]
        }
        def Mesh "Body"
        {
            rel skel:skeleton = </World/Sitter/Skeleton>
            int[] primvars:skel:jointIndices = [0] (
                elementSize = 1
                interpolation = "constant"
            )
            float[] primvars:skel:jointWeights = [1] (
                elementSize = 1
                interpolation = "constant"
            )
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }
    }
}
"#;

const WALKER: &str = "/World/Walker";

fn open(folder: &Path, scratch: &str) -> SceneStage {
    let file = folder.join("walker.usda");
    std::fs::write(&file, A_WALKER_USDA).unwrap();
    SceneStage::open(&file, "", &folder.join(scratch)).unwrap()
}

fn laid_out(stage: &SceneStage) -> DrawingTextures {
    DrawingTextures::of(&stage.drawing().unwrap(), EarlierLayout::default())
}

/// The whole layout of `stage`, with the vertices and deformations of `posed`, a drawing of another
/// stage of the same file, once they are found to hold the same.
fn laid_out_beside(stage: &SceneStage, posed: &DrawingTextures) -> DrawingTextures {
    let mut whole = laid_out(stage);
    assert_eq!(whole.vertices.floats, posed.vertices.floats);
    assert_eq!(whole.deformations.texture, posed.deformations.texture);
    whole.vertices = Arc::clone(&posed.vertices);
    whole.deformations = Arc::clone(&posed.deformations);
    whole
}

fn moved(stage: &SceneStage, driven: &[(String, String)]) -> PrimsMoved {
    stage
        .prims_moved(driven)
        .unwrap()
        .expect("each only places, poses or weighs")
}

/// Mental-revert: without a pose of its own for each picture, a walk lays the whole scene out again
/// every time; with a joint, a weight or a place left from the picture before, the walker's limbs
/// are drawn where they were.
#[test]
fn each_picture_of_a_walk_is_the_layout_of_the_stage_then_with_none_laid_out() {
    let folder = tempfile::tempdir().unwrap();
    let (stage, laid_out_whole) = (open(folder.path(), "one"), open(folder.path(), "other"));
    stage.play("/", &[], &[], 0.0).unwrap();
    let driven = stage.attributes_played_under("/");
    assert_eq!(driven.len(), 7, "{driven:?}");
    let first = laid_out(&stage);

    // Twice around, as a loop is, with a jump back.
    let mut drawing = first.clone();
    let mut records = vec![first.records.clone()];
    for seconds in [0.5, 1.0, 2.25, 3.0, 3.9, 0.0, 0.5, 1.75, 4.0] {
        stage.play("/", &[], &[], seconds).unwrap();
        laid_out_whole.play("/", &[], &[], seconds).unwrap();
        let prims = moved(&stage, &driven);
        assert_eq!(prims.worlds.len(), 3, "the walker's meshes alone");
        assert_eq!(prims.joints.len(), 2, "{:?}", prims.joints);
        assert_eq!(prims.weights.len(), 1);
        drawing = drawing.with_prims_moved(&prims).expect("drawn before");
        assert_eq!(
            drawing,
            laid_out_beside(&laid_out_whole, &drawing),
            "at {seconds} seconds"
        );
        assert!(Arc::ptr_eq(&drawing.vertices, &first.vertices));
        assert!(Arc::ptr_eq(&drawing.deformations, &first.deformations));
        records.push(drawing.records.clone());
    }
    let the_first_again = &records[6];
    assert_eq!(the_first_again, &first.records, "at 0 seconds again");
    assert_eq!(records[1], records[7], "at 0.5 seconds again");
    records.drain(6..=7);
    for (at, one) in records.iter().enumerate() {
        assert!(!records[..at].contains(one), "each time is another pose");
    }

    // Read from the stage now, it has it all.
    assert_eq!(laid_out_beside(&stage, &drawing), drawing);
}

/// Mental-revert: a wire that takes a joint or a weight from the animation has to be read from the
/// stage, and one let go of has to leave it to the animation again.
#[test]
fn a_wire_poses_a_joint_and_weighs_a_shape_over_the_walk_until_it_lets_go() {
    let folder = tempfile::tempdir().unwrap();
    let (stage, laid_out_whole) = (open(folder.path(), "one"), open(folder.path(), "other"));
    let skeleton = format!("{WALKER}/Skeleton");
    let (knee, foot) = ("joint:Hip:Knee", "joint:Hip:Knee:Foot");
    let wired: Vec<_> = [
        (skeleton.clone(), knee),
        (skeleton.clone(), foot),
        (format!("{WALKER}/Face"), "blendShape:Smile"),
        (format!("{WALKER}/Face"), "blendShape:Frown"),
    ]
    .map(|(prim, attribute)| (prim, attribute.to_owned()))
    .to_vec();
    let bent = |by: f64| {
        let (sine, cosine) = by.sin_cos();
        WiredValue::Transform([
            cosine, -sine, 0.0, by, sine, cosine, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ])
    };
    let step = |stage: &SceneStage, seconds: f64| {
        stage.play("/", &[], &wired, seconds).unwrap();
        stage.drive(&skeleton, knee, bent(seconds)).unwrap();
        stage.drive(&skeleton, foot, bent(-2.0 * seconds)).unwrap();
        for (face, shape) in &wired[2..] {
            stage.drive(face, shape, 0.1 + seconds).unwrap();
        }
    };
    step(&stage, 0.0);
    let mut driven = stage.attributes_played_under("/");
    driven.extend(wired[..3].iter().cloned());
    let mut drawing = laid_out(&stage);

    for seconds in [0.25, 1.0, 3.5] {
        step(&stage, seconds);
        step(&laid_out_whole, seconds);
        drawing = (drawing.with_prims_moved(&moved(&stage, &driven))).expect("drawn before");
        assert_eq!(drawing, laid_out_beside(&laid_out_whole, &drawing));
    }

    // The walk at rest, the wires alone move.
    stage.drive(&skeleton, knee, bent(0.7)).unwrap();
    laid_out_whole.drive(&skeleton, knee, bent(0.7)).unwrap();
    let the_knee_alone = moved(&stage, &wired[..1]);
    drawing = (drawing.with_prims_moved(&the_knee_alone)).expect("drawn before");
    assert_eq!(drawing, laid_out_beside(&laid_out_whole, &drawing));

    for stage in [&stage, &laid_out_whole] {
        for (prim, attribute) in &wired {
            stage.stop_driving(prim, attribute).unwrap();
        }
        stage.play("/", &[], &[], 2.0).unwrap();
    }
    drawing = (drawing.with_prims_moved(&moved(&stage, &driven))).expect("drawn before");
    assert_eq!(drawing, laid_out_beside(&laid_out_whole, &drawing));
}
