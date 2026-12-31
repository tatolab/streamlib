// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The parts of a comp's live graph that change without a graph event — each node's drop and
//! refusal counts, the raise its `process()` keeps, why it is not ready, what it holds and which timings it reports, and
//! each link's state — sampled per followed project so a control connection is sent
//! `drops_raises_or_link_states_changed`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value};

/// How often a control connection samples the drops, raises and link states of each project graph
/// it follows, and so the most often it is told one project's changed.
pub(crate) const COMP_GRAPH_DROPS_RAISES_AND_LINK_STATES_SAMPLED_EVERY: Duration =
    Duration::from_millis(500);

/// The drops, raises, contents, background work and link states `comp_graph` renders for one comp, keyed by node
/// and link id, those of a node that places a comp holding the same of the graph it places.
pub(crate) fn the_drops_raises_and_link_states_of_a_comp_graph(comp_graph: &Value) -> Value {
    let mut nodes = Map::new();
    for node in comp_graph["nodes"].as_array().into_iter().flatten() {
        let Some(node_id) = node["id"].as_str() else {
            continue;
        };
        let components = &node["components"];
        nodes.insert(
            node_id.to_owned(),
            serde_json::json!([
                components["metrics"]["dropped_bags_by_link"],
                components["metrics"]["refused_bags_by_output_port"],
                components["process_raising_because"],
                components["not_ready_because"],
                components["contents"],
                components["background_work"],
                the_names_of_the_timings_reported(components),
                node["fragment"]
                    .is_object()
                    .then(|| the_drops_raises_and_link_states_of_a_comp_graph(&node["fragment"])),
            ]),
        );
    }
    let mut links = Map::new();
    for link in comp_graph["links"].as_array().into_iter().flatten() {
        let Some(link_id) = link["id"].as_str() else {
            continue;
        };
        links.insert(
            link_id.to_owned(),
            serde_json::json!([link["state"], link["error_reason"]]),
        );
    }
    serde_json::json!({ "nodes": nodes, "links": links })
}

/// Which timings a node reports, and which graphics passes it runs, without their values: a value changes each second, while a client
/// that read the graph before the first one has to be told there is one to follow.
fn the_names_of_the_timings_reported(components: &Value) -> Vec<&Value> {
    let metrics = &components["metrics"];
    let passes = &metrics["graphics_time"]["passes"];
    [&metrics["timings"], passes]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .map(|timing| &timing["name"])
        .collect()
}

/// The drops, raises and link states one connection last sampled of each project it follows.
#[derive(Default)]
pub(crate) struct CompGraphDropsRaisesAndLinkStatesLastSampled {
    last_sampled_by_project: BTreeMap<String, Value>,
}

