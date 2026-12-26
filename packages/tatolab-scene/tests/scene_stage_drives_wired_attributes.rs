// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage drives a prim's attribute with a wired number in its wired layer, over
//! the override layer and never saved in it, and lets the attribute go back to its own value.

use std::path::{Path, PathBuf};

use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::{DrivenValue, PoseEdit, SceneStage};

const A_LENS_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def Sphere "Lens"
    {
        color3f tint = (1, 0.5, 0.25)
        float opacity = 1
        bool castShadow = 1
        int sides = 6
        float2 tiling = (2, 3)
        float4 window = (0, 0, 1, 2)
        color3f[] primvars:displayColor = [(0.2, 0.2, 0.2), (0.4, 0.4, 0.4), (0.6, 0.6, 0.6)]
        string label = "lens"
    }
}
"#;

const LENS_TINT_OVERRIDDEN: &str = r#"#usda 1.0
over "World"
{
    over "Lens"
    {
        color3f tint = (0, 1, 0)
    }
}
"#;

fn a_lens(folder: &Path) -> PathBuf {
    let path = folder.join("lens.usda");
    std::fs::write(&path, A_LENS_USDA).unwrap();
    path
}

#[test]
fn a_wired_number_drives_a_color_over_the_override_layer_and_letting_go_restores_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &a_lens(folder.path()),
        LENS_TINT_OVERRIDDEN,
        &folder.path().join("scratch"),
    )
    .unwrap();

    stage.drive("/World/Lens", "tint", 0.75).unwrap();
    let while_driven = stage.driven_value_of("/World/Lens", "tint").unwrap();
    let overrides_while_driven = stage.overrides_usda().unwrap();
    stage.stop_driving("/World/Lens", "tint").unwrap();

    assert_eq!(while_driven, Some(DrivenValue::Triple([0.75; 3])));
    assert!(
        !overrides_while_driven.contains("0.75"),
        "a wired value is never saved: {overrides_while_driven}"
    );
    assert_eq!(
        stage.driven_value_of("/World/Lens", "tint").unwrap(),
        Some(DrivenValue::Triple([0.0, 1.0, 0.0])),
        "the prim keeps its own value, the override layer's"
    );
}

#[test]
fn a_two_or_four_component_attribute_reads_back_what_drives_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();
    let reads = |attribute: &str| stage.driven_value_of("/World/Lens", attribute).unwrap();

    assert_eq!(reads("tiling"), Some(DrivenValue::Pair([2.0, 3.0])));
    assert_eq!(
        reads("window"),
        Some(DrivenValue::Quadruple([0.0, 0.0, 1.0, 2.0]))
    );
    stage.drive("/World/Lens", "tiling", 0.5).unwrap();
    assert_eq!(reads("tiling"), Some(DrivenValue::Pair([0.5; 2])));
}

#[test]
fn a_wired_number_drives_scalar_and_array_attributes_by_their_type() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();

    stage.drive("/World/Lens", "opacity", 0.5).unwrap();
    stage.drive("/World/Lens", "sides", 3.6).unwrap();
    stage
        .drive("/World/Lens", "primvars:displayColor", 0.25)
        .unwrap();

    assert_eq!(
        stage.driven_value_of("/World/Lens", "opacity").unwrap(),
        Some(DrivenValue::Number(0.5))
    );
    assert_eq!(
        stage.driven_value_of("/World/Lens", "sides").unwrap(),
        Some(DrivenValue::Number(4.0)),
        "an int takes the nearest whole number"
    );
    assert_eq!(
        stage
            .driven_value_of("/World/Lens", "primvars:displayColor")
            .unwrap(),
        Some(DrivenValue::Triple([0.25; 3]))
    );
}

#[test]
fn a_wired_number_drives_a_bool_on_from_one_half() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();

    stage.drive("/World/Lens", "castShadow", 0.4).unwrap();
    let below_one_half = stage.driven_value_of("/World/Lens", "castShadow").unwrap();
    stage.drive("/World/Lens", "castShadow", 0.5).unwrap();
    let at_one_half = stage.driven_value_of("/World/Lens", "castShadow").unwrap();

    assert_eq!(below_one_half, Some(DrivenValue::Number(0.0)));
    assert_eq!(at_one_half, Some(DrivenValue::Number(1.0)));
}

#[test]
fn an_attribute_the_prim_lacks_is_driven_as_a_double_and_gone_once_let_go() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();

    stage.drive("/World/Lens", "glow", 2.0).unwrap();
    let while_driven = stage.driven_value_of("/World/Lens", "glow").unwrap();
    stage.stop_driving("/World/Lens", "glow").unwrap();

    assert_eq!(while_driven, Some(DrivenValue::Number(2.0)));
    assert_eq!(stage.driven_value_of("/World/Lens", "glow").unwrap(), None);
}

