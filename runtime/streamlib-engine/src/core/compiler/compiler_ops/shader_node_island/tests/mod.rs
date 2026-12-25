// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

mod shader_node_viewers;

use super::super::function_node_island::tests::{a_function_node_type, add_a_node, link};
use super::super::function_node_island::{HowALinkIsWired, how_a_link_is_wired};
use super::super::shader_node_island_program::tests::shader_program;
use super::*;
use crate::core::compiler::compiler_ops::running_node_restart::forget_the_build_of_each_node_restarted;
use crate::core::descriptors::{
    NodeClassImportPath, NodeClassShortName, NodeDescriptor, PortDescriptor,
};
use crate::core::descriptors::{PinDeclaration, PinType, TexturePixelFormat};
use crate::core::graph::{
    GraphEdgeWithComponents, NodeMetrics, PendingDeletionComponent,
    the_pin_a_link_out_of_an_output_carries,
};
use crate::core::nodes::NodeState;
use crate::core::nodes::{HowANodeOfADescribedTypeRuns, NodeTypesOneProjectResolves};
use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

fn a_descriptor(
    import_path: &str,
    node_kind: NodeKind,
    inputs: &[(&str, PinType)],
    outputs: &[&str],
) -> NodeDescriptor {
    let import_path = NodeClassImportPath::new(import_path).unwrap();
    let short_name = import_path.as_str().rsplit(':').next().unwrap().to_string();
    let mut descriptor = NodeDescriptor::new(
        NodeClassShortName::new(short_name).unwrap(),
        import_path,
        "a node type for a test",
    );
    descriptor.node_kind = node_kind;
    for (port, pin_type) in inputs {
        descriptor = descriptor.with_input(
            PortDescriptor::new(*port, "", true, PinDeclaration::exactly(pin_type.clone()))
                .with_delivery_profile("newest"),
        );
    }
    for port in outputs {
        descriptor = descriptor.with_output(PortDescriptor::new(
            *port,
            "",
            true,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: Vec::new(),
            }),
        ));
    }
    descriptor
}

fn a_constructor_that_builds_nothing() -> crate::core::nodes::DynamicNodeConstructorFn {
    Box::new(|node| {
        Err(Error::Configuration(format!(
            "`{}` builds no node in this test",
            node.id
        )))
    })
}

/// A graph resolving `source` and `sink`, two process types carrying
/// Images, `tint`, `blur` and `blend`, three shader types, `programless`, a
/// shader type the project holds no program for, and `lfo`, a function node
/// type.
fn a_graph_resolving_shader_and_process_types() -> Graph {
    let node_types = NodeTypesOneProjectResolves::new();
    for descriptor in [
        a_descriptor("test_projects:source", NodeKind::Process, &[], &["video"]),
        a_descriptor(
            "test_projects:sink",
            NodeKind::Process,
            &[(
                "video",
                PinType::Texture {
                    pixel_formats: Vec::new(),
                },
            )],
            &[],
        ),
    ] {
        node_types
            .register_a_type_described_in_this_projects_node_interpreter(
                descriptor,
                HowANodeOfADescribedTypeRuns::AsANodeItsConstructorBuilds(
                    a_constructor_that_builds_nothing(),
                ),
            )
            .unwrap();
    }
    for (import_path, pixel_format) in [
        (
            "test_projects:light_source",
            TexturePixelFormat::Rgba16Float,
        ),
        ("test_projects:depth_source", TexturePixelFormat::R32Float),
    ] {
        let mut descriptor = a_descriptor(import_path, NodeKind::Process, &[], &[]);
        descriptor = descriptor.with_output(PortDescriptor::new(
            "video",
            "",
            true,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: vec![pixel_format],
            }),
        ));
        node_types
            .register_a_type_described_in_this_projects_node_interpreter(
                descriptor,
                HowANodeOfADescribedTypeRuns::AsANodeItsConstructorBuilds(
                    a_constructor_that_builds_nothing(),
                ),
            )
            .unwrap();
    }
    for (function_name, image_ports, float_ports, slang_body) in [
        (
            "tint",
            &["image"][..],
            &["amount"][..],
            "return image.pixel * amount;",
        ),
        (
            "blur",
            &["image"][..],
            &[][..],
            "return image.sample(float2(0.5, 0.5));",
        ),
        (
            "blend",
            &["a", "b"][..],
            &[][..],
            "return lerp(a.pixel, b.pixel, 0.5);",
        ),
    ] {
        let inputs: Vec<(&str, PinType)> = image_ports
            .iter()
            .map(|port| {
                (
                    *port,
                    PinType::Texture {
                        pixel_formats: Vec::new(),
                    },
                )
            })
            .chain(
                float_ports
                    .iter()
                    .map(|port| (*port, PinType::Float { exact_size: None })),
            )
            .collect();
        node_types
            .register_a_type_described_in_this_projects_node_interpreter(
                a_descriptor(
                    &format!("test_shaders:{function_name}"),
                    NodeKind::Shader,
                    &inputs,
                    &["result"],
                ),
                HowANodeOfADescribedTypeRuns::OnTheNativeShaderEvaluatorOfItsIsland {
                    shader_node_program: shader_program(
                        function_name,
                        slang_body,
                        image_ports,
                        float_ports,
                    ),
                    evaluator_of_the_island_it_hosts: a_constructor_that_builds_nothing(),
                },
            )
            .unwrap();
    }
    node_types
        .register_a_type_described_in_this_projects_node_interpreter(
            a_descriptor(
                "test_shaders:programless",
                NodeKind::Shader,
                &[(
                    "image",
                    PinType::Texture {
                        pixel_formats: Vec::new(),
                    },
                )],
                &["result"],
            ),
            HowANodeOfADescribedTypeRuns::AsANodeItsConstructorBuilds(
                a_constructor_that_builds_nothing(),
            ),
        )
        .unwrap();
    node_types
        .register_a_type_described_in_this_projects_node_interpreter(
            a_function_node_type("test_ops:lfo", &[], &["result"]),
            HowANodeOfADescribedTypeRuns::InsideTheReadOfEachNodeItFeeds {
                node_once_promoted_to_its_own_process: a_constructor_that_builds_nothing(),
            },
        )
        .unwrap();
    crate::core::test_support::ensure_test_mocks_registered();
    Graph::new_resolving_node_types_through(Arc::new(node_types))
}

