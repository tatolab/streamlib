// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use crate::stream_document_upgrade::stream_document_in_the_current_shape;

#[test]
fn a_saved_node_and_group_color_open_under_color_at_every_level() {
    let document = json!({
        "nodes": [{
            "name": "outer",
            "type": "nodes.a:A",
            "studio": {"contract": 1, "colour": "#3b82f6"},
            "fragment": {
                "nodes": [{"name": "inner", "type": "nodes.b:B", "studio": {"colour": "#22c55e"}}],
                "links": [],
                "groups": [{"id": "g2", "title": "inner", "colour": "#ef4444"}]
            }
        }],
        "links": [],
        "groups": [{"id": "g1", "title": "sources", "colour": "#f59e0b"}]
    });
    assert_eq!(
        stream_document_in_the_current_shape(document),
        json!({
            "nodes": [{
                "name": "outer",
                "type": "nodes.a:A",
                "studio": {"contract": 1, "color": "#3b82f6"},
                "fragment": {
                    "nodes": [{"name": "inner", "type": "nodes.b:B", "studio": {"color": "#22c55e"}}],
                    "links": [],
                    "groups": [{"id": "g2", "title": "inner", "color": "#ef4444"}]
                }
            }],
            "links": [],
            "groups": [{"id": "g1", "title": "sources", "color": "#f59e0b"}]
        })
    );
}

#[test]
fn a_color_already_held_wins_over_the_saved_spelling() {
    let document = json!({
        "nodes": [{"name": "a", "type": "nodes.a:A", "studio": {"colour": "#000000", "color": "#ffffff"}}],
        "links": []
    });
    assert_eq!(
        stream_document_in_the_current_shape(document),
        json!({
            "nodes": [{"name": "a", "type": "nodes.a:A", "studio": {"color": "#ffffff"}}],
            "links": []
        })
    );
}
