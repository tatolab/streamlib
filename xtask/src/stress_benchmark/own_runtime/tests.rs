// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::NodesOfAProject;

fn a_node(node_type: &str, timings: &[&str]) -> serde_json::Value {
    let timings: Vec<_> = timings
        .iter()
        .map(|name| serde_json::json!({ "name": name, "average_ms": 2.0 }))
        .collect();
    serde_json::json!({
        "name": "a_node",
        "type": node_type,
        "components": {
            "state": "Running",
            "health": "healthy",
            "metrics": {
                "frames_dropped": 0,
                "dropped_bags_by_link": {},
                "refused_bags_by_output_port": {},
                "written_bags_by_output_port": {},
                "timings": timings,
            },
        },
    })
}

/// Mental-revert: count each Scene Render that runs, and the warm-up begins while it still builds
/// its shaders; count its `whole frame`, and it draws while its scene is still opening; look at the root's nodes alone, and one in a placed comp is never seen to draw.
#[test]
fn a_scene_render_draws_once_it_times_a_frames_passes_a_placed_comps_too() {
    let scene_render = "tatolab.scene.scene_render:SceneRender";
    let graph = serde_json::json!({ "nodes": [
        a_node(scene_render, &["cards", "frame passes", "whole frame"]),
        a_node(scene_render, &["whole frame"]),
        a_node("core_nodes.bloom:Bloom", &["frame passes"]),
        { "name": "set", "fragment": { "nodes": [a_node(scene_render, &["frame passes"])] } },
    ]});

    let nodes = NodesOfAProject::of(&graph).unwrap();

    assert_eq!(nodes.scene_renders_drawing, 2);
    assert_eq!(nodes.not_ready, None);
}