fn add(graph: &mut Graph, import_path: &str) -> NodeRunId {
    add_a_node(graph, import_path, serde_json::json!({}))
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

struct SourceIntoTintIntoBlurIntoTintIntoSink {
    graph: Graph,
    source: NodeRunId,
    tint: NodeRunId,
    blur: NodeRunId,
    tint_again: NodeRunId,
    sink: NodeRunId,
    links: Vec<LinkUniqueId>,
}

fn source_into_tint_into_blur_into_tint_into_sink() -> SourceIntoTintIntoBlurIntoTintIntoSink {
    let mut graph = a_graph_resolving_shader_and_process_types();
    let source = add(&mut graph, "test_projects:source");
    let tint = add(&mut graph, "test_shaders:tint");
    let blur = add(&mut graph, "test_shaders:blur");
    let tint_again = add(&mut graph, "test_shaders:tint");
    let sink = add(&mut graph, "test_projects:sink");
    let links = vec![
        link(&mut graph, (&source, "video"), (&tint, "image")),
        link(&mut graph, (&tint, "result"), (&blur, "image")),
        link(&mut graph, (&blur, "result"), (&tint_again, "image")),
        link(&mut graph, (&tint_again, "result"), (&sink, "video")),
    ];
    SourceIntoTintIntoBlurIntoTintIntoSink {
        graph,
        source,
        tint,
        blur,
        tint_again,
        sink,
        links,
    }
}

#[test]
fn a_shader_chain_is_one_island_evaluated_by_the_node_whose_image_leaves_it() {
    let comp = source_into_tint_into_blur_into_tint_into_sink();
    for member in [&comp.tint, &comp.blur, &comp.tint_again] {
        assert_eq!(
            the_host_of_the_shader_node_island_of(&comp.graph, member),
            comp.tint_again
        );
    }
    assert!(is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.tint
    ));
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.tint_again
    ));
    let (island, member_nodes) =
        the_shader_node_island_hosted_by(&comp.graph, &comp.tint_again).unwrap();
    assert_eq!(
        member_nodes,
        [
            comp.tint.clone(),
            comp.blur.clone(),
            comp.tint_again.clone()
        ]
    );
    assert_eq!(
        island.the_input_port_each_evaluation_waits_on(),
        the_host_input_port_a_fused_shader_node_input_is_read_at(
            &comp.tint_again,
            &comp.tint,
            "image"
        )
        .port_name()
    );
}

