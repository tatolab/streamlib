// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::{ProjectBeat, ProjectClockSpec};
use super::ProjectBeatSource;

#[test]
fn a_real_clock_names_the_node_whose_frames_drive_its_beat_and_writes_it_back_the_same() {
    let document = serde_json::json!({
        "mode": "real",
        "beat_source": {"node": "camera"},
    });
    let read: ProjectClockSpec = serde_json::from_value(document.clone()).unwrap();
    assert_eq!(
        read,
        ProjectClockSpec::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source: Some(ProjectBeatSource::Node("camera".to_string())),
        }
    );
    assert_eq!(serde_json::to_value(&read).unwrap(), document);
}

#[test]
fn a_real_clock_names_a_presenter_as_what_drives_its_beat_and_writes_it_back_the_same() {
    let document = serde_json::json!({
        "mode": "real",
        "beat_source": "presenter",
    });
    let read: ProjectClockSpec = serde_json::from_value(document.clone()).unwrap();
    assert_eq!(read.beat_source(), Some(&ProjectBeatSource::Presenter));
    assert_eq!(serde_json::to_value(&read).unwrap(), document);
}

#[test]
fn a_real_clock_that_names_no_source_reads_and_writes_as_before() {
    let read: ProjectClockSpec =
        serde_json::from_value(serde_json::json!({"mode": "real"})).unwrap();
    assert_eq!(read.beat_source(), None);
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        serde_json::json!({"mode": "real"})
    );
}

#[test]
fn a_source_naming_no_node_or_an_unknown_kind_is_refused() {
    for refused in [
        serde_json::json!({"mode": "real", "beat_source": {"node": ""}}),
        serde_json::json!({"mode": "real", "beat_source": {"display": "viewer"}}),
        serde_json::json!({"mode": "real", "beat_source": "display"}),
        serde_json::json!({"mode": "stepped", "step_ns": 1, "beat_source": "presenter"}),
        serde_json::json!({"mode": "stepped", "step_ns": 1, "beat_source": {"node": "camera"}}),
        serde_json::json!({"mode": "scaled", "scale": 2.0, "beat_source": {"node": "camera"}}),
    ] {
        assert!(
            serde_json::from_value::<ProjectClockSpec>(refused.clone()).is_err(),
            "{refused} is refused"
        );
    }
}
