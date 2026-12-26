// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Map, Value, json};
use streamlib_project_repository::{
    COMP_NODE_TYPE, CompGraphDocument, CompGraphDocumentLink, CompGraphDocumentLinkEnd,
    CompGraphDocumentNode, CompGraphLevelOfAPlacedComp, CompGraphOperation, GRAPH_INPUT_NODE_TYPE,
    GRAPH_OUTPUT_NODE_TYPE,
};
use uuid::Uuid;

const MAIN_COMP: &str = "00000000-0000-4000-8000-000000000001";
const LOOK_PROJECT: &str = "00000000-0000-4000-8000-000000000002";
const GRAIN_PROJECT: &str = "00000000-0000-4000-8000-000000000003";
const SOURCE: &str = "00000000-0000-4000-8000-00000000000a";
const LOOK: &str = "00000000-0000-4000-8000-00000000000b";
const SINK: &str = "00000000-0000-4000-8000-00000000000c";
const LOOK_AGAIN: &str = "00000000-0000-4000-8000-00000000000d";
const PREVIEW: &str = "00000000-0000-4000-8000-00000000000e";
const BLUR: &str = "00000000-0000-4000-8000-0000000000b1";
const TINT: &str = "00000000-0000-4000-8000-0000000000b2";
const LOOK_INPUT: &str = "00000000-0000-4000-8000-0000000000b3";
const LOOK_OUTPUT: &str = "00000000-0000-4000-8000-0000000000b4";
const GRAIN_PLACED_IN_LOOK: &str = "00000000-0000-4000-8000-0000000000b5";
const NOISE: &str = "00000000-0000-4000-8000-0000000000c1";

fn uuid(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap()
}

fn a_link(source: &str, source_port: &str, target: &str, target_port: &str) -> Value {
    json!({ "source": { "node": source, "port": source_port },
            "target": { "node": target, "port": target_port } })
}

fn a_node(id: &str, name: &str) -> Value {
    json!({ "id": id, "name": name, "type": format!("looks.nodes:{name}"),
            "input_values": { "strength": 1 } })
}

fn a_placement_of(id: &str, name: &str, comp: &str) -> Value {
    json!({ "id": id, "name": name, "type": COMP_NODE_TYPE,
            "input_values": { "comp": { "asset": comp } } })
}

/// `source -> look -> sink` and `source -> look-again -> preview`, both placing `look`.
fn main_placing_look_twice() -> CompGraphDocument {
    CompGraphDocument::from_value(json!({
        "asset": MAIN_COMP,
        "nodes": [
            a_node(SOURCE, "source"),
            a_placement_of(LOOK, "look", LOOK_PROJECT),
            a_node(SINK, "sink"),
            a_placement_of(LOOK_AGAIN, "look-again", LOOK_PROJECT),
            a_node(PREVIEW, "preview"),
        ],
        "links": [
            a_link(SOURCE, "video", LOOK, "video"),
            a_link(LOOK, "graded", SINK, "video"),
            a_link(SOURCE, "video", LOOK_AGAIN, "video"),
            a_link(LOOK_AGAIN, "graded", PREVIEW, "video"),
        ],
    }))
    .unwrap()
}

/// `video -> blur -> tint -> graded`, with `grain` placed beside `tint`.
fn look() -> CompGraphDocument {
    CompGraphDocument::from_value(json!({
        "asset": LOOK_PROJECT,
        "nodes": [
            { "id": LOOK_INPUT, "name": "video", "type": GRAPH_INPUT_NODE_TYPE,
              "input_values": { "port": "video", "pin_type": { "type": "texture" } } },
            a_node(BLUR, "blur"),
            a_node(TINT, "tint"),
            a_placement_of(GRAIN_PLACED_IN_LOOK, "grain", GRAIN_PROJECT),
            { "id": LOOK_OUTPUT, "name": "graded", "type": GRAPH_OUTPUT_NODE_TYPE,
              "input_values": { "port": "graded", "pin_type": { "type": "texture" } } },
        ],
        "links": [
            a_link(LOOK_INPUT, "value", BLUR, "video"),
            a_link(BLUR, "video", TINT, "video"),
            a_link(TINT, "video", LOOK_OUTPUT, "value"),
        ],
    }))
    .unwrap()
}