/// A link is wired as its islands were placed, so a link a live edit removes is unwired as it
/// was wired, whatever the edit leaves.
#[test]
fn links_inside_an_island_are_calls_and_a_link_into_a_fused_node_reads_at_its_host() {
    let mut comp = the_chain_placed_and_running();
    let second_sink = add(&mut comp.graph, "test_projects:sink");
    link(
        &mut comp.graph,
        (&comp.blur, "result"),
        (&second_sink, "video"),
    );
    remove_live(&mut comp.graph, &comp.links[1]);
    let how_each_link_is_wired: Vec<HowALinkIsWired> = comp
        .links
        .iter()
        .map(|link_id| how_a_link_is_wired(&comp.graph, link_id).unwrap())
        .collect();
    assert_eq!(
        how_each_link_is_wired,
        [
            HowALinkIsWired::ThroughAChannelIntoTheHostOfItsShaderNodeIsland(
                the_host_input_port_a_fused_shader_node_input_is_read_at(
                    &comp.tint_again,
                    &comp.tint,
                    "image"
                )
            ),
            HowALinkIsWired::AsACallInsideAShaderNodeIsland,
            HowALinkIsWired::AsACallInsideAShaderNodeIsland,
            HowALinkIsWired::ThroughAChannel,
        ]
    );
}

#[test]
fn a_shader_whose_image_fans_out_or_reaches_a_non_shader_node_is_not_fused() {
    let mut comp = source_into_tint_into_blur_into_tint_into_sink();
    let second_sink = add(&mut comp.graph, "test_projects:sink");
    link(
        &mut comp.graph,
        (&comp.tint, "result"),
        (&second_sink, "video"),
    );
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.tint
    ));
    assert_eq!(
        the_host_of_the_shader_node_island_of(&comp.graph, &comp.tint),
        comp.tint
    );
    assert_eq!(
        the_host_of_the_shader_node_island_of(&comp.graph, &comp.blur),
        comp.tint_again
    );
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.source
    ));
}

#[test]
fn placing_the_islands_hands_the_island_to_its_host_and_its_group_to_every_member() {
    let mut comp = source_into_tint_into_blur_into_tint_into_sink();
    let every_node = [
        comp.source.clone(),
        comp.tint.clone(),
        comp.blur.clone(),
        comp.tint_again.clone(),
        comp.sink.clone(),
    ];
    let placed = place_each_shader_node_island_on_its_host(&mut comp.graph, &every_node).unwrap();
    assert_eq!(
        placed.fused_into_another,
        HashSet::from([comp.tint.clone(), comp.blur.clone()])
    );
    assert!(placed.in_a_cycle_no_node_evaluates.is_empty());
    let host = comp.graph.traversal().v(&comp.tint_again).first().unwrap();
    let hosted = host.get::<ShaderNodeIslandHostedHereComponent>().unwrap();
    assert_eq!(hosted.island.members().len(), 3);
    for member in [&comp.tint, &comp.blur, &comp.tint_again] {
        let node = comp.graph.traversal().v(member).first().unwrap();
        let fused_group = node.get::<ShaderNodeFusedGroupComponent>().unwrap();
        assert!(Arc::ptr_eq(&fused_group.0, &hosted.fused_group));
    }
    let rendered = comp
        .graph
        .traversal()
        .v(&comp.tint)
        .first()
        .unwrap()
        .render_components();
    let rendered = serde_json::to_value(rendered).unwrap();
    assert_eq!(
        rendered["fused_group"]["evaluated_by"],
        comp.graph
            .traversal()
            .v(&comp.tint_again)
            .first()
            .unwrap()
            .display_name
    );
}

fn sorted<T: Ord + Clone>(items: &[T]) -> Vec<T> {
    let mut sorted = items.to_vec();
    sorted.sort();
    sorted
}

/// The chain of [`source_into_tint_into_blur_into_tint_into_sink`], placed as a running comp
/// places it.
fn the_chain_placed_and_running() -> SourceIntoTintIntoBlurIntoTintIntoSink {
    let mut comp = source_into_tint_into_blur_into_tint_into_sink();
    let every_node = [
        comp.source.clone(),
        comp.tint.clone(),
        comp.blur.clone(),
        comp.tint_again.clone(),
        comp.sink.clone(),
    ];
    place_each_shader_node_island_on_its_host(&mut comp.graph, &every_node).unwrap();
    comp
}

