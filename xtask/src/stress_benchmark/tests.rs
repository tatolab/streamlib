// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_selected_device_is_read_from_the_runtime_s_log() {
    let log = "04:41:29.618 [ INFO] [R/stress/rust] streamlib_engine::vulkan::rhi::device::\
               vulkan_device_selection — Selected Vulkan device: NVIDIA GeForce RTX 3090 (type: \
               Discrete GPU) passed_over_device_count=0\n";
    assert_eq!(
        selected_device_in(log).as_deref(),
        Some("NVIDIA GeForce RTX 3090")
    );
    assert_eq!(selected_device_in("nothing selected\n"), None);
}

fn graph_of_one_node(components: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "nodes": [{ "name": "depth", "components": components }] })
}

#[test]
fn a_node_is_ready_only_while_the_runtime_reports_it_healthy() {
    let healthy = graph_of_one_node(serde_json::json!({
        "state": "Running", "failed_because": null, "process_raising_because": null,
        "not_ready_because": null, "health": "healthy",
    }));
    assert_eq!(first_node_not_ready(&healthy).unwrap(), None);

    // Running with no reason of its own, yet not ready, as a node with an unwired input is.
    let unwired = graph_of_one_node(serde_json::json!({
        "state": "Running", "failed_because": null, "process_raising_because": null,
        "not_ready_because": null, "health": "not_ready",
        "diagnostics": [{
            "kind": "link_not_wired",
            "place": { "on": "node", "node_id": "N1", "node_name": "depth" },
            "words": "its input frame is not wired", "recovery": "fix_the_link",
        }],
    }));
    let Some(NodeNotReady::StillStarting(why)) = first_node_not_ready(&unwired).unwrap() else {
        panic!("a node the runtime reports not ready is waited on");
    };
    assert!(why.contains("its input frame is not wired"), "{why}");
    // The runtime reports a node healthy before it runs and after it stops; only a running one
    // is measured.
    for state in ["Pending", "Idle", "Restarting"] {
        let starting = graph_of_one_node(serde_json::json!({
            "state": state, "failed_because": null, "process_raising_because": null,
            "not_ready_because": null, "health": "healthy",
        }));
        assert!(
            matches!(
                first_node_not_ready(&starting).unwrap(),
                Some(NodeNotReady::StillStarting(_))
            ),
            "{state}"
        );
    }
    for state in ["Stopping", "Stopped"] {
        let stopped = graph_of_one_node(serde_json::json!({
            "state": state, "failed_because": null, "process_raising_because": null,
            "not_ready_because": null, "health": "healthy",
        }));
        assert!(
            matches!(
                first_node_not_ready(&stopped).unwrap(),
                Some(NodeNotReady::Unhealthy(_))
            ),
            "{state}"
        );
    }

    for health in ["raising", "failed", "a health this build does not know"] {
        let unhealthy = graph_of_one_node(serde_json::json!({
            "state": "Running", "failed_because": null, "process_raising_because": null,
            "not_ready_because": null, "health": health,
        }));
        assert!(
            matches!(
                first_node_not_ready(&unhealthy).unwrap(),
                Some(NodeNotReady::Unhealthy(_))
            ),
            "{health}"
        );
    }

    let stateless = graph_of_one_node(serde_json::json!({
        "failed_because": null, "process_raising_because": null, "not_ready_because": null,
    }));
    assert_eq!(first_node_not_ready(&stateless).unwrap(), None);
}

/// A project's root lists its comp as a node holding the comp's nodes, each of which is waited
/// on.
///
/// Mental-revert: reading only the root's own nodes finds the placing node, which keeps no
/// state, and calls a comp whose node is still starting ready.
#[test]
fn a_node_of_a_comp_the_project_places_is_waited_on() {
    let project_root = serde_json::json!({ "nodes": [{
        "name": "main",
        "components": {},
        "fragment": graph_of_one_node(serde_json::json!({
            "state": "Pending", "failed_because": null, "process_raising_because": null,
            "not_ready_because": null, "health": "healthy",
        })),
    }] });
    assert!(matches!(
        first_node_not_ready(&project_root).unwrap(),
        Some(NodeNotReady::StillStarting(_))
    ));
}

#[test]
fn the_runtime_runs_with_its_logs_never_rolling_over() {
    let environment = runtime_environment(Path::new("/root-of-a-test"), 4321);
    assert!(
        environment
            .iter()
            .any(|(name, value)| *name == LOG_ROTATE_BYTES_ENVIRONMENT_VARIABLE && value == "0"),
        "{environment:?}"
    );
    assert!(
        environment.iter().any(
            |(name, value)| *name == TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE
                && value == "/root-of-a-test"
        ),
        "{environment:?}"
    );
}

#[test]
fn a_runtime_unit_without_the_test_root_marker_is_refused() {
    let unit = tempfile::tempdir().unwrap();
    let refusal = refuse_a_unit_that_would_take_the_machine_s_runtime(unit.path())
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("marker"), "{refusal}");
    std::fs::write(
        crate::build_runtime::machine_directories_under_a_test_root_marker_in(unit.path()),
        "",
    )
    .unwrap();
    refuse_a_unit_that_would_take_the_machine_s_runtime(unit.path()).unwrap();
}

