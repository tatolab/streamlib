// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Map, json};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

use super::*;

fn set_node_contents(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    request_id: &str,
    contents: Option<Vec<NodeContentsRowOnTheWire>>,
) {
    let answer = handle_set_node_contents(
        what_the_node_reaches,
        request_id.to_string(),
        EscalateRequestSetNodeContents {
            contents,
            request_id: request_id.to_string(),
        },
    );
    assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
}

fn a_chair_moved_to(x: f64) -> Vec<NodeContentsRowOnTheWire> {
    let mut properties = Map::new();
    properties.insert("translate".to_owned(), json!([x, 0.0, 0.0]));
    vec![
        NodeContentsRowOnTheWire {
            path: "/World".to_owned(),
            kind: "Xform".to_owned(),
            properties: Map::new(),
            wired: Default::default(),
            described: Default::default(),
            also_shows: None,
        },
        NodeContentsRowOnTheWire {
            path: "/World/Chair".to_owned(),
            kind: "Xform".to_owned(),
            properties,
            wired: Default::default(),
            described: Default::default(),
            also_shows: None,
        },
    ]
}

#[test]
fn the_contents_a_helper_reports_are_held_until_its_next_report_replaces_them() {
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
    assert_eq!(what_the_node_reaches.node_contents_reports.contents(), None);

    set_node_contents(&what_the_node_reaches, "r-1", Some(a_chair_moved_to(1.0)));
    assert_eq!(
        what_the_node_reaches
            .node_contents_reports
            .contents()
            .as_deref(),
        Some(a_chair_moved_to(1.0).as_slice())
    );

    set_node_contents(&what_the_node_reaches, "r-2", Some(a_chair_moved_to(4.0)));
    assert_eq!(
        what_the_node_reaches
            .node_contents_reports
            .contents()
            .as_deref(),
        Some(a_chair_moved_to(4.0).as_slice())
    );

    set_node_contents(&what_the_node_reaches, "r-3", None);
    assert_eq!(what_the_node_reaches.node_contents_reports.contents(), None);
}