fn grain() -> CompGraphDocument {
    CompGraphDocument::from_value(json!({
        "asset": GRAIN_PROJECT,
        "nodes": [a_node(NOISE, "noise")],
        "links": [],
    }))
    .unwrap()
}

fn the_project_comp(comp: Uuid) -> Result<CompGraphDocument, String> {
    match comp.to_string().as_str() {
        LOOK_PROJECT => Ok(look()),
        GRAIN_PROJECT => Ok(grain()),
        _ => Err(format!("the project holds no comp {comp}")),
    }
}

fn the_level(path: &[Uuid]) -> Result<CompGraphLevelOfAPlacedComp, String> {
    main_placing_look_twice().the_level_a_path_of_placed_comps_reaches(
        uuid(MAIN_COMP),
        path,
        &mut the_project_comp,
    )
}

fn drawn_inside(placing_node: &str, own: &str) -> Uuid {
    Uuid::new_v5(&uuid(placing_node), uuid(own).as_bytes())
}

fn a_plain_node(id: Uuid, name: &str) -> CompGraphDocumentNode {
    CompGraphDocumentNode {
        id,
        name: name.to_owned(),
        node_type: format!("looks.nodes:{name}"),
        input_values: Map::from_iter([("strength".to_owned(), json!(2))]),
        exposed_config_fields: Vec::new(),
        studio: Default::default(),
        fragment: None,
    }
}

fn a_document_link(
    source: Uuid,
    source_port: &str,
    target: Uuid,
    target_port: &str,
) -> CompGraphDocumentLink {
    CompGraphDocumentLink {
        source: CompGraphDocumentLinkEnd {
            node: source,
            port: source_port.to_owned(),
            member: None,
        },
        target: CompGraphDocumentLinkEnd {
            node: target,
            port: target_port.to_owned(),
            member: None,
        },
    }
}

fn applied_with_its_undo_checked(
    document: &CompGraphDocument,
    operation: &CompGraphOperation,
) -> CompGraphDocument {
    let mut applied = document.clone();
    applied.apply(operation).unwrap();
    let mut undone = applied.clone();
    undone.apply(&operation.inverse()).unwrap();
    assert_eq!(
        undone.to_value(),
        document.to_value(),
        "the undo of {operation:?} gives back the exact earlier document"
    );
    applied
}

/// The edit `operation_as_drawn` makes at `level`, applied to the placed comp's own document.
fn the_placed_comp_edited(
    level: &CompGraphLevelOfAPlacedComp,
    operation_as_drawn: CompGraphOperation,
) -> (CompGraphOperation, CompGraphDocument) {
    let operation = level
        .the_operation_on_the_document(operation_as_drawn)
        .unwrap();
    let edited = applied_with_its_undo_checked(&level.document, &operation);
    (operation, edited)
}

#[test]
fn a_level_ending_at_a_placed_comp_is_that_comps_document_drawn_under_the_placements_uuids() {
    let level = the_level(&[uuid(LOOK)]).unwrap();

    assert_eq!(level.comp, uuid(LOOK_PROJECT));
    assert!(!level.is_the_projects_own_level());
    assert_eq!(level.document.to_value(), look().to_value());
    let drawn = level.the_document_as_drawn().unwrap();
    assert_eq!(drawn.node(drawn_inside(LOOK, BLUR)).unwrap().name, "blur");
    assert!(drawn.node(uuid(BLUR)).is_err());
    assert!(drawn.links().contains(&a_document_link(
        drawn_inside(LOOK, BLUR),
        "video",
        drawn_inside(LOOK, TINT),
        "video"
    )));
    let own_level = the_level(&[]).unwrap();
    assert!(own_level.is_the_projects_own_level());
    assert_eq!(own_level.comp, uuid(MAIN_COMP));
}

