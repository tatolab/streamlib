// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Mental-revert: a stress project the stress set names that has no comp document is held from
/// the gate for nothing, and a misspelt name gates the scene it meant to hold.
#[test]
fn the_committed_stress_set_names_only_stress_projects_that_exist() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let stress_set = StressSet::read(&repository_root.join(STRESS_SET_PATH)).unwrap();
    let every_one = crate::stress_benchmark::every_stress_project(&repository_root).unwrap();
    for name in stress_set.stress_projects.keys() {
        assert!(every_one.contains(name), "{name} is not a stress project");
    }
    assert_eq!(
        stress_set.report_only_until("virtual-set-50-materials-cubes-moving"),
        Some("TAT-1128")
    );
    assert_eq!(
        stress_set.report_only_until("virtual-set-50-materials-camera-orbiting"),
        None,
        "the orbiting camera is gated"
    );
}

#[test]
fn a_stress_project_the_set_does_not_name_is_gated_on_the_default_warm_up() {
    let stress_set: StressSet = serde_json::from_value(serde_json::json!({
        "stress_projects": {
            "slow-to-settle": {"warm_up_seconds": 90.0},
        }
    }))
    .unwrap();
    assert_eq!(stress_set.report_only_until("virtual-set-1080p"), None);
    assert_eq!(stress_set.warm_up_seconds("virtual-set-1080p"), None);
    assert_eq!(stress_set.warm_up_seconds("slow-to-settle"), Some(90.0));
    assert!(
        serde_json::from_value::<StressSet>(serde_json::json!({
            "stress_projects": {"a": {"gated": false}}
        }))
        .is_err(),
        "an unknown field is refused"
    );
}
