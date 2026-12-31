// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A scene file's own animation, read from glTF and USD alike: what it moves is drawn as it has
//! it at any second of its time line, on the scene's own stage and on an object added to one,
//! until a wire drives the same attribute or the playing stops.

use std::path::{Path, PathBuf};

use _native::gltf_scene_layer::animation_length_of_the_gltf_scene;
use _native::scene_drawing::SceneDrawing;
use _native::scene_stage::{AnimationSpan, SceneStage, WiredValue};
use _native::scene_stage_layers::AddedObject;
use openusd::gf::{Mat4d, Vec3d};

/// The accessors, buffer views and bytes of a glTF file being written.
#[derive(Default)]
struct GltfData {
    accessors: Vec<String>,
    views: Vec<String>,
    bytes: Vec<u8>,
}

impl GltfData {
    /// An accessor of `values`, `of` such as `VEC3`, `width` numbers each; its index.
    fn floats(&mut self, of: &str, width: usize, values: &[f32]) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        self.accessor(5126, of, values.len() / width, &bytes)
    }

    fn accessor(&mut self, component: u32, of: &str, count: usize, bytes: &[u8]) -> usize {
        self.views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            self.bytes.len(),
            bytes.len()
        ));
        self.bytes.extend(bytes);
        self.accessors.push(format!(
            r#"{{"bufferView":{},"componentType":{component},"count":{count},"type":"{of}","min":[0,0,0],"max":[1,1,1]}}"#,
            self.views.len() - 1
        ));
        self.accessors.len() - 1
    }
}

/// A .gltf that animates for two seconds: `Lid` turns a quarter about Z in the first and holds,
/// `Hopper` steps from 0 to 4 along X at one second, `Glider` moves along a cubic spline from 0
/// to 1 along Y in two, `Face` weighs `smile` from 0 to 1 in two, and `Body` is skinned to `Tip`,
/// which turns a quarter about Z in two under `Hinge`, a node one up that is no joint.
fn an_animated_gltf(folder: &Path) -> PathBuf {
    let mut data = GltfData::default();
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    let points = data.floats("VEC3", 3, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let raised = data.floats("VEC3", 3, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let joints = data.accessor(5121, "VEC4", 3, &[0; 12]);
    let weights = data.floats("VEC4", 4, &[1.0, 0.0, 0.0, 0.0].repeat(3));
    let one_second = data.floats("SCALAR", 1, &[0.0, 1.0]);
    let two_seconds = data.floats("SCALAR", 1, &[0.0, 2.0]);
    let quarter_turn = data.floats("VEC4", 4, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, quarter, quarter]);
    let hop = data.floats("VEC3", 3, &[0.0, 0.0, 0.0, 4.0, 0.0, 0.0]);
    #[rustfmt::skip]
    let glide = data.floats("VEC3", 3, &[
        0.0, 0.0, 0.0,  0.0, 0.0, 0.0,  0.0, 0.0, 0.0,
        0.0, 0.0, 0.0,  0.0, 1.0, 0.0,  0.0, 0.0, 0.0,
    ]);
    let smile = data.floats("SCALAR", 1, &[0.0, 1.0]);
    std::fs::write(folder.join("toy.bin"), &data.bytes).unwrap();
    let channel = |sampler: usize, node: usize, path: &str| {
        format!(r#"{{"sampler":{sampler},"target":{{"node":{node},"path":"{path}"}}}}"#)
    };
    let sampler = |input: usize, output: usize, interpolation: &str| {
        format!(r#"{{"input":{input},"output":{output},"interpolation":"{interpolation}"}}"#)
    };
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0,1,2,3,4,6]}}],
"nodes":[{{"name":"Lid","mesh":0}},{{"name":"Hopper","mesh":0}},{{"name":"Glider","mesh":0}},
  {{"name":"Face","mesh":1}},{{"name":"Hinge","translation":[0,1,0],"children":[5]}},{{"name":"Tip"}},
  {{"name":"Body","mesh":2,"skin":0}}],