#[test]
fn a_node_drawn_in_two_placements_is_one_node_of_the_placed_comps_document() {
    for placing_node in [LOOK, LOOK_AGAIN] {
        let level = the_level(&[uuid(placing_node)]).unwrap();
        let own = level.the_own_uuid_of_the_node_drawn_as(drawn_inside(placing_node, BLUR));

        assert_eq!((level.comp, own), (uuid(LOOK_PROJECT), Ok(uuid(BLUR))));
    }
    let drawn_in_the_other_placement = the_level(&[uuid(LOOK)])
        .unwrap()
        .the_own_uuid_of_the_node_drawn_as(drawn_inside(LOOK_AGAIN, BLUR));

    assert!(drawn_in_the_other_placement.is_err());
}

#[test]
fn a_node_added_wired_and_configured_at_a_placed_level_lands_in_the_placed_comp_and_undoes() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let speck = Uuid::from_u128(0x200);

    let (add, added) = the_placed_comp_edited(
        &level,
        CompGraphOperation::AddNode {
            node: a_plain_node(speck, "speck"),
            links: vec![a_document_link(
                drawn_inside(LOOK, TINT),
                "video",
                speck,
                "video",
            )],
        },
    );
    assert_eq!(added.node(speck).unwrap().name, "speck");
    assert!(
        added
            .links()
            .contains(&a_document_link(uuid(TINT), "video", speck, "video")),
        "the link names `tint` by its own UUID in the placed comp"
    );
    assert_eq!(
        level.the_operation_as_drawn(&add, &added).unwrap(),
        CompGraphOperation::AddNode {
            node: a_plain_node(drawn_inside(LOOK, &speck.to_string()), "speck"),
            links: vec![a_document_link(
                drawn_inside(LOOK, TINT),
                "video",
                drawn_inside(LOOK, &speck.to_string()),
                "video",
            )],
        },
        "the answer names the added node as the placing comp draws it"
    );

    let (_, configured) = the_placed_comp_edited(
        &level,
        CompGraphOperation::SetNodeConfig {
            node: drawn_inside(LOOK, BLUR),
            from: json!({ "strength": 1 }),
            to: json!({ "strength": 5 }),
        },
    );
    assert_eq!(
        configured.node(uuid(BLUR)).unwrap().input_values,
        Map::from_iter([("strength".to_owned(), json!(5))])
    );
}

#[test]
fn a_config_naming_a_node_uuid_at_a_placed_level_is_kept_as_it_was_sent() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let drawn_tint = drawn_inside(LOOK, TINT).to_string();

    let (configure, configured) = the_placed_comp_edited(
        &level,
        CompGraphOperation::SetNodeConfig {
            node: drawn_inside(LOOK, BLUR),
            from: json!({ "strength": 1 }),
            to: json!({ "strength": 1, "follows": drawn_tint }),
        },
    );
    assert_eq!(
        configured.node(uuid(BLUR)).unwrap().input_values["follows"],
        json!(drawn_tint)
    );
    assert_eq!(
        level
            .the_operation_as_drawn(&configure, &configured)
            .unwrap(),
        CompGraphOperation::SetNodeConfig {
            node: drawn_inside(LOOK, BLUR),
            from: json!({ "strength": 1 }),
            to: json!({ "strength": 1, "follows": drawn_tint }),
        }
    );

    let speck = Uuid::from_u128(0x201);
    let mut speck_naming_tint = a_plain_node(speck, "speck");
    speck_naming_tint.input_values = Map::from_iter([("follows".to_owned(), json!(TINT))]);
    let add = CompGraphOperation::AddNode {
        node: speck_naming_tint,
        links: Vec::new(),
    };
    let mut added = level.document.clone();
    added.apply(&add).unwrap();
    let CompGraphOperation::AddNode { node, .. } =
        level.the_operation_as_drawn(&add, &added).unwrap()
    else {
        panic!("an add is drawn as an add");
    };
    assert_eq!(node.id, drawn_inside(LOOK, &speck.to_string()));
    assert_eq!(
        node.input_values,
        Map::from_iter([("follows".to_owned(), json!(TINT))])
    );
}