/// Mark `link_id` pending deletion, as a live edit removing it leaves it until its compile.
fn remove_live(graph: &mut Graph, link_id: &LinkUniqueId) {
    graph
        .traversal_mut()
        .e(link_id)
        .first_mut()
        .unwrap()
        .insert(PendingDeletionComponent);
}

/// Take what a live edit removed out of the graph, then place the running nodes it placed anew
/// with the nodes it adds, and hand each running host its island, as the compile does.
fn compile_the_placement(
    graph: &mut Graph,
    placed_anew: &ShaderNodeIslandsALiveEditPlacesAnew,
    nodes_to_add: &[NodeRunId],
) {
    let removed: Vec<LinkUniqueId> = graph
        .traversal()
        .e(())
        .iter()
        .filter(|link| !graph.stands(link))
        .map(|link| link.id.clone())
        .collect();
    for link_id in &removed {
        graph.traversal_mut().e(link_id).drop();
    }
    forget_the_build_of_each_node_restarted(graph, &placed_anew.nodes_whose_place_changes);
    let nodes_to_place = [nodes_to_add, &placed_anew.the_running_nodes_placed_anew()].concat();
    place_each_shader_node_island_on_its_host(graph, &nodes_to_place).unwrap();
    hand_each_running_host_the_island_placed_on_it(
        graph,
        &placed_anew.hosts_handed_their_island_anew,
    );
}

/// The hand-over slot of the host `host_id`.
fn the_hand_over_of(
    graph: &Graph,
    host_id: &NodeRunId,
) -> Arc<ShaderNodeIslandHandedToItsEvaluator> {
    Arc::clone(
        &graph
            .traversal()
            .v(host_id)
            .first()
            .unwrap()
            .get::<ShaderNodeIslandHostedHereComponent>()
            .unwrap()
            .handed_to_its_evaluator,
    )
}

fn the_name_of(graph: &Graph, node_id: &NodeRunId) -> String {
    graph
        .traversal()
        .v(node_id)
        .first()
        .unwrap()
        .display_name
        .clone()
}

/// A shader node added inside a running fused group is placed in it, and the group's host,
/// still the same node, is handed the group with it, so nothing is stopped or built again: the
/// links into the group are read where they were.
///
/// Mental-revert: restarting the island stops and builds again its host, `tint_again`.
#[test]
fn a_shader_node_added_inside_a_running_group_is_handed_to_its_host_restarting_nothing() {
    let mut comp = the_chain_placed_and_running();
    let hand_over_before = the_hand_over_of(&comp.graph, &comp.tint_again);
    let vignette = add(&mut comp.graph, "test_shaders:tint");
    let tint_into_blur = comp.links[1].clone();
    remove_live(&mut comp.graph, &tint_into_blur);
    let tint_into_vignette = link(
        &mut comp.graph,
        (&comp.tint, "result"),
        (&vignette, "image"),
    );
    let vignette_into_blur = link(
        &mut comp.graph,
        (&vignette, "result"),
        (&comp.blur, "image"),
    );

    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        std::slice::from_ref(&vignette),
        &[],
        &[tint_into_blur, tint_into_vignette, vignette_into_blur],
        &[],
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![comp.tint_again.clone()],
            fused_nodes_placed_anew: sorted(&[comp.tint.clone(), comp.blur.clone()]),
            nodes_whose_place_changes: Vec::new(),
            links_wired_anew: Vec::new(),
        }
    );

    compile_the_placement(
        &mut comp.graph,
        &placed_anew,
        std::slice::from_ref(&vignette),
    );
    let hand_over_after = the_hand_over_of(&comp.graph, &comp.tint_again);
    assert!(
        Arc::ptr_eq(&hand_over_before, &hand_over_after),
        "the evaluator already running on the host takes the new group"
    );
    let ShaderNodeIslandWithItsFusedGroup {
        island,
        fused_group,
    } = hand_over_after
        .take()
        .expect("the host is handed its group");
    let names: Vec<String> = [&comp.tint, &vignette, &comp.blur, &comp.tint_again]
        .into_iter()
        .map(|node_id| the_name_of(&comp.graph, node_id))
        .collect();
    assert_eq!(island.member_names(), names);
    let vignette_node = comp.graph.traversal().v(&vignette).first().unwrap();
    assert!(vignette_node.has::<ShaderNodeFusedIntoTheIslandOfAnotherComponent>());
    assert!(Arc::ptr_eq(
        &vignette_node
            .get::<ShaderNodeFusedGroupComponent>()
            .unwrap()
            .0,
        &fused_group
    ));
}

