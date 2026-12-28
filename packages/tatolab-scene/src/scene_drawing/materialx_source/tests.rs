// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::GivenMaterialXValue;
use super::document::{DocumentHeights, DocumentImageRead, DocumentRoughness, MaterialXDocument};
use crate::scene_drawing::{TextureChannel, TextureWrap};

fn the_document(inside: &str) -> MaterialXDocument {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("made.mtlx");
    std::fs::write(
        &document,
        format!(
            r#"<?xml version="1.0"?>
<materialx version="1.39" fileprefix="textures/">
{inside}
  <surfacematerial name="other" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="elsewhere" />
  </surfacematerial>
  <surfacematerial name="made" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
    <input name="displacementshader" type="displacementshader" nodename="raised" />
  </surfacematerial>
</materialx>
"#
        ),
    )
    .unwrap();
    MaterialXDocument::read(&document).unwrap()
}

fn roughness_of(inside: &str) -> Option<DocumentRoughness> {
    the_document(inside).reflected_roughness(Some("made"))
}

fn an_image(file: &str, channel: TextureChannel) -> Option<DocumentRoughness> {
    Some(DocumentRoughness::Image(DocumentImageRead {
        file: file.to_owned(),
        channel,
        srgb: false,
        wrap: [TextureWrap::Repeat; 2],
        at_the_surfaces_own_coordinates: true,
    }))
}