#[test]
fn studio_metadata_naming_a_node_uuid_at_a_placed_level_is_kept_as_it_was_sent() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let drawn_tint = drawn_inside(LOOK, TINT).to_string();
    let speck = Uuid::from_u128(0x201);

    let mut speck_naming_drawn_tint = a_plain_node(speck, "speck");
    speck_naming_drawn_tint
        .studio
        .metadata
        .insert("id".to_owned(), json!(drawn_tint));
    let add = level
        .the_operation_on_the_document(CompGraphOperation::AddNode {
            node: speck_naming_drawn_tint,
            links: Vec::new(),
        })
        .unwrap();
    let CompGraphOperation::AddNode { node, .. } = &add else {
        panic!("an add is made as an add");
    };
    assert_eq!(node.studio.metadata["id"], json!(drawn_tint));

    let mut speck_naming_tint = a_plain_node(speck, "speck");
    speck_naming_tint
        .studio
        .metadata
        .insert("id".to_owned(), json!(TINT));
    let add = CompGraphOperation::AddNode {
        node: speck_naming_tint,
        links: Vec::new(),
    };
    let mut added = level.document.clone();
    added.apply(&add).unwrap();
    let CompGraphOperation::AddNode { node, .. } =
        level.the_operation_as_drawn(&add, &added).unwrap()
    else {
        panic!("an add is drawn as an add");
    };
    assert_eq!(node.studio.metadata["id"], json!(TINT));
}

#[test]
fn a_name_at_a_placed_level_clashes_only_with_a_name_of_the_placed_comp() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let mut placed = level.document.clone();

    let named_as_mains_sink = level
        .the_operation_on_the_document(CompGraphOperation::AddNode {
            node: a_plain_node(Uuid::from_u128(0x201), "sink"),
            links: Vec::new(),
        })
        .unwrap();
    applied_with_its_undo_checked(&placed, &named_as_mains_sink);

    let named_as_blur = level
        .the_operation_on_the_document(CompGraphOperation::AddNode {
            node: a_plain_node(Uuid::from_u128(0x202), "blur"),
            links: Vec::new(),
        })
        .unwrap();
    let refused = placed.apply(&named_as_blur).unwrap_err();
    assert!(refused.contains("`blur`"), "{refused}");
    assert_eq!(placed.to_value(), look().to_value());
}

#[test]
fn removing_a_placed_comps_output_takes_its_links_out_in_every_placement_and_undoes() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let main = main_placing_look_twice();
    let graph_output = level
        .the_document_as_drawn()
        .unwrap()
        .node(drawn_inside(LOOK, LOOK_OUTPUT))
        .unwrap();
    let (_, removed) = the_placed_comp_edited(
        &level,
        CompGraphOperation::RemoveNode {
            links: vec![a_document_link(
                drawn_inside(LOOK, TINT),
                "video",
                graph_output.id,
                "value",
            )],
            node: graph_output,
        },
    );

    assert_eq!(
        main.each_node_placing_the_project(uuid(LOOK_PROJECT)),
        [uuid(LOOK), uuid(LOOK_AGAIN)]
    );
    let carry = main
        .the_links_carried_onto_the_ports_of_a_placed_comp(
            uuid(LOOK_PROJECT),
            &level.document,
            &removed,
        )
        .unwrap()
        .unwrap();
    let carried_in_main = applied_with_its_undo_checked(&main, &carry);

    assert_eq!(
        carried_in_main.links(),
        [
            a_document_link(uuid(SOURCE), "video", uuid(LOOK), "video"),
            a_document_link(uuid(SOURCE), "video", uuid(LOOK_AGAIN), "video"),
        ],
        "only the links into the port still declared are left"
    );
}