"skins":[{{"joints":[5]}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{points}}}}}]}},
  {{"primitives":[{{"attributes":{{"POSITION":{points}}},"targets":[{{"POSITION":{raised}}}]}}],"extras":{{"targetNames":["smile"]}}}},
  {{"primitives":[{{"attributes":{{"POSITION":{points},"JOINTS_0":{joints},"WEIGHTS_0":{weights}}}}}]}}],
"animations":[{{"channels":[{}],"samplers":[{}]}}],
"accessors":[{}],"bufferViews":[{}],"buffers":[{{"uri":"toy.bin","byteLength":{}}}]}}"#,
        [
            channel(0, 0, "rotation"),
            channel(1, 1, "translation"),
            channel(2, 2, "translation"),
            channel(3, 3, "weights"),
            channel(4, 5, "rotation"),
        ]
        .join(","),
        [
            sampler(one_second, quarter_turn, "LINEAR"),
            sampler(one_second, hop, "STEP"),
            sampler(two_seconds, glide, "CUBICSPLINE"),
            sampler(two_seconds, smile, "LINEAR"),
            sampler(two_seconds, quarter_turn, "LINEAR"),
        ]
        .join(","),
        data.accessors.join(","),
        data.views.join(","),
        data.bytes.len(),
    )
    // Only a position's accessor may give three numbers as its least and most.
    .replace(r#""type":"SCALAR","min":[0,0,0],"max":[1,1,1]"#, r#""type":"SCALAR""#)
    .replace(r#""type":"VEC4","min":[0,0,0],"max":[1,1,1]"#, r#""type":"VEC4""#);
    let gltf = folder.join("toy.gltf");
    std::fs::write(&gltf, json).unwrap();
    gltf
}

fn world_of(drawing: &SceneDrawing, holder: &str) -> Mat4d {
    let mesh = drawing
        .meshes
        .iter()
        .find(|mesh| mesh.path.contains(holder));
    mesh.unwrap_or_else(|| panic!("no mesh under {holder}"))
        .world
}

/// Where `world` takes `point`.
fn landed(world: &Mat4d, point: [f64; 3]) -> [f64; 3] {
    let at = world.transform(Vec3d::from(point));
    [at.x, at.y, at.z]
}

#[track_caller]
fn assert_close(at: [f64; 3], expected: [f64; 3]) {
    let apart = at
        .iter()
        .zip(expected)
        .map(|(at, expected)| (at - expected).abs());
    assert!(apart.fold(0.0, f64::max) < 1e-4, "{at:?}, not {expected:?}");
}

#[test]
fn a_gltf_files_animation_moves_its_nodes_joints_and_morph_targets_at_any_second() {
    let folder = tempfile::tempdir().unwrap();
    let toy = an_animated_gltf(folder.path());
    let stage = SceneStage::open(&toy, "", &folder.path().join("scratch")).unwrap();
    assert_eq!(
        stage.animation_span().unwrap(),
        Some(AnimationSpan {
            start: 0.0,
            end: 2.0
        })
    );
    assert_eq!(animation_length_of_the_gltf_scene(&toy).unwrap(), Some(2.0));
    let at = |seconds: f64| {
        stage.play("/", &[], &[], seconds).unwrap();
        stage.drawing().unwrap()
    };
    let skin_at = |drawing: &SceneDrawing, point: [f64; 3]| {
        let body = drawing
            .meshes
            .iter()
            .find(|mesh| mesh.path.contains("Body"))
            .unwrap();
        landed(
            &(body.skin.as_ref().unwrap().joint_transforms[0] * body.world),
            point,
        )
    };
    let half = std::f64::consts::FRAC_1_SQRT_2;

    let halfway = at(0.5);
    assert_close(
        landed(&world_of(&halfway, "Lid"), [1.0, 0.0, 0.0]),
        [half, half, 0.0],
    );
    assert_close(landed(&world_of(&halfway, "Hopper"), [0.0; 3]), [0.0; 3]);
    // A spline with no speed at its keys is at 5/32 a quarter of the way.
    assert_close(
        landed(&world_of(&halfway, "Glider"), [0.0; 3]),
        [0.0, 0.15625, 0.0],
    );

    let later = at(1.0);
    assert_close(
        landed(&world_of(&later, "Lid"), [1.0, 0.0, 0.0]),
        [0.0, 1.0, 0.0],
    );
    assert_close(
        landed(&world_of(&later, "Hopper"), [0.0; 3]),
        [4.0, 0.0, 0.0],
    );
    assert_close(
        landed(&world_of(&later, "Glider"), [0.0; 3]),
        [0.0, 0.5, 0.0],
    );
    let face = later
        .meshes
        .iter()
        .find(|mesh| mesh.path.contains("Face"))
        .unwrap();
    assert_eq!(face.blend_shapes.as_ref().unwrap().weights, [0.5]);
    assert_close(skin_at(&later, [1.0, 0.0, 0.0]), [half, 1.0 + half, 0.0]);

    let past_its_end = at(9.0);
    assert_close(skin_at(&past_its_end, [1.0, 0.0, 0.0]), [0.0, 2.0, 0.0]);

    stage.stop_playing().unwrap();
    let at_rest = stage.drawing().unwrap();
    assert_close(
        landed(&world_of(&at_rest, "Lid"), [1.0, 0.0, 0.0]),
        [1.0, 0.0, 0.0],
    );
    assert_close(skin_at(&at_rest, [1.0, 0.0, 0.0]), [1.0, 1.0, 0.0]);
}

/// A USD file at 30 time codes a second whose `Arm` turns 90 degrees about Z about its pivot and
/// whose `Curtain` is posed by a `SkelAnimation`, both from its first second to its second.
const A_USD_FILE_AT_30_A_SECOND: &str = r#"#usda 1.0
(
    defaultPrim = "Toy"
    timeCodesPerSecond = 30
    startTimeCode = 30
    endTimeCode = 60
)
def Xform "Toy"
{
    def Mesh "Arm"
    {
        double3 xformOp:translate:pivot = (1, 0, 0)
        double xformOp:rotateZ.timeSamples = { 30: 0, 60: 90 }
        uniform token[] xformOpOrder = ["xformOp:translate:pivot", "xformOp:rotateZ", "!invert!xformOp:translate:pivot"]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }
    def SkelRoot "Curtain"
    {
        def Skeleton "Skeleton"
        {
            rel skel:animationSource = </Toy/Curtain/Moves>
            uniform token[] joints = ["Rod"]
            uniform matrix4d[] bindTransforms = [((1,0,0,0),(0,1,0,0),(0,0,1,0),(0,0,0,1))]
            uniform matrix4d[] restTransforms = [((1,0,0,0),(0,1,0,0),(0,0,1,0),(0,0,0,1))]
        }
        def SkelAnimation "Moves"
        {
            uniform token[] joints = ["Rod"]
            float3[] translations.timeSamples = { 30: [(0, 0, 0)], 60: [(0, 6, 0)] }
            quatf[] rotations = [(1, 0, 0, 0)]
            half3[] scales = [(2, 2, 2)]
        }
        def Mesh "Cloth"
        {
            rel skel:skeleton = </Toy/Curtain/Skeleton>
            int[] primvars:skel:jointIndices = [0] ( elementSize = 1 interpolation = "constant" )
            float[] primvars:skel:jointWeights = [1] ( elementSize = 1 interpolation = "constant" )
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        }
    }
}
"#;

fn joint_lands(drawing: &SceneDrawing, point: [f64; 3]) -> [f64; 3] {
    let cloth = drawing
        .meshes
        .iter()
        .find(|mesh| mesh.path.contains("Cloth"))
        .unwrap();
    landed(&cloth.skin.as_ref().unwrap().joint_transforms[0], point)
}

#[test]
fn a_usd_file_plays_the_same_on_its_own_and_added_to_a_scene_of_another_rate() {
    let folder = tempfile::tempdir().unwrap();
    let toy = folder.path().join("toy.usda");
    std::fs::write(&toy, A_USD_FILE_AT_30_A_SECOND).unwrap();
    let alone = SceneStage::open(&toy, "", &folder.path().join("alone")).unwrap();
    assert_eq!(
        alone.animation_span().unwrap(),
        Some(AnimationSpan {
            start: 1.0,
            end: 2.0
        })
    );
    alone.play("/", &[], &[], 1.5).unwrap();

    let room = folder.path().join("room.usda");
    std::fs::write(
        &room,
        "#usda 1.0\n(\n    timeCodesPerSecond = 60\n)\ndef Xform \"Room\"\n{\n}\n",
    )
    .unwrap();
    let holding = SceneStage::open(&room, "", &folder.path().join("holding")).unwrap();
    assert_eq!(holding.animation_span().unwrap(), None);
    let added = AddedObject {
        name: "Toy".to_owned(),
        shape: toy,
        placement: Mat4d::IDENTITY.into(),
        visible: true,
        instanced: false,
        material: None,
    };
    let paths = holding.replace_added(&[added], &[]).unwrap();
    holding.play(&paths[0], &[], &[], 1.5).unwrap();

    let half = std::f64::consts::FRAC_1_SQRT_2;
    for stage in [&alone, &holding] {
        let drawing = stage.drawing().unwrap();
        let arm = world_of(&drawing, "Arm");
        assert_close(landed(&arm, [0.0; 3]), [1.0 - half, -half, 0.0]);
        assert_close(joint_lands(&drawing, [1.0, 0.0, 0.0]), [2.0, 3.0, 0.0]);
    }
}

#[test]
fn a_wire_drives_an_attribute_over_the_animation_which_goes_on_once_it_lets_go() {
    let folder = tempfile::tempdir().unwrap();
    let toy = folder.path().join("toy.usda");
    std::fs::write(&toy, A_USD_FILE_AT_30_A_SECOND).unwrap();
    let stage = SceneStage::open(&toy, "", &folder.path().join("scratch")).unwrap();
    let (arm, turn) = ("/Toy/Arm", "xformOp:rotateZ");
    let tip =
        |stage: &SceneStage| landed(&world_of(&stage.drawing().unwrap(), "Arm"), [2.0, 0.0, 0.0]);

    stage.play("/", &[], &[], 1.0).unwrap();
    assert_eq!(
        stage.attributes_played_under("/"),
        [
            (arm.to_owned(), turn.to_owned()),
            ("/Toy/Curtain/Moves".to_owned(), "translations".to_owned())
        ]
    );
    stage.drive(arm, turn, WiredValue::Number(180.0)).unwrap();
    stage
        .play("/", &[], &[(arm.to_owned(), turn.to_owned())], 2.0)
        .unwrap();
    assert_close(tip(&stage), [0.0, 0.0, 0.0]);

    stage.stop_driving(arm, turn).unwrap();
    stage.play("/", &[], &[], 2.0).unwrap();
    assert_close(tip(&stage), [1.0, 1.0, 0.0]);
}

/// A cart whose place, turn about its pivot, and size are animated beside a slant that is not, over
/// a wheel that turns in it and a lamp that only rides along.
const A_CART: &str = r#"#usda 1.0
(
    timeCodesPerSecond = 1
)
def Xform "Cart"
{
    double3 xformOp:translate.timeSamples = { 0: (0, 0, 0), 4: (8, 0, 4) }
    float3 xformOp:rotateXYZ:slant = (0, 30, 0)
    double3 xformOp:translate:pivot.timeSamples = { 0: (1, 0, 0), 4: (3, 0, 0) }
    quatf xformOp:orient.timeSamples = { 0: (1, 0, 0, 0), 4: (0, 0, 1, 0) }
    float3 xformOp:scale.timeSamples = { 0: (1, 1, 1), 4: (3, 2, 1) }
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ:slant", "xformOp:translate:pivot", "xformOp:orient", "xformOp:scale", "!invert!xformOp:translate:pivot"]
    def Mesh "Wheel"
    {
        float xformOp:rotateX.timeSamples = { 0: 0, 4: 180 }
        matrix4d xformOp:transform:sway.timeSamples = { 0: ((1,0,0,0),(0,1,0,0),(0,0,1,0),(0,0,0,1)), 4: ((1,0,0,0),(0,1,0,0),(0,0,1,0),(0,2,0,1)) }
        uniform token[] xformOpOrder = ["xformOp:transform:sway", "xformOp:rotateX"]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }
    def SphereLight "Lamp"
    {
        double3 xformOp:translate = (0, 3, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"#;

/// Mental-revert: read from the stage alone, what moves would stand where the second time it was
/// played had it, for the stage is written into only once something reads it.
#[test]
fn what_an_animation_moves_is_placed_as_the_stage_composes_it_whoever_reads_that_first() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("cart.usda");
    std::fs::write(&file, A_CART).unwrap();
    let open = |scratch: &str| SceneStage::open(&file, "", &folder.path().join(scratch)).unwrap();
    let (stage, read_each_time) = (open("scratch"), open("other"));
    stage.play("/", &[], &[], 0.0).unwrap();
    let mut driven = stage.attributes_played_under("/");
    driven.sort();
    let same = |one: &Mat4d, other: &Mat4d| {
        assert!(
            one.0
                .iter()
                .zip(&other.0)
                .all(|(one, other)| (one - other).abs() < 1e-6),
            "{one:?} is not {other:?}"
        );
    };
    let both = ["/Cart/Wheel", "/Cart/Lamp"];
    for seconds in [0.5, 1.0, 1.5, 3.0, 2.0] {
        stage.play("/", &[], &[], seconds).unwrap();
        read_each_time.play("/", &[], &[], seconds).unwrap();
        let placed = stage.worlds_of_the_moved_prims(&driven).unwrap().unwrap();
        assert_eq!(placed.len(), 2);
        for path in both {
            same(
                &placed[path],
                &read_each_time.world_transform_of(path).unwrap(),
            );
        }
    }
    // Read from the stage now, it has it all.
    for path in both {
        same(
            &stage.world_transform_of(path).unwrap(),
            &read_each_time.world_transform_of(path).unwrap(),
        );
    }

    // A wire that takes one of them over is not written over by what was waiting.
    stage.play("/", &[], &[], 3.5).unwrap();
    let wheel = ("/Cart/Wheel".to_owned(), "xformOp:rotateX".to_owned());
    for stage in [&stage, &read_each_time] {
        stage
            .drive(&wheel.0, &wheel.1, WiredValue::Number(10.0))
            .unwrap();
        stage
            .play("/", &[], std::slice::from_ref(&wheel), 2.5)
            .unwrap();
    }
    let placed = stage.worlds_of_the_moved_prims(&driven).unwrap().unwrap();
    for path in both {
        let read = read_each_time.world_transform_of(path).unwrap();
        same(&placed[path], &read);
        same(&stage.world_transform_of(path).unwrap(), &read);
    }

    // Let go of and stopped, everything is back where the file has it.
    stage
        .play("/", &[], std::slice::from_ref(&wheel), 1.0)
        .unwrap();
    stage.stop_playing().unwrap();
    stage.stop_driving(&wheel.0, &wheel.1).unwrap();
    let untouched = open("untouched");
    for path in both {
        same(
            &stage.world_transform_of(path).unwrap(),
            &untouched.world_transform_of(path).unwrap(),
        );
    }
}