/// A shader node removed from the middle of a running fused group, the nodes either side of it
/// linked in its place, leaves the group's host handed the group without it.
///
/// Mental-revert: skipping the links of a removed node leaves the host evaluating the node gone.
#[test]
fn a_shader_node_removed_from_a_running_group_is_handed_out_of_its_host_restarting_nothing() {
    let mut comp = the_chain_placed_and_running();
    for link_id in [&comp.links[1], &comp.links[2]] {
        remove_live(&mut comp.graph, link_id);
    }
    comp.graph
        .traversal_mut()
        .v(&comp.blur)
        .first_mut()
        .unwrap()
        .insert(PendingDeletionComponent);
    let tint_into_tint_again = link(
        &mut comp.graph,
        (&comp.tint, "result"),
        (&comp.tint_again, "image"),
    );

    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        &[],
        std::slice::from_ref(&comp.blur),
        std::slice::from_ref(&tint_into_tint_again),
        &[],
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![comp.tint_again.clone()],
            fused_nodes_placed_anew: vec![comp.tint.clone()],
            nodes_whose_place_changes: Vec::new(),
            links_wired_anew: Vec::new(),
        }
    );

    comp.graph.traversal_mut().v(&comp.blur).drop();
    compile_the_placement(&mut comp.graph, &placed_anew, &[]);
    let island = the_hand_over_of(&comp.graph, &comp.tint_again)
        .take()
        .expect("the host is handed its group")
        .island;
    assert_eq!(
        island.member_names(),
        [
            the_name_of(&comp.graph, &comp.tint),
            the_name_of(&comp.graph, &comp.tint_again)
        ]
    );
}

/// A second reader of a fused node's Image splits the running group: the host keeps its
/// evaluator, handed what is left, the fused node becomes the host of the nodes before it, and
/// only the links whose wiring changes are wired again.
///
/// Mental-revert: restarting the whole island stops the host, `tint_again`, and every link of
/// the island.
#[test]
fn a_second_reader_of_a_fused_node_splits_the_running_group_restarting_no_host() {
    let mut comp = the_chain_placed_and_running();
    let second_sink = add(&mut comp.graph, "test_projects:sink");
    let into_a_fused_node_output = link(
        &mut comp.graph,
        (&comp.blur, "result"),
        (&second_sink, "video"),
    );
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        std::slice::from_ref(&second_sink),
        &[],
        std::slice::from_ref(&into_a_fused_node_output),
        &[],
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![comp.tint_again.clone()],
            fused_nodes_placed_anew: vec![comp.tint.clone()],
            nodes_whose_place_changes: vec![comp.blur.clone()],
            links_wired_anew: sorted(&comp.links[0..3]),
        }
    );
}

/// A link fusing two running groups hands the group to the host of the island it reads into,
/// and the other host, now fused, stops evaluating; the links into it are read at the host it
/// is fused into from then on.
///
/// Mental-revert: restarting both islands stops and builds again `kaleidoscope`.
#[test]
fn a_link_fusing_two_running_groups_hands_both_to_the_host_restarting_it_not() {
    let mut graph = a_graph_resolving_shader_and_process_types();
    let camera = add(&mut graph, "test_projects:source");
    let test_pattern = add(&mut graph, "test_projects:source");
    let mix = add(&mut graph, "test_shaders:blend");
    let kaleidoscope = add(&mut graph, "test_shaders:tint");
    let program = add(&mut graph, "test_projects:sink");
    let into_the_mix = vec![
        link(&mut graph, (&camera, "video"), (&mix, "a")),
        link(&mut graph, (&test_pattern, "video"), (&mix, "b")),
    ];
    link(&mut graph, (&kaleidoscope, "result"), (&program, "video"));
    place_each_shader_node_island_on_its_host(
        &mut graph,
        &[
            camera.clone(),
            test_pattern.clone(),
            mix.clone(),
            kaleidoscope.clone(),
            program.clone(),
        ],
    )
    .unwrap();
    let mix_into_kaleidoscope = link(&mut graph, (&mix, "result"), (&kaleidoscope, "image"));

    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &graph,
        &[],
        &[],
        std::slice::from_ref(&mix_into_kaleidoscope),
        &[],
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![kaleidoscope.clone()],
            fused_nodes_placed_anew: Vec::new(),
            nodes_whose_place_changes: vec![mix.clone()],
            links_wired_anew: sorted(&into_the_mix),
        }
    );
}