#[test]
fn renaming_a_placed_comps_port_carries_the_links_in_every_placement_to_the_new_name() {
    let level = the_level(&[uuid(LOOK)]).unwrap();
    let main = main_placing_look_twice();
    let (_, renamed) = the_placed_comp_edited(
        &level,
        CompGraphOperation::SetNodeConfig {
            node: drawn_inside(LOOK, LOOK_OUTPUT),
            from: json!({ "port": "graded", "pin_type": { "type": "texture" } }),
            to: json!({ "port": "toned", "pin_type": { "type": "texture" } }),
        },
    );

    let carry = main
        .the_links_carried_onto_the_ports_of_a_placed_comp(
            uuid(LOOK_PROJECT),
            &level.document,
            &renamed,
        )
        .unwrap()
        .unwrap();
    let carried_in_main = applied_with_its_undo_checked(&main, &carry);

    assert_eq!(
        carried_in_main.links(),
        [
            a_document_link(uuid(SOURCE), "video", uuid(LOOK), "video"),
            a_document_link(uuid(LOOK), "toned", uuid(SINK), "video"),
            a_document_link(uuid(SOURCE), "video", uuid(LOOK_AGAIN), "video"),
            a_document_link(uuid(LOOK_AGAIN), "toned", uuid(PREVIEW), "video"),
        ]
    );
    let config_only = level
        .the_operation_on_the_document(CompGraphOperation::SetNodeConfig {
            node: drawn_inside(LOOK, BLUR),
            from: json!({ "strength": 1 }),
            to: json!({ "strength": 4 }),
        })
        .unwrap();
    let mut blur_changed = level.document.clone();
    blur_changed.apply(&config_only).unwrap();
    assert_eq!(
        main.the_links_carried_onto_the_ports_of_a_placed_comp(
            uuid(LOOK_PROJECT),
            &level.document,
            &blur_changed
        )
        .unwrap(),
        None,
        "an edit that keeps every port carries no link"
    );
}

#[test]
fn a_comp_placed_inside_a_placed_comp_is_reached_through_the_path_of_both() {
    let grain_drawn_in_main = drawn_inside(LOOK, GRAIN_PLACED_IN_LOOK);

    let level = the_level(&[uuid(LOOK), grain_drawn_in_main]).unwrap();

    assert_eq!(level.comp, uuid(GRAIN_PROJECT));
    let noise_drawn_in_main = Uuid::new_v5(
        &uuid(LOOK),
        Uuid::new_v5(&uuid(GRAIN_PLACED_IN_LOOK), uuid(NOISE).as_bytes()).as_bytes(),
    );
    assert_eq!(level.the_drawn_uuid_of(uuid(NOISE)), noise_drawn_in_main);
    let (_, configured) = the_placed_comp_edited(
        &level,
        CompGraphOperation::SetNodeConfig {
            node: noise_drawn_in_main,
            from: json!({ "strength": 1 }),
            to: json!({ "strength": 9 }),
        },
    );
    assert_eq!(
        configured.node(uuid(NOISE)).unwrap().input_values,
        Map::from_iter([("strength".to_owned(), json!(9))])
    );
}

#[test]
fn a_path_through_an_import_a_generators_output_or_a_plain_node_is_refused() {
    let generated = "00000000-0000-4000-8000-000000000400";
    let imported = "00000000-0000-4000-8000-000000000401";
    let main = CompGraphDocument::from_value(json!({
        "asset": MAIN_COMP,
        "nodes": [
            { "id": generated, "name": "soft-look", "type": "generators.looks:soft_look",
              "fragment": { "nodes": [
                  { "id": "00000000-0000-4000-8000-000000000402", "name": "blur",
                    "type": "looks.nodes:blur" }
              ], "links": [] } },
            { "id": imported, "name": "camera-rig", "type": COMP_NODE_TYPE,
              "input_values": { "comp": { "asset": "00000000-0000-4000-8000-000000000500",
                                      "from": "00000000-0000-4000-8000-000000000501" } } },
            a_node(SINK, "sink"),
        ],
        "links": [],
    }))
    .unwrap();
    let reached = |node: &str| {
        main.clone()
            .the_level_a_path_of_placed_comps_reaches(
                uuid(MAIN_COMP),
                &[uuid(node)],
                &mut the_project_comp,
            )
            .unwrap_err()
    };

    let through_the_generator = reached(generated);
    assert!(
        through_the_generator.contains("graph generator `generators.looks:soft_look`")
            && through_the_generator.contains("unlock_subgraph"),
        "{through_the_generator}"
    );
    let through_the_import = reached(imported);
    assert!(
        through_the_import.contains("a comp of the import"),
        "{through_the_import}"
    );
    let through_a_plain_node = reached(SINK);
    assert!(
        through_a_plain_node.contains("is no subgraph"),
        "{through_a_plain_node}"
    );
    let through_a_node_held_nowhere = the_level(&[Uuid::from_u128(0x999)]).unwrap_err();
    assert!(
        through_a_node_held_nowhere.contains(&Uuid::from_u128(0x999).to_string()),
        "{through_a_node_held_nowhere}"
    );
}
