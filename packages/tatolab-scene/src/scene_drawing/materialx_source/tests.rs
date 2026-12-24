// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::document::{DocumentImageRead, DocumentRoughness, MaterialXDocument};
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
fn a_document_that_is_not_xml_is_refused_with_why() {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("broken.mtlx");
    for broken in ["<materialx><image></materialx>", "<materialx><image>"] {
        std::fs::write(&document, broken).unwrap();
        assert!(MaterialXDocument::read(&document).is_err(), "{broken}");
    }
    assert!(MaterialXDocument::read(&folder.path().join("absent.mtlx")).is_err());
}