/// A link from outside a running group into its host or into a fused member changes no group,
/// so nothing is placed anew and the link is wired where its reader is read.
///
/// Mental-revert: refusing a link from a function node into a running group asks for a stop.
#[test]
fn a_link_into_a_running_group_from_outside_it_places_nothing_anew() {
    let mut comp = the_chain_placed_and_running();
    let lfo = add(&mut comp.graph, "test_ops:lfo");
    let into_the_host = link(
        &mut comp.graph,
        (&lfo, "result"),
        (&comp.tint_again, "amount"),
    );
    let into_a_fused_node = link(&mut comp.graph, (&lfo, "result"), (&comp.tint, "amount"));
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        std::slice::from_ref(&lfo),
        &[],
        &[into_the_host, into_a_fused_node],
        &[],
    )
    .unwrap();
    assert_eq!(placed_anew, ShaderNodeIslandsALiveEditPlacesAnew::default());
}

/// Removing every node of a running comp places nothing anew.
#[test]
fn a_teardown_places_nothing_anew() {
    let comp = the_chain_placed_and_running();
    let every_node = [
        comp.source.clone(),
        comp.tint.clone(),
        comp.blur.clone(),
        comp.tint_again.clone(),
        comp.sink.clone(),
    ];
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        &[],
        &every_node,
        &comp.links,
        &[],
    )
    .unwrap();
    assert_eq!(placed_anew, ShaderNodeIslandsALiveEditPlacesAnew::default());
}

/// A group the edit leaves that does not build refuses the edit with its own kind before
/// anything changes, so the running group is placed as it was and its host is handed nothing.
///
/// Mental-revert: building the group only as it is placed fails the compile after the links it
/// removes are gone.
#[test]
fn a_group_that_does_not_build_refuses_the_edit_and_leaves_the_running_group_as_it_was() {
    let mut comp = the_chain_placed_and_running();
    let (island_before, _) =
        the_shader_node_island_hosted_by(&comp.graph, &comp.tint_again).unwrap();
    let programless = add(&mut comp.graph, "test_shaders:programless");
    let blur_into_tint_again = comp.links[2].clone();
    remove_live(&mut comp.graph, &blur_into_tint_again);
    let added = [
        link(
            &mut comp.graph,
            (&comp.blur, "result"),
            (&programless, "image"),
        ),
        link(
            &mut comp.graph,
            (&programless, "result"),
            (&comp.tint_again, "image"),
        ),
    ];

    let refusal = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        std::slice::from_ref(&programless),
        &[],
        &[[blur_into_tint_again].as_slice(), &added].concat(),
        &[],
    )
    .unwrap_err();
    match &refusal {
        Error::ShaderNodeFusedGroupNotBuilt { evaluated_by, why } => {
            assert_eq!(evaluated_by, &the_name_of(&comp.graph, &comp.tint_again));
            assert!(why.contains("holds no shader program"), "{why}");
        }
        refusal => panic!("refused as another kind: {refusal:?}"),
    }
    assert!(
        !refusal.to_string().contains("stop the project"),
        "{refusal}"
    );
    let host = comp.graph.traversal().v(&comp.tint_again).first().unwrap();
    let hosted = host.get::<ShaderNodeIslandHostedHereComponent>().unwrap();
    assert_eq!(hosted.island, island_before);
    assert!(hosted.handed_to_its_evaluator.take().is_none());
}

#[test]
fn a_node_whose_place_changes_reads_its_old_host_and_forgets_every_part_of_its_build() {
    let mut comp = source_into_tint_into_blur_into_tint_into_sink();
    let every_node = [
        comp.source.clone(),
        comp.tint.clone(),
        comp.blur.clone(),
        comp.tint_again.clone(),
        comp.sink.clone(),
    ];
    place_each_shader_node_island_on_its_host(&mut comp.graph, &every_node).unwrap();
    assert_eq!(
        the_host_the_island_of_a_fused_node_was_placed_on(&comp.graph, &comp.tint),
        Some(comp.tint_again.clone())
    );
    let island = [
        comp.tint.clone(),
        comp.blur.clone(),
        comp.tint_again.clone(),
    ];
    for node_id in &island {
        comp.graph
            .traversal_mut()
            .v(node_id)
            .first_mut()
            .unwrap()
            .insert(NodeMetrics::default());
    }
    forget_the_build_of_each_node_restarted(&mut comp.graph, &island);
    for node_id in &island {
        let node = comp.graph.traversal().v(node_id).first().unwrap();
        assert!(!node.has::<NodeMetrics>());
        assert!(!node.has::<ShaderNodeIslandHostedHereComponent>());
        assert!(!node.has::<ShaderNodeFusedIntoTheIslandOfAnotherComponent>());
        assert!(!node.has::<ShaderNodeFusedGroupComponent>());
    }
}