#[test]
fn a_translate_the_prim_lacks_is_driven_as_a_triple_and_a_move_still_composes_under_it() {
    let folder = tempfile::tempdir().unwrap();
    let lens = a_lens(folder.path());
    let stage = SceneStage::open(&lens, "", &folder.path().join("scratch")).unwrap();

    stage
        .drive("/World/Lens", "xformOp:translate", 2.0)
        .unwrap();
    stage
        .set_pose(
            "/World/Lens",
            PoseEdit {
                translate: Some([1.0, 2.0, 3.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let while_driven = stage
        .pose_of("/World/Lens")
        .unwrap()
        .map(|pose| pose.translate);
    stage
        .stop_driving("/World/Lens", "xformOp:translate")
        .unwrap();

    assert_eq!(
        while_driven,
        Some([2.0; 3]),
        "the wired value is the stronger opinion"
    );
    assert_eq!(
        stage
            .pose_of("/World/Lens")
            .unwrap()
            .map(|pose| pose.translate),
        Some([1.0, 2.0, 3.0])
    );
}

#[test]
fn an_edit_made_while_a_wire_drives_the_prim_saves_the_edit_and_not_the_wired_value() {
    let folder = tempfile::tempdir().unwrap();
    let lens = a_lens(folder.path());
    let stage = SceneStage::open(&lens, "", &folder.path().join("scratch")).unwrap();

    stage.drive("/World/Lens", "tint", 0.5).unwrap();
    stage
        .set_pose(
            "/World/Lens",
            PoseEdit {
                translate: Some([1.0, 2.0, 3.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&lens, &overrides, &folder.path().join("scratch again")).unwrap();

    assert_eq!(
        reopened
            .pose_of("/World/Lens")
            .unwrap()
            .map(|pose| pose.translate),
        Some([1.0, 2.0, 3.0])
    );
    assert_eq!(
        reopened.driven_value_of("/World/Lens", "tint").unwrap(),
        Some(DrivenValue::Triple([1.0, 0.5, 0.25])),
        "a reopened stage holds no wired value until a wire drives it again"
    );
    assert_eq!(std::fs::read_to_string(&lens).unwrap(), A_LENS_USDA);
}

#[test]
fn a_wire_into_an_attribute_no_number_drives_is_refused_naming_its_type() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();

    let refusal = stage.drive("/World/Lens", "label", 1.0).unwrap_err();

    assert!(
        matches!(refusal, SceneRefusal::NotDrivenByANumber { .. }),
        "{refusal}"
    );
    assert!(refusal.to_string().contains("is a string"), "{refusal}");
}

#[test]
fn a_wire_into_a_prim_the_scene_lacks_is_refused_and_letting_it_go_is_no_failure() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&a_lens(folder.path()), "", &folder.path().join("scratch")).unwrap();

    let refusal = stage.drive("/World/Sofa", "tint", 1.0).unwrap_err();

    assert!(
        matches!(refusal, SceneRefusal::NoSuchPrim { .. }),
        "{refusal}"
    );
    stage.stop_driving("/World/Sofa", "tint").unwrap();
}

#[test]
fn a_light_casts_the_shadow_its_attributes_say_authored_or_wired() {
    let folder = tempfile::tempdir().unwrap();
    let lit = folder.path().join("lit.usda");
    std::fs::write(
        &lit,
        r#"#usda 1.0
def SphereLight "Plain"
{
}

def SphereLight "Unshadowed"
{
    bool inputs:shadow:enable = 0
    float inputs:shadow:softness = 2.5
}
"#,
    )
    .unwrap();
    let stage = SceneStage::open(&lit, "", &folder.path().join("scratch")).unwrap();
    let shadow_of = |light: usize| {
        let light = &stage.drawing().unwrap().lights[light];
        (light.casts_shadow, light.shadow_softness)
    };

    assert_eq!(shadow_of(0), (true, 1.0), "a light that authors nothing");
    assert_eq!(shadow_of(1), (false, 2.5));

    stage.drive("/Plain", "inputs:shadow:enable", 0.0).unwrap();
    stage
        .drive("/Plain", "inputs:shadow:softness", -4.0)
        .unwrap();
    assert_eq!(
        shadow_of(0),
        (false, 0.0),
        "wired off, and no edge is harder than hard"
    );

    stage
        .drive("/Unshadowed", "inputs:shadow:enable", 1.0)
        .unwrap();
    assert_eq!(shadow_of(1), (true, 2.5));

    stage
        .stop_driving("/Plain", "inputs:shadow:enable")
        .unwrap();
    stage
        .stop_driving("/Plain", "inputs:shadow:softness")
        .unwrap();
    assert_eq!(shadow_of(0), (true, 1.0), "let go of, as it was");
}
