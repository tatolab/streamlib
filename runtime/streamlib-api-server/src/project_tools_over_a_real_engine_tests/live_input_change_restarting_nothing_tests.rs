// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input set through `transact` while its project plays restarts nothing: the node holding a
//! stub exclusive device ran its setup once and no teardown, opened the device once, the project
//! still runs, and its graph document equals its running graph.

use super::node_counting_its_builds::{
    NodeCountingItsBuilds, THE_COUNTING_NODES_LEVEL, register_the_node_counting_its_builds_once,
    the_builds_counted_in,
};
use super::*;

/// How long a value set may take to reach the node reading it.
const READ_WITHIN: Duration = Duration::from_secs(10);

const COUNTING_NODE_UUID: &str = "6e6e6e6e-6e6e-4e6e-8e6e-6e6e6e6e6e6e";

/// A project whose comp `main` holds one [`NodeCountingItsBuilds`] named `counting`, its
/// `level` 0.25.
fn a_project_whose_main_comp_holds_a_node_counting_its_builds() -> ProjectWithGraphDocuments {
    register_the_node_counting_its_builds_once();
    ProjectWithGraphDocuments::holding(json!({
        "comp": "main",
        "nodes": [
            { "id": COUNTING_NODE_UUID, "name": "counting",
              "type": NodeCountingItsBuilds::node_class_import_path().as_str(),
              "input_values": { THE_COUNTING_NODES_LEVEL: 0.25 } },
        ],
        "links": [],
    }))
}

/// Mental-revert: an input set that rebuilds its node runs a second setup and a teardown, and
/// opens the device twice; one held as "not live" never reaches the node and leaves the project
/// degraded.
#[tokio::test(flavor = "multi_thread")]
async fn an_input_set_through_transact_while_playing_restarts_nothing() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_node_counting_its_builds();
    let (project_id, _served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;

    engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "author": an_agent_named("alice"), "operations": [
                { "operation": "set_node_input_value", "comp": project.comp_asset_of("main"),
                  "node": COUNTING_NODE_UUID, "input": THE_COUNTING_NODES_LEVEL, "value": 0.75 },
            ] }),
        )
        .await
        .expect("the level is set");

    engine
        .assert_the_project_restarted_nothing_once_its_node_reads(0.75, &project, &project_id)
        .await;
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    /// Once the [`NodeCountingItsBuilds`] of `project_id` reads `level`, assert it set up once
    /// and never tore down, opening its device once, that the project runs healthy, and that
    /// `project`'s graph document of `main` equals its running graph.
    async fn assert_the_project_restarted_nothing_once_its_node_reads(
        &self,
        level: f64,
        project: &ProjectWithGraphDocuments,
        project_id: &str,
    ) {
        let deadline = std::time::Instant::now() + READ_WITHIN;
        while the_builds_counted_in(project_id, |counted| counted.last_level_read()) != Some(level)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the node reads {level} within {READ_WITHIN:?}; it last read {:?}",
                the_builds_counted_in(project_id, |counted| counted.last_level_read())
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let counted = the_builds_counted_in(project_id, |counted_in_the_project| {
            (
                counted_in_the_project.setups(),
                counted_in_the_project.teardowns(),
                counted_in_the_project.device().opens(),
            )
        });
        assert_eq!(counted, (1, 0, 1), "setups, teardowns and device opens");
        let listing = the_listing_of(&self.operations_on_the_loaded_projects(), project_id).await;
        assert_eq!(listing["state"], "running", "{listing}");
        assert_eq!(listing["condition"]["health"], "healthy", "{listing}");
        assert_the_graph_document_equals_the_running_graph(
            &project.the_graph_document_of("main"),
            &self.the_live_graph_of(project_id),
        );
    }
}
