// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A line of `project.jsonl` saying `message` with `attrs`.
fn line(message: &str, attrs: serde_json::Value) -> String {
    serde_json::json!({
        "host_ts": 7, "message": message, "node_run_id": "N", "attrs": attrs,
    })
    .to_string()
}

fn attrs_of_a_tick_answered() -> serde_json::Value {
    serde_json::json!({
        "node": "N", "program_id": 3, "tick": 40, "frame_number": 41, "beat_tick": 42,
        "answered_after_us": 900, "queue_submissions_of_the_device": 1000,
        "imported_versions_claimed": "[(2, \"mask#5\")]",
    })
}

#[test]
fn a_tick_answered_is_read_with_the_versions_it_claimed() {
    let read = FrameProgramTickAnsweredRecord::from_log_line(&line(
        FrameProgramTickAnsweredRecord::MESSAGE,
        attrs_of_a_tick_answered(),
    ))
    .unwrap()
    .unwrap();

    assert_eq!(
        read,
        FrameProgramTickAnsweredRecord {
            node_run_id: "N".to_owned(),
            host_ns: 7,
            program_id: 3,
            beat_tick: Some(42),
            answered_after_us: 900,
            queue_submissions_of_the_device: 1000,
            imported_versions_claimed: vec![ImportedVersionClaimed {
                import: 2,
                surface_id: "mask#5".to_owned(),
            }],
        }
    );
}

#[test]
fn a_tick_answered_without_a_field_is_refused_by_the_field_s_name() {
    for field in [
        "node",
        "program_id",
        "answered_after_us",
        "queue_submissions_of_the_device",
        "imported_versions_claimed",
    ] {
        let mut attrs = attrs_of_a_tick_answered();
        attrs.as_object_mut().unwrap().remove(field);

        let refusal = FrameProgramTickAnsweredRecord::from_log_line(&line(
            FrameProgramTickAnsweredRecord::MESSAGE,
            attrs,
        ))
        .unwrap_err()
        .to_string();

        assert!(refusal.contains(&format!("`{field}`")), "{refusal}");
    }
}

#[test]
fn a_tick_off_the_beat_names_no_tick_of_it() {
    let mut attrs = attrs_of_a_tick_answered();
    attrs.as_object_mut().unwrap().remove("beat_tick");

    let read = FrameProgramTickAnsweredRecord::from_log_line(&line(
        FrameProgramTickAnsweredRecord::MESSAGE,
        attrs,
    ))
    .unwrap()
    .unwrap();

    assert_eq!(read.beat_tick, None);
}

#[test]
fn a_collection_is_read_with_its_members_and_their_ticks_of_the_beat() {
    let attrs = serde_json::json!({
        "why": "EveryExpectedMemberIsIn", "ticks": 2,
        "members": "[(0, \"A\"), (1, \"B\")]", "beat_ticks": "[42]",
    });

    let read = FrameProgramCollectionRecord::from_log_line(&line(
        FrameProgramCollectionRecord::MESSAGE,
        attrs,
    ))
    .unwrap()
    .unwrap();

    assert_eq!(read.members, ["A", "B"]);
    assert_eq!(read.beat_ticks, [42]);
}

#[test]
fn a_collection_that_names_no_tick_of_the_beat_is_refused_by_the_field_s_name() {
    let refusal = FrameProgramCollectionRecord::from_log_line(&line(
        FrameProgramCollectionRecord::MESSAGE,
        serde_json::json!({ "members": "[(0, \"A\")]" }),
    ))
    .unwrap_err()
    .to_string();

    assert!(refusal.contains("`beat_ticks`"), "{refusal}");
}

#[test]
fn only_a_frame_program_tick_s_wait_on_the_gpu_is_read() {
    let wait_of = |op: &str| {
        FrameProgramTickWaitRecord::from_log_line(&line(
            FrameProgramTickWaitRecord::MESSAGE,
            serde_json::json!({ "op": op, "waited_ms": 1.5 }),
        ))
        .unwrap()
    };

    assert_eq!(wait_of("frame_program_tick").unwrap().waited_ms, 1.5);
    assert_eq!(wait_of("run_compute_kernel"), None);
}

/// A run with no wait on the GPU logs none, so a message or module renamed in the engine would
/// read as no wait at all.
#[test]
fn the_engine_still_logs_a_wait_on_the_gpu_where_and_as_it_is_read() {
    let engine = crate::workspace_root()
        .unwrap()
        .join("runtime/streamlib-engine/src");
    let module = TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS
        .split(',')
        .find_map(|directive| {
            directive
                .strip_prefix("streamlib_engine::")?
                .strip_suffix("=debug")
        })
        .unwrap();

    let logged_in =
        std::fs::read_to_string(engine.join(module.replace("::", "/") + ".rs")).unwrap();

    for spelled in [
        FrameProgramTickWaitRecord::MESSAGE,
        FRAME_PROGRAM_TICK_OP,
        "waited_ms",
        "node_run_id",
    ] {
        assert!(logged_in.contains(spelled), "{spelled} is not in {module}");
    }
}
