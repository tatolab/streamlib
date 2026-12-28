// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A refused link says what each end gives or needs in plain words, and names the node type that
//! states it converts one into the other.

use super::*;

const IN_THE_PICTURE: &str = "places in the picture";
const IN_THE_SCENE: &str = "places in the scene";

fn tensor() -> PinType {
    PinType::Tensor {}
}

fn detections() -> PinType {
    PinType::ListOf {
        element_type: Box::new(PinType::Bundle {
            name: Some("Detection".to_owned()),
            members: vec![BundleMember {
                name: "left".to_owned(),
                member_type: float(),
                meaning: None,
                default_value: None,
            }],
        }),
    }
}

/// The verdict of a link from `Face.points`, of `output` meaning `given`, to
/// `Copies.positions`, of `input` meaning `needed`.
fn the_verdict_from(
    (output, given): (&PinType, Option<&str>),
    (input, needed): (&PinType, Option<&str>),
    conversions: &[PinConversion],
) -> PinLinkVerdict {
    let mut from = an_output(output);
    (from.node_name, from.port_name, from.meaning) = ("Face", "points", given);
    let mut to = an_input(input);
    (to.end.node_name, to.end.port_name, to.end.meaning) = ("Copies", "positions", needed);
    pin_link_verdict(from, to, conversions)
}

/// A conversion between two of a node type's pins, as `class_name` of a module states it.
fn between_pins(
    class_name: &str,
    (input_port_name, from, takes): (&str, PinType, Option<&str>),
    (output_port_name, to, gives): (&str, PinType, Option<&str>),
) -> PinConversion {
    PinConversion {
        input_port_name: input_port_name.to_owned(),
        input_meaning: takes.map(str::to_owned),
        output_port_name: output_port_name.to_owned(),
        output_meaning: gives.map(str::to_owned),
        names_its_pins: true,
        ..a_conversion(
            NodeClassImportPath::new(format!("scene:{class_name}")).unwrap(),
            from,
            to,
        )
    }
}

fn face_points_to_3d() -> PinConversion {
    between_pins(
        "FacePointsTo3D",
        ("face_points", tensor(), Some(IN_THE_PICTURE)),
        ("positions", tensor(), Some(IN_THE_SCENE)),
    )
}

fn detections_to_boxes(output_port_name: &str, gives: &str) -> PinConversion {
    between_pins(
        "DetectionsToBoxes",
        ("detections", detections(), None),
        (output_port_name, tensor(), Some(gives)),
    )
}

fn the_words_refusing(verdict: &PinLinkVerdict) -> String {
    let PinLinkOutcome::Refused(refusal) = &verdict.outcome else {
        panic!("the link is refused: {verdict:?}");
    };
    refusal.to_string()
}

#[test]
fn face_points_into_positions_are_refused_naming_the_node_that_places_them() {
    let verdict = the_verdict_from(
        (&tensor(), Some(IN_THE_PICTURE)),
        (&tensor(), Some(IN_THE_SCENE)),
        &[
            detections_to_boxes("positions", IN_THE_SCENE),
            face_points_to_3d(),
        ],
    );
    assert_eq!(
        the_words_refusing(&verdict),
        "`Face.points` gives places in the picture. `Copies.positions` needs places in the scene. To fix: place a FacePointsTo3D node (`scene:FacePointsTo3D`) between them, linked through its `face_points` and `positions`"
    );
}

/// Two meanings no node type converts between still connect, with a warning, and so does an end
/// that states none.
#[test]
fn meanings_nothing_converts_between_connect() {
    let differ = the_verdict_from(
        (&tensor(), Some(IN_THE_SCENE)),
        (&tensor(), Some(IN_THE_PICTURE)),
        &[face_points_to_3d()],
    );
    assert_eq!(differ.outcome, PinLinkOutcome::Connects);
    assert_eq!(differ.warnings.len(), 1);
    for (given, needed) in [
        (None, Some(IN_THE_SCENE)),
        (Some(IN_THE_PICTURE), None),
        (Some(IN_THE_SCENE), Some(IN_THE_SCENE)),
    ] {
        let verdict = the_verdict_from(
            (&tensor(), given),
            (&tensor(), needed),
            &[face_points_to_3d()],
        );
        assert_eq!(
            verdict.outcome,
            PinLinkOutcome::Connects,
            "{given:?} to {needed:?}"
        );
        assert!(verdict.warnings.is_empty());
    }
}

#[test]
fn detections_into_positions_are_refused_naming_the_output_that_gives_positions() {
    let conversions = [
        detections_to_boxes("positions", IN_THE_SCENE),
        detections_to_boxes("sizes", "sizes in the scene"),
        face_points_to_3d(),
    ];
    let verdict = the_verdict_from(
        (&detections(), None),
        (&tensor(), Some(IN_THE_SCENE)),
        &conversions,
    );
    assert_eq!(
        the_words_refusing(&verdict),
        "`Face.points` gives a list of Detection. `Copies.positions` needs places in the scene. To fix: place a DetectionsToBoxes node (`scene:DetectionsToBoxes`) between them, linked through its `detections` and `positions`"
    );
}

/// A conversion that says what it gives is named for no input that does not say it needs that.
#[test]
fn a_conversion_giving_a_meaning_is_not_named_for_an_input_that_states_none() {
    let verdict = the_verdict_from(
        (&detections(), None),
        (&tensor(), None),
        &[detections_to_boxes("positions", IN_THE_SCENE)],
    );
    let words = the_words_refusing(&verdict);
    assert!(
        words.ends_with("no node type converts between them"),
        "{words}"
    );
}

#[test]
fn a_picture_into_a_material_is_refused_naming_the_material_node() {
    let material = PinType::Bundle {
        name: Some("MaterialState".to_owned()),
        members: vec![],
    };
    let verdict = the_verdict_from(
        (&texture(&[]), None),
        (&material, Some("a material")),
        &[between_pins(
            "Material",
            ("inputs.0.picture", texture(&[]), None),
            ("material", material.clone(), Some("a material")),
        )],
    );
    assert_eq!(
        the_words_refusing(&verdict),
        "`Face.points` gives a Texture. `Copies.positions` needs a material. To fix: place a Material node (`scene:Material`) between them, linked through its `inputs.0.picture` and `material`"
    );
}

/// Two ends a few words would name alike are each named in full.
#[test]
fn two_ends_of_one_type_name_are_told_apart() {
    let verdict = the_verdict_from(
        (&texture(&[TexturePixelFormat::Nv12]), None),
        (&texture(&[TexturePixelFormat::Rgba8Unorm]), None),
        &[a_conversion(
            NodeClassImportPath::new("nodes:Nv12ToRgba").unwrap(),
            texture(&[TexturePixelFormat::Nv12]),
            texture(&[TexturePixelFormat::Rgba8Unorm]),
        )],
    );
    assert_eq!(
        the_words_refusing(&verdict),
        "`Face.points` gives a Texture (nv12). `Copies.positions` needs a Texture (rgba8_unorm). To fix: place a Nv12ToRgba node (`nodes:Nv12ToRgba`) between them"
    );
}