impl CompGraphDropsRaisesAndLinkStatesLastSampled {
    /// Keep `sampled_by_project` as the last sample, answering each project whose sample differs
    /// from the one before it or that is sampled for the first time, so a change made before a
    /// project's first sample still reaches the client. A project whose graph did not export, `None`,
    /// keeps its last sample; a project left out is forgotten.
    pub(crate) fn projects_whose_sample_changed(
        &mut self,
        sampled_by_project: BTreeMap<String, Option<Value>>,
    ) -> Vec<String> {
        let mut projects_whose_sample_changed = Vec::new();
        let mut last_sampled_by_project = BTreeMap::new();
        for (project, sampled) in sampled_by_project {
            let last_sampled = self.last_sampled_by_project.remove(&project);
            let kept = match (sampled, last_sampled) {
                (Some(sampled), last_sampled) => {
                    if last_sampled.as_ref() != Some(&sampled) {
                        projects_whose_sample_changed.push(project.clone());
                    }
                    Some(sampled)
                }
                (None, last_sampled) => last_sampled,
            };
            if let Some(kept) = kept {
                last_sampled_by_project.insert(project, kept);
            }
        }
        self.last_sampled_by_project = last_sampled_by_project;
        projects_whose_sample_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn comp_graph(
        dropped_on_the_link: u64,
        process_raising_because: Value,
        link_state: &str,
    ) -> Value {
        json!({
            "comp": "s-main-1",
            "nodes": [{
                "id": "breaker",
                "config": { "every": 3 },
                "components": {
                    "state": "Running",
                    "process_raising_because": process_raising_because,
                    "metrics": {
                        "frames_dropped": dropped_on_the_link,
                        "dropped_bags_by_link": { "L1": dropped_on_the_link },
                        "refused_bags_by_output_port": { "video": 0 },
                        "written_bags_by_output_port": { "video": 600 },
                    },
                },
            }],
            "links": [{ "id": "L1", "state": link_state, "components": { "state": "Wired" } }],
        })
    }

    fn sampled(comp_graph: &Value) -> BTreeMap<String, Option<Value>> {
        BTreeMap::from([(
            "s-main-1".to_owned(),
            Some(the_drops_raises_and_link_states_of_a_comp_graph(comp_graph)),
        )])
    }

    fn not_exported() -> BTreeMap<String, Option<Value>> {
        BTreeMap::from([("s-main-1".to_owned(), None)])
    }

    /// A new drop count, a new raise, a node reporting itself not ready, a node reporting other
    /// contents or background work and a new link state each change the sample; a written count, which grows with
    /// every bag, does not.
    ///
    /// Mental-revert: sampling `written_bags_by_output_port` sends a change on every sample of a
    /// running project; leaving out any of the others leaves that value stale on a pushed client.
    #[test]
    fn a_drop_a_raise_contents_or_a_link_state_changes_the_sample_and_a_written_count_does_not() {
        let running = comp_graph(0, Value::Null, "wired");
        let mut written_more = running.clone();
        written_more["nodes"][0]["components"]["metrics"]["written_bags_by_output_port"]["video"] =
            json!(900);
        let unchanged = the_drops_raises_and_link_states_of_a_comp_graph(&running);

        assert_eq!(
            the_drops_raises_and_link_states_of_a_comp_graph(&written_more),
            unchanged
        );
        let mut not_ready = running.clone();
        not_ready["nodes"][0]["components"]["not_ready_because"] = json!("`riv_path` is not set");
        let mut holding_a_chair = running.clone();
        holding_a_chair["nodes"][0]["components"]["contents"] =
            json!([{ "path": "/World/Chair", "kind": "Mesh" }]);
        let mut holding_an_armchair = running.clone();
        holding_an_armchair["nodes"][0]["components"]["contents"] =
            json!([{ "path": "/World/Armchair", "kind": "Mesh" }]);
        assert_ne!(
            the_drops_raises_and_link_states_of_a_comp_graph(&holding_a_chair),
            the_drops_raises_and_link_states_of_a_comp_graph(&holding_an_armchair),
            "a renamed prim changes the sample"
        );
        let mut working_in_the_background = running.clone();
        working_in_the_background["nodes"][0]["components"]["background_work"] =
            json!([{ "name": "Downloading room.usdz", "state": "under_way" }]);
        for changed in [
            not_ready,
            working_in_the_background,
            holding_a_chair,
            comp_graph(4, Value::Null, "wired"),
            comp_graph(0, json!("ValueError: every must be odd"), "wired"),
            comp_graph(0, Value::Null, "error"),
        ] {
            assert_ne!(
                the_drops_raises_and_link_states_of_a_comp_graph(&changed),
                unchanged
            );
        }
    }

    /// Mental-revert: a client that read the graph before a node's first timing is never told of
    /// one, or is told of every value each second.
    #[test]
    fn a_first_timing_changes_the_sample_and_a_later_value_of_it_does_not() {
        let reporting = |timings: Value| {
            let mut comp_graph = comp_graph(0, Value::Null, "wired");
            comp_graph["nodes"][0]["components"]["metrics"]["timings"] = timings;
            the_drops_raises_and_link_states_of_a_comp_graph(&comp_graph)
        };
        let running = |passes: Value| {
            let mut comp_graph = comp_graph(0, Value::Null, "wired");
            comp_graph["nodes"][0]["components"]["metrics"]["graphics_time"] =
                json!({ "passes": passes });
            the_drops_raises_and_link_states_of_a_comp_graph(&comp_graph)
        };
        let first = reporting(json!([{ "name": "frame", "average_ms": 11.0 }]));

        assert_ne!(reporting(json!([])), first);
        assert_eq!(
            reporting(json!([{ "name": "frame", "average_ms": 12.5 }])),
            first
        );
        assert_ne!(
            running(json!([])),
            running(json!([{ "name": "blur", "times": { "average_ms": 2.0 } }]))
        );
    }

    /// A project's graph holds its comp as one node, whose own nodes are the ones that change.
    ///
    /// Mental-revert: sampling only the outermost nodes never tells a client that a node inside a
    /// comp took on contents or became ready, so its window shows what it read first.
    #[test]
    fn a_change_of_a_node_or_link_inside_a_placed_comp_changes_the_sample() {
        let placed_twice_over = |inside: Value| {
            let placing = |id: &str, fragment: Value| json!({ "nodes": [{ "id": id, "components": {}, "fragment": fragment }], "links": [] });
            the_drops_raises_and_link_states_of_a_comp_graph(&placing(
                "main",
                placing("room", inside),
            ))
        };
        let unchanged = placed_twice_over(comp_graph(0, Value::Null, "wired"));
        let mut holding_a_chair = comp_graph(0, Value::Null, "wired");
        holding_a_chair["nodes"][0]["components"]["contents"] =
            json!([{ "path": "/World/Chair", "kind": "Mesh" }]);

        assert_eq!(
            placed_twice_over(comp_graph(0, Value::Null, "wired")),
            unchanged
        );
        for changed in [holding_a_chair, comp_graph(0, Value::Null, "error")] {
            assert_ne!(placed_twice_over(changed), unchanged);
        }
    }

    /// A project's first sample answers it, an unchanged one does not, a changed one does, a
    /// graph that did not export keeps the sample before it, and a project no longer sampled is
    /// answered afresh when it comes back.
    ///
    /// Mental-revert: a first sample kept silently hides a raise that began between a client's
    /// graph read and that sample; a failed export that forgets the sample hides a change made
    /// across it.
    #[test]
    fn a_project_is_answered_on_its_first_sample_and_each_time_its_sample_differs() {
        let mut last_sampled = CompGraphDropsRaisesAndLinkStatesLastSampled::default();
        let answered = vec!["s-main-1".to_owned()];

        assert_eq!(
            last_sampled.projects_whose_sample_changed(sampled(&comp_graph(
                0,
                Value::Null,
                "wired"
            ))),
            answered
        );
        assert!(
            last_sampled
                .projects_whose_sample_changed(sampled(&comp_graph(0, Value::Null, "wired")))
                .is_empty()
        );
        assert_eq!(
            last_sampled.projects_whose_sample_changed(sampled(&comp_graph(
                2,
                Value::Null,
                "wired"
            ))),
            answered
        );
        assert!(
            last_sampled
                .projects_whose_sample_changed(not_exported())
                .is_empty()
        );
        assert_eq!(
            last_sampled.projects_whose_sample_changed(sampled(&comp_graph(
                5,
                Value::Null,
                "wired"
            ))),
            answered
        );
        assert!(
            last_sampled
                .projects_whose_sample_changed(BTreeMap::new())
                .is_empty()
        );
        assert_eq!(
            last_sampled.projects_whose_sample_changed(sampled(&comp_graph(
                5,
                Value::Null,
                "wired"
            ))),
            answered
        );
    }
}