#[test]
fn a_roughness_is_its_value_or_the_one_its_kind_of_surface_starts_at() {
    assert_eq!(
        roughness_of(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" value="0.05" />
               </standard_surface>"#
        ),
        Some(DocumentRoughness::Value(0.05))
    );
    for (category, starts_at) in [
        ("standard_surface", 0.2),
        ("open_pbr_surface", 0.3),
        ("gltf_pbr", 1.0),
        ("disney_principled", 0.5),
        ("UsdPreviewSurface", 0.5),
    ] {
        assert_eq!(
            roughness_of(&format!(
                r#"<{category} name="surface" type="surfaceshader" />"#
            )),
            Some(DocumentRoughness::Value(starts_at)),
            "{category}"
        );
    }
    assert_eq!(
        roughness_of(r#"<surface_unlit name="surface" type="surfaceshader" />"#),
        None
    );
}

#[test]
fn a_roughness_read_from_an_image_names_the_image_and_the_channel_that_reaches_it() {
    assert_eq!(
        roughness_of(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="rough" />
               </standard_surface>
               <image name="rough" type="float">
                 <input name="file" type="filename" value="rough.png" />
               </image>"#
        ),
        an_image("textures/rough.png", TextureChannel::R)
    );
    // As a glTF's packed image comes over: through a graph, whose output takes one channel.
    assert_eq!(
        roughness_of(
            r#"<gltf_pbr name="surface" type="surfaceshader">
                 <input name="roughness" type="float" nodegraph="packed" output="rough_out" />
               </gltf_pbr>
               <nodegraph name="packed">
                 <input name="file" type="filename" value="arm.png" />
                 <image name="arm" type="vector3">
                   <input name="file" type="filename" interfacename="file" />
                 </image>
                 <separate3 name="split" type="multioutput">
                   <input name="in" type="vector3" nodename="arm" />
                 </separate3>
                 <output name="metal_out" type="float" nodename="split" output="outz" />
                 <output name="rough_out" type="float" nodename="split" output="outy" />
               </nodegraph>"#
        ),
        an_image("textures/arm.png", TextureChannel::G)
    );
    assert_eq!(
        roughness_of(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="taken" />
               </standard_surface>
               <extract name="taken" type="float">
                 <input name="in" type="color3" nodename="arm" />
                 <input name="index" type="integer" value="2" />
               </extract>
               <image name="arm" type="color3">
                 <input name="file" type="filename" value="arm.png" />
               </image>"#
        ),
        an_image("textures/arm.png", TextureChannel::B)
    );
}

#[test]
fn an_image_tiled_or_read_at_other_coordinates_says_so_and_a_computed_roughness_is_none() {
    let read_with = |inputs: &str| {
        let read = roughness_of(&format!(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="rough" />
               </standard_surface>
               <texcoord name="own" type="vector2" />
               <multiply name="scaled" type="vector2">
                 <input name="in1" type="vector2" nodename="own" />
                 <input name="in2" type="float" value="4" />
               </multiply>
               <tiledimage name="rough" type="float">
                 <input name="file" type="filename" value="rough.png" />
                 {inputs}
               </tiledimage>"#
        ));
        let Some(DocumentRoughness::Image(read)) = read else {
            panic!("an image: {read:?}");
        };
        read.at_the_surfaces_own_coordinates
    };
    assert!(read_with(
        r#"<input name="uvtiling" type="vector2" value="1.0, 1.0" />"#
    ));
    assert!(read_with(
        r#"<input name="texcoord" type="vector2" nodename="own" />"#
    ));
    assert!(!read_with(
        r#"<input name="uvtiling" type="vector2" value="4.0, 4.0" />"#
    ));
    assert!(!read_with(
        r#"<input name="texcoord" type="vector2" nodename="scaled" />"#
    ));

    assert_eq!(
        roughness_of(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="mixed" />
               </standard_surface>
               <mix name="mixed" type="float" />"#
        ),
        None
    );
}

/// The roughness of a surface whose graph holds `nodes`, the last of them `taken`, and takes
/// `inputs` of its own.
fn roughness_through_a_graph(inputs: &str, nodes: &str) -> Option<DocumentRoughness> {
    roughness_of(&format!(
        r#"<standard_surface name="surface" type="surfaceshader">
             <input name="specular_roughness" type="float" nodegraph="detail" output="out" />
           </standard_surface>
           <nodegraph name="detail">
             {inputs}
             {nodes}
             <output name="out" type="float" nodename="taken" />
           </nodegraph>"#
    ))
}

#[test]
fn one_number_made_into_a_color_is_the_same_in_each_of_its_channels() {
    let taking = |held: &str, index: usize| {
        roughness_through_a_graph(
            "",
            &format!(
                r#"<image name="held" type="{held}">
                     <input name="file" type="filename" value="rough.png" />
                   </image>
                   <convert name="made" type="color4">
                     <input name="in" type="{held}" nodename="held" />
                   </convert>
                   <extract name="taken" type="float">
                     <input name="in" type="color4" nodename="made" />
                     <input name="index" type="integer" value="{index}" />
                   </extract>"#
            ),
        )
    };
    assert_eq!(
        taking("float", 1),
        an_image("textures/rough.png", TextureChannel::R)
    );
    assert_eq!(
        taking("color3", 1),
        an_image("textures/rough.png", TextureChannel::G)
    );
    assert_eq!(taking("color3", 3), None, "an alpha its image has none of");
}

#[test]
fn an_index_written_as_a_decimal_number_takes_the_nearest_channel() {
    let taking = |index: &str| {
        roughness_of(&format!(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="taken" />
               </standard_surface>
               <extract name="taken" type="float">
                 <input name="in" type="color3" nodename="arm" />
                 <input name="index" type="integer" value="{index}" />
               </extract>
               <image name="arm" type="color3">
                 <input name="file" type="filename" value="arm.png" />
               </image>"#
        ))
    };
    assert_eq!(
        taking("1.0"),
        an_image("textures/arm.png", TextureChannel::G)
    );
    assert_eq!(taking("-1"), None);
    assert_eq!(taking("nan"), None);
}

#[test]
fn what_a_graphs_own_input_gives_is_read_and_what_is_computed_is_not_guessed() {
    let nodes = r#"<image name="arm" type="vector3">
                     <input name="file" type="filename" value="arm.png" />
                     <input name="uaddressmode" type="string" interfacename="across" />
                   </image>
                   <extract name="taken" type="float">
                     <input name="in" type="vector3" nodename="arm" />
                     <input name="index" type="integer" interfacename="component" />
                   </extract>"#;
    let across = r#"<input name="across" type="string" value="clamp" />"#;
    let component = r#"<input name="component" type="integer" value="1" />"#;
    let Some(DocumentRoughness::Image(read)) =
        roughness_through_a_graph(&format!("{across}{component}"), nodes)
    else {
        panic!("an image");
    };
    assert_eq!(read.channel, TextureChannel::G);
    assert_eq!(read.wrap, [TextureWrap::Clamp, TextureWrap::Repeat]);

    let computed = r#"<input name="component" type="integer" nodename="elsewhere" />"#;
    assert_eq!(
        roughness_through_a_graph(&format!("{across}{computed}"), nodes),
        None
    );
    let computed = r#"<input name="across" type="string" nodename="elsewhere" />"#;
    assert_eq!(
        roughness_through_a_graph(&format!("{computed}{component}"), nodes),
        None
    );
}

#[test]
fn only_an_image_of_colors_is_made_linear_and_by_the_colorspace_in_force() {
    let read = |held: &str, graph_space: &str, file_space: &str, index: usize| {
        roughness_of(&format!(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodegraph="detail" />
               </standard_surface>
               <nodegraph name="detail" {graph_space}>
                 <image name="arm" type="{held}">
                   <input name="file" type="filename" value="arm.png" {file_space} />
                 </image>
                 <extract name="taken" type="float">
                   <input name="in" type="{held}" nodename="arm" />
                   <input name="index" type="integer" value="{index}" />
                 </extract>
                 <output name="out" type="float" nodename="taken" />
               </nodegraph>"#
        ))
        .map(|read| match read {
            DocumentRoughness::Image(read) => read.srgb,
            value => panic!("an image: {value:?}"),
        })
    };
    let srgb = r#"colorspace="srgb_texture""#;
    let linear = r#"colorspace="lin_rec709""#;
    assert_eq!(read("color3", "", srgb, 1), Some(true));
    assert_eq!(read("color3", srgb, "", 1), Some(true));
    assert_eq!(read("color3", srgb, linear, 1), Some(false));
    assert_eq!(read("color3", "", "", 1), Some(false));
    assert_eq!(read("vector3", "", srgb, 1), Some(false));
    assert_eq!(read("color4", "", srgb, 3), Some(false), "its alpha");
    assert_eq!(read("color3", "", r#"colorspace="lin_ap1""#, 1), None);
}

#[test]
fn a_connection_that_loops_is_no_roughness() {
    assert_eq!(
        roughness_of(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="round" />
               </standard_surface>
               <dot name="round" type="float">
                 <input name="in" type="float" nodename="round" />
               </dot>"#
        ),
        None
    );
}

#[test]
fn a_documents_image_files_are_named_after_the_fileprefix_in_force_each_once() {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("parquet.mtlx");
    std::fs::write(
        &document,
        r#"<?xml version="1.0"?>
<materialx version="1.39" fileprefix="./">
  <image name="color" type="color3">
    <input name="file" type="filename" value="parquet_diff.jpg" />
  </image>
  <nodegraph name="detail" fileprefix="textures/">
    <image name="normal" type="vector3">
      <input name="file" type="filename" value="parquet_nor_gl.jpg" />
      <input name="default" type="vector3" value="0.5, 0.5, 1.0" />
    </image>
  </nodegraph>
  <image name="color_again" type="color3">
    <input name="file" type="filename" value="parquet_diff.jpg" />
  </image>
  <image name="unset" type="float">
    <input name="file" type="filename" value="" />
  </image>
</materialx>
"#,
    )
    .unwrap();

    assert_eq!(
        MaterialXDocument::read(&document).unwrap().image_files(),
        vec!["./parquet_diff.jpg", "textures/parquet_nor_gl.jpg"]
    );
}

#[test]
fn a_document_that_is_not_xml_or_is_nested_past_use_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("broken.mtlx");
    let deep = format!("{}{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
    for broken in [
        "<materialx><image></materialx>",
        "<materialx><image>",
        &deep,
    ] {
        std::fs::write(&document, broken).unwrap();
        assert!(MaterialXDocument::read(&document).is_err(), "{broken:.40}");
    }
    assert!(MaterialXDocument::read(&folder.path().join("absent.mtlx")).is_err());
}

/// The heights of a material raised 0.02 by the output of a node graph holding `inside`.
fn heights_of(inside: &str) -> Option<DocumentHeights> {
    the_document(&format!(
        r#"<nodegraph name="NG_brick">
             <texcoord name="st" type="vector2" />
             {inside}
             <output name="heights_out" type="float" nodename="heights" />
           </nodegraph>
           <displacement name="raised" type="displacementshader">
             <input name="displacement" type="float" nodegraph="NG_brick" output="heights_out" />
             <input name="scale" type="float" value="0.02" />
           </displacement>"#
    ))
    .heights(Some("made"))
}

#[test]
fn a_displacements_heights_are_its_image_as_it_is_placed_and_scaled() {
    let image = |more: &str, category: &str| {
        heights_of(&format!(
            r#"<{category} name="heights" type="float">
                 <input name="file" type="filename" value="height.png" />
                 <input name="texcoord" type="vector2" nodename="st" />
                 {more}
               </{category}>"#
        ))
    };

    assert_eq!(
        image("", "image"),
        Some(DocumentHeights {
            file: "textures/height.png".to_owned(),
            scale: 0.02,
            tiling: [1.0; 2],
            offset: [0.0; 2],
        })
    );
    let tiled = image(
        r#"<input name="uvtiling" type="vector2" value="3, 2" />
           <input name="uvoffset" type="vector2" value="0.5, 0" />
           <input name="realworldimagesize" type="vector2" value="2, 1" />
           <input name="realworldtilesize" type="vector2" value="1, 4" />"#,
        "tiledimage",
    )
    .unwrap();
    assert_eq!((tiled.tiling, tiled.offset), ([1.5, 8.0], [0.25, 0.0]));
    let evenly = image(
        r#"<input name="uvtiling" type="vector2" value="3" />"#,
        "tiledimage",
    );
    assert_eq!(evenly.unwrap().tiling, [3.0; 2], "one number is both");
}

#[test]
fn heights_no_single_image_gives_are_none() {
    assert_eq!(
        heights_of(r#"<noise2d name="heights" type="float" />"#),
        None
    );
    assert_eq!(
        heights_of(
            r#"<place2d name="turned" type="vector2" />
               <image name="heights" type="float">
                 <input name="file" type="filename" value="height.png" />
                 <input name="texcoord" type="vector2" nodename="turned" />
               </image>"#
        ),
        None
    );
    assert_eq!(the_document("").heights(Some("made")), None);
}

#[test]
fn a_given_value_of_as_many_numbers_as_its_input_does_not_take_is_left_out() {
    let roughness_given = |written: &str, numbers: &[f64]| {
        let mut document = the_document(&format!(
            r#"<standard_surface name="surface" type="surfaceshader">{written}</standard_surface>"#
        ));
        document.give(&GivenMaterialXValue {
            input: "surface:specular_roughness".to_owned(),
            numbers: numbers.to_vec(),
        });
        document.reflected_roughness(Some("made"))
    };
    let input = r#"<input name="specular_roughness" type="float" value="0.05" />"#;
    for (written, its_own) in [(input, 0.05), ("", 0.2)] {
        assert_eq!(
            [&[0.8][..], &[0.8, 0.3]].map(|numbers| roughness_given(written, numbers)),
            [0.8, its_own].map(|value| Some(DocumentRoughness::Value(value))),
        );
    }
}

#[test]
fn a_number_given_to_a_file_or_too_large_for_a_shader_is_left_out() {
    let mut document = the_document(
        r#"<image name="picture" type="color3">
             <input name="file" type="filename" value="picture.png" />
           </image>
           <standard_surface name="surface" type="surfaceshader">
             <input name="specular_roughness" type="float" value="0.05" />
           </standard_surface>"#,
    );
    let files = document.image_files();
    for (input, number) in [("picture:file", 0.5), ("surface:specular_roughness", 1e39)] {
        document.give(&GivenMaterialXValue {
            input: input.to_owned(),
            numbers: vec![number],
        });
    }

    assert_eq!(document.image_files(), files);
    assert_eq!(
        document.reflected_roughness(Some("made")),
        Some(DocumentRoughness::Value(0.05))
    );
}

#[test]
fn a_tiling_given_to_an_image_whose_document_writes_none_moves_where_it_is_read() {
    let read_with = |tiling: &[f64]| {
        let mut document = the_document(
            r#"<standard_surface name="surface" type="surfaceshader">
                 <input name="specular_roughness" type="float" nodename="rough" />
               </standard_surface>
               <tiledimage name="rough" type="float">
                 <input name="file" type="filename" value="rough.png" />
               </tiledimage>"#,
        );
        document.give(&GivenMaterialXValue {
            input: "rough:uvtiling".to_owned(),
            numbers: tiling.to_vec(),
        });
        let Some(DocumentRoughness::Image(read)) = document.reflected_roughness(Some("made"))
        else {
            panic!("an image");
        };
        read.at_the_surfaces_own_coordinates
    };
    assert!(!read_with(&[2.0, 2.0]));
    assert!(read_with(&[1.0, 1.0]));
    assert!(
        read_with(&[2.0, 2.0, 2.0]),
        "three numbers are not its value"
    );
}