#[test]
fn the_host_input_port_of_a_fused_input_is_already_in_cast_form() {
    let port = the_host_input_port_a_fused_shader_node_input_is_read_at(
        &NodeRunId::from("HostNodeId"),
        &NodeRunId::from("Plh868rqg4MCMX"),
        "image",
    );
    assert_eq!(
        cast_exposed_name_to_url_safe(port.port_name()).unwrap(),
        port.port_name()
    );
}

/// Shader nodes reading their own Image in a cycle are each failed with why on its node and
/// placed on no island, so the compile goes on and the rest of the comp plays; a shader node
/// outside the cycle is placed as ever.
///
/// Mental-revert: refusing the placement fails the whole comp at its start.
#[test]
fn shader_nodes_reading_their_own_image_in_a_cycle_are_failed_on_their_nodes() {
    let mut graph = a_graph_resolving_shader_and_process_types();
    let first = add(&mut graph, "test_shaders:blend");
    let second = add(&mut graph, "test_shaders:tint");
    let lone = add(&mut graph, "test_shaders:tint");
    link(&mut graph, (&first, "result"), (&second, "image"));
    link(&mut graph, (&second, "result"), (&first, "a"));
    let placed = place_each_shader_node_island_on_its_host(
        &mut graph,
        &[first.clone(), second.clone(), lone.clone()],
    )
    .expect("a cycle fails its nodes, not the compile");
    assert_eq!(
        placed.in_a_cycle_no_node_evaluates,
        vec![first.clone(), second.clone()]
    );
    assert!(placed.fused_into_another.is_empty());
    for node_id in [&first, &second] {
        let node = graph.traversal().v(node_id).first().unwrap();
        let state = node.get::<StateComponent>().unwrap();
        assert_eq!(state.current(), NodeState::Error);
        assert_eq!(
            state
                .clone_inner()
                .failure()
                .map(|failure| failure.cause.on_the_wire()),
            Some(DiagnosticKindOnTheWire::ShaderNodeInACycle)
        );
        let failed_because = node.render_components().failed_because;
        assert!(
            failed_because
                .as_deref()
                .is_some_and(|why| why.contains("break the cycle")),
            "{failed_because:?}"
        );
        assert!(!node.has::<ShaderNodeIslandHostedHereComponent>());
    }
    assert!(
        graph
            .traversal()
            .v(&lone)
            .first()
            .unwrap()
            .has::<ShaderNodeIslandHostedHereComponent>()
    );
}

/// The members of an island are each named once: a shader node linked into one member through
/// two inputs is named at most once, and shader nodes calling each other in a cycle are each
/// named once.
///
/// Mental-revert: walking each link without checking the members already named never ends on
/// the cycle.
#[test]
fn each_member_of_an_island_is_named_once() {
    let mut graph = a_graph_resolving_shader_and_process_types();
    let tint = add(&mut graph, "test_shaders:tint");
    let blend = add(&mut graph, "test_shaders:blend");
    let sink = add(&mut graph, "test_projects:sink");
    link(&mut graph, (&tint, "result"), (&blend, "a"));
    link(&mut graph, (&tint, "result"), (&blend, "b"));
    link(&mut graph, (&blend, "result"), (&sink, "video"));
    assert_eq!(
        the_members_of_the_shader_node_island_hosted_by(&graph, &blend),
        std::slice::from_ref(&blend),
        "a node whose Image two inputs read is read twice, so not fused, and not named twice"
    );

    let mut graph = a_graph_resolving_shader_and_process_types();
    let first = add(&mut graph, "test_shaders:blend");
    let second = add(&mut graph, "test_shaders:tint");
    link(&mut graph, (&first, "result"), (&second, "image"));
    link(&mut graph, (&second, "result"), (&first, "a"));
    assert_eq!(
        the_members_of_the_shader_node_island_hosted_by(&graph, &first),
        [first.clone(), second.clone()]
    );
}
