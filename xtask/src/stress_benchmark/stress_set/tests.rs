// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::staging::stress_comp_path;

/// Mental-revert: a stress project the stress set names that has no comp document is held from
/// the gate for nothing, and a misspelled name gates the scene it meant to hold.
#[test]
fn the_committed_stress_set_names_only_stress_projects_that_exist() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let stress_set = StressSet::read(&repository_root.join(STRESS_SET_PATH)).unwrap();
    let every_one = crate::stress_benchmark::every_stress_project(&repository_root).unwrap();
    for (name, entry) in &stress_set.stress_projects {
        assert!(every_one.contains(name), "{name} is not a stress project");
        let comp = std::fs::read_to_string(stress_comp_path(&repository_root, name)).unwrap();
        for node_type in &entry.node_types_off_the_beat {
            assert!(
                comp.contains(&format!("\"{node_type}\"")),
                "{name} has no node of the type {node_type}"
            );
        }
    }
    assert_eq!(
        stress_set.report_only_until("virtual-set-50-materials-cubes-moving"),
        None,
        "the moving cubes are gated"
    );
    assert!(
        stress_set.runs_unpaced("virtual-set-50-materials-cubes-moving"),
        "the moving cubes draw on a stepped clock, so their unpaced run is gated"
    );
    assert_eq!(
        stress_set.report_only_until("virtual-set-50-materials-camera-orbiting"),
        None,
        "the orbiting camera is gated"
    );
}

#[test]
fn a_stress_project_names_the_types_of_its_nodes_off_the_beat() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stress-set.json");
    std::fs::write(
        &path,
        r#"{"stress_projects": {"masked": {"node_types_off_the_beat": ["nodes.mask:Mask"]}}}"#,
    )
    .unwrap();
    let stress_set = StressSet::read(&path).unwrap();
    assert_eq!(
        stress_set.node_types_off_the_beat("masked"),
        ["nodes.mask:Mask"]
    );
    assert!(
        stress_set
            .node_types_off_the_beat("virtual-set-1080p")
            .is_empty()
    );
}

#[test]
fn a_stress_project_the_set_does_not_name_is_gated_on_the_default_warm_up() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stress-set.json");
    let read = |text: &str| {
        std::fs::write(&path, text).unwrap();
        StressSet::read(&path)
    };
    let stress_set =
        read(r#"{"stress_projects": {"slow-to-settle": {"warm_up_seconds": 90.0}}}"#).unwrap();
    assert!(
        stress_set
            .node_types_off_the_beat("slow-to-settle")
            .is_empty()
    );
    assert_eq!(stress_set.report_only_until("virtual-set-1080p"), None);
    assert_eq!(stress_set.warm_up("virtual-set-1080p"), None);
    assert_eq!(
        stress_set.warm_up("slow-to-settle"),
        Some(std::time::Duration::from_secs(90))
    );
    assert!(
        read(r#"{"stress_projects": {"a": {"gated": false}}}"#).is_err(),
        "an unknown field is refused"
    );
}

/// A stress project's own warm-up is checked when the stress set is read, before any project
/// runs.
///
/// Mental-revert: a negative warm-up is found only when its stress project's turn comes,
/// after the others ran.
#[test]
fn a_warm_up_that_is_no_duration_is_refused_when_the_stress_set_is_read() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stress-set.json");
    std::fs::write(
        &path,
        r#"{"stress_projects": {"virtual-set-1080p": {"warm_up_seconds": -5.0}}}"#,
    )
    .unwrap();
    let refused = StressSet::read(&path).unwrap_err();
    assert!(
        format!("{refused:#}").contains("virtual-set-1080p"),
        "{refused:#}"
    );
    std::fs::write(
        &path,
        r#"{"stress_projects": {"virtual-set-1080p": {"warm_up_seconds": 90.0}}}"#,
    )
    .unwrap();
    assert_eq!(
        StressSet::read(&path).unwrap().warm_up("virtual-set-1080p"),
        Some(std::time::Duration::from_secs(90))
    );
}

/// Mental-revert: a stress project whose unpaced run is left out runs unpaced anyway, and a
/// stepped clock it cannot yet draw on fails the gate its paced runs pass.
#[test]
fn a_stress_project_runs_unpaced_unless_held_from_the_gate_or_its_unpaced_run_is_left_out() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stress-set.json");
    std::fs::write(
        &path,
        r#"{"stress_projects": {
            "held": {"report_only_until": "TAT-1"},
            "paced-only": {"unpaced_run_left_out_until": "TAT-2"},
            "slow-to-settle": {"warm_up_seconds": 90.0}
        }}"#,
    )
    .unwrap();
    let stress_set = StressSet::read(&path).unwrap();
    assert!(!stress_set.runs_unpaced("held"));
    assert!(!stress_set.runs_unpaced("paced-only"));
    assert_eq!(
        stress_set.report_only_until("paced-only"),
        None,
        "its paced runs are gated"
    );
    assert!(stress_set.runs_unpaced("slow-to-settle"));
    assert!(stress_set.runs_unpaced("virtual-set-1080p"));
}