#[test]
fn a_project_log_that_rolled_over_is_refused() {
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("project.jsonl");
    std::fs::write(&log, "").unwrap();
    refuse_a_log_that_rolled_over(&log).unwrap();
    std::fs::write(logs.path().join("project.1.jsonl"), "").unwrap();
    let refusal = refuse_a_log_that_rolled_over(&log).unwrap_err().to_string();
    assert!(refusal.contains("project.1.jsonl"), "{refusal}");
}

#[test]
fn several_stress_projects_run_in_the_order_named_and_all_runs_every_one() {
    let every_one = || {
        ["two-scene-renders", "virtual-set-1080p", "virtual-set-4k"]
            .map(str::to_owned)
            .to_vec()
    };
    let named =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    assert_eq!(
        the_stress_projects_named(
            &named(&[
                "virtual-set-1080p",
                "two-scene-renders",
                "virtual-set-1080p"
            ]),
            every_one()
        )
        .unwrap(),
        ["virtual-set-1080p", "two-scene-renders"]
    );
    assert_eq!(
        the_stress_projects_named(&named(&["all"]), every_one()).unwrap(),
        every_one()
    );
    let refusal = the_stress_projects_named(&named(&["virtual-set-8k"]), every_one())
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("virtual-set-8k") && refusal.contains("virtual-set-4k"),
        "{refusal}"
    );
}

/// `tatolab projects` lists ID, NAME, STATE, NODES and PROJECT, and a staged stress project's
/// name, `Stress: <name>`, holds a space.
///
/// Mental-revert: reading the third word as the state reads the name's second word, and never
/// sees the project fail or run.
#[test]
fn a_project_s_state_is_read_from_its_listing_line() {
    let state_of = |line: &str| ProjectListing::of(Some(line.to_owned())).state;
    let failed =
        "P6d0a4b2e  Stress: virtual-set-1080p  failed  -  /stress/virtual-set-1080p/project";
    assert_eq!(
        ProjectListing::of(Some(failed.to_owned())),
        ProjectListing {
            line: Some(failed.to_owned()),
            state: ProjectState::Failed,
        }
    );
    assert_eq!(
        state_of("P6d0a4b2e  Stress: two-scene-renders  running (degraded)  3  /stress/project"),
        ProjectState::Running
    );
    assert_eq!(
        state_of("P6d0a4b2e  Stress: virtual-set-4k  preparing  -  /stress/project"),
        ProjectState::Other
    );
    assert_eq!(ProjectListing::of(None).state, ProjectState::Other);
}

/// A job canceled or timed out partway keeps what it measured.
///
/// Mental-revert: writing the results once every stress project has run leaves none behind a
/// run cut short.
#[test]
fn the_results_are_written_as_each_stress_project_ends() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = StressBenchmarkResults::new(MeasuredOn::default());
    let stress_projects = ["first".to_owned(), "second".to_owned()];
    let mut runs = 0;
    run_each_stress_project(
        &stress_projects,
        out_root.path(),
        &mut results,
        |name, _| {
            runs += 1;
            if name == "second" {
                let written: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(out_root.path().join(RESULTS_FILE_NAME))
                        .expect("the results are written once the first stress project ends"),
                )
                .unwrap();
                assert_eq!(
                    written["stress_projects"]["first"]["outcome"], "failed",
                    "{written}"
                );
                let summary =
                    std::fs::read_to_string(out_root.path().join(RESULTS_SUMMARY_FILE_NAME))
                        .unwrap();
                assert!(summary.contains("**first** failed"), "{summary}");
            }
            anyhow::bail!("{name} drew no frame")
        },
    )
    .unwrap();
    assert_eq!(runs, 2);
    assert_eq!(results.failed(), ["first", "second"]);
}

/// Each aggregate is replaced whole: written beside itself and renamed into place, so a write
/// that stops partway leaves the previous one complete.
///
/// Mental-revert: written in place, the file is truncated first, and a reader holding the
/// previous aggregate open reads the replacement, or the part of it written so far.
#[test]
fn the_aggregate_results_are_replaced_whole_never_rewritten_in_place() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = StressBenchmarkResults::new(MeasuredOn::default());
    write_the_results(out_root.path(), &results).unwrap();
    let mut held: Vec<std::fs::File> = [RESULTS_FILE_NAME, RESULTS_SUMMARY_FILE_NAME]
        .iter()
        .map(|name| std::fs::File::open(out_root.path().join(name)).unwrap())
        .collect();
    let previous: Vec<String> = [RESULTS_FILE_NAME, RESULTS_SUMMARY_FILE_NAME]
        .iter()
        .map(|name| std::fs::read_to_string(out_root.path().join(name)).unwrap())
        .collect();
    results.stress_projects.insert(
        "a stress project".to_owned(),
        StressProjectOutcome::Failed {
            why: "it drew no frame".to_owned(),
        },
    );
    write_the_results(out_root.path(), &results).unwrap();
    for (file, previous) in held.iter_mut().zip(&previous) {
        let mut read = String::new();
        file.read_to_string(&mut read).unwrap();
        assert_eq!(&read, previous, "the open aggregate keeps its contents");
    }
    let replaced =
        std::fs::read_to_string(out_root.path().join(RESULTS_SUMMARY_FILE_NAME)).unwrap();
    assert!(replaced.contains("a stress project"), "{replaced}");
    let left_beside: Vec<_> = std::fs::read_dir(out_root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        left_beside.len(),
        2,
        "no temporary file is left: {left_beside:?}"
    );
}
