// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The formats a shader node's Image is named to be of, by the picture linked into it.

use super::*;
use crate::core::descriptors::{BundleMember, DeclaredPinType, TexturePixelFormat};
use crate::core::graph::{
    InputLinkPortRef, OutputLinkPortRef, the_pin_a_link_out_of_an_output_carries,
};

fn a_picture_of(pixel_formats: &[TexturePixelFormat]) -> PinType {
    PinType::Texture {
        pixel_formats: pixel_formats.to_vec(),
    }
}

/// Process types whose output `video` names what it carries: a light picture, a depth
/// picture, either of the two, a light picture or any other, and a bundle whose member
/// `light` is a light picture.
pub(super) fn sources_naming_the_formats_they_write() -> Vec<NodeDescriptor> {
    let light = a_picture_of(&[TexturePixelFormat::Rgba16Float]);
    let depth = a_picture_of(&[TexturePixelFormat::R32Float]);
    let one_of = |pin_types: Vec<PinType>| PinDeclaration {
        pin_type: DeclaredPinType::OneOf { pin_types },
        ..PinDeclaration::exactly(PinType::Boolean {})
    };
    [
        ("light_source", PinDeclaration::exactly(light.clone())),
        ("depth_source", PinDeclaration::exactly(depth.clone())),
        ("light_or_depth_source", one_of(vec![light.clone(), depth])),
        (
            "light_or_any_picture_source",
            one_of(vec![light.clone(), a_picture_of(&[])]),
        ),
        (
            "bundle_source",
            PinDeclaration::exactly(PinType::Bundle {
                name: None,
                members: vec![BundleMember {
                    name: "light".into(),
                    member_type: light,
                    meaning: None,
                    default_value: None,
                }],
            }),
        ),
    ]
    .into_iter()
    .map(|(name, writes)| {
        a_descriptor(
            &format!("test_projects:{name}"),
            NodeKind::Process,
            &[],
            &[],
        )
        .with_output(PortDescriptor::new("video", "", true, writes))
    })
    .collect()
}

/// The formats output `result` of shader node `node` resolves to in `graph`, as `graph` serves
/// them.
fn the_formats_a_shader_node_writes(graph: &Graph, node: &NodeRunId) -> Vec<TexturePixelFormat> {
    match the_pin_a_link_out_of_an_output_carries(graph, node, "result")
        .unwrap()
        .pin_type
    {
        PinType::Texture { pixel_formats } => pixel_formats,
        other => panic!("a shader node writes a {other}"),
    }
}

/// A chain of shaders writes the kind of picture its first one reads, and what the second
/// picture of a blend is changes nothing.
#[test]
fn a_shader_node_carries_a_float_picture_after_one_and_an_8_bit_one_after_any_other() {
    for (source, written) in [
        (
            "test_projects:light_source",
            vec![TexturePixelFormat::Rgba16Float],
        ),
        (
            "test_projects:depth_source",
            vec![TexturePixelFormat::Rgba8Unorm],
        ),
        // It may write a picture of either format, and a shader node writes each as it reads it.
        (
            "test_projects:light_or_depth_source",
            vec![
                TexturePixelFormat::Rgba16Float,
                TexturePixelFormat::Rgba8Unorm,
            ],
        ),
        ("test_projects:light_or_any_picture_source", vec![]),
        ("test_projects:source", vec![]),
    ] {
        let mut graph = a_graph_resolving_shader_and_process_types();
        let source = add(&mut graph, source);
        let light = add(&mut graph, "test_projects:light_source");
        let tint = add(&mut graph, "test_shaders:tint");
        let blend = add(&mut graph, "test_shaders:blend");
        assert_eq!(the_formats_a_shader_node_writes(&graph, &tint), []);
        link(&mut graph, (&source, "video"), (&tint, "image"));
        link(&mut graph, (&tint, "result"), (&blend, "a"));
        link(&mut graph, (&light, "video"), (&blend, "b"));
        assert_eq!(the_formats_a_shader_node_writes(&graph, &tint), written);
        assert_eq!(the_formats_a_shader_node_writes(&graph, &blend), written);
    }
}

/// Fail-without-fix: follow the whole bundle to the shader node rather than the member linked,
/// and the node is named to write a picture of any format.
#[test]
fn a_shader_node_reading_a_member_of_a_bundle_carries_the_members_format() {
    let mut graph = a_graph_resolving_shader_and_process_types();
    let source = add(&mut graph, "test_projects:bundle_source");
    let tint = add(&mut graph, "test_shaders:tint");
    graph
        .traversal_mut()
        .add_e(
            OutputLinkPortRef::new(&source, "video").at_member(Some("light".into())),
            InputLinkPortRef::new(&tint, "image"),
        )
        .first()
        .expect("the member links");
    assert_eq!(
        the_formats_a_shader_node_writes(&graph, &tint),
        [TexturePixelFormat::Rgba16Float]
    );
}
