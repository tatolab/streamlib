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
        "answered_after_us": 900, "outcome": "Submitted", "imported_versions_claimed": "[[2,\"mask#5\"]]",
        "imported_versions_still_written": "[[0,\"video#9\"]]",
    })
}

#[test]
fn a_tick_answered_is_read_with_its_outcome_and_the_versions_it_read() {
    let read = FrameProgramTickAnsweredRecord::from_log_line(&line(
        FrameProgramTickAnsweredRecord::MESSAGE,
        attrs_of_a_tick_answered(),
    ))
    .unwrap()
    .unwrap();

    assert_eq!(
        read,
        FrameProgramTickAnsweredRecord {
            node: "N".to_owned(),
            host_ns: 7,
            program_id: 3,
            beat_tick: Some(42),
            answered_after_us: 900,
            outcome: "Submitted".to_owned(),
            imported_versions_claimed: vec![VersionOfAnImport {
                import: 2,
                surface_id: "mask#5".to_owned(),
            }],
            imported_versions_still_written: vec![VersionOfAnImport {
                import: 0,
                surface_id: "video#9".to_owned(),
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
        "outcome",
        "imported_versions_claimed",
        "imported_versions_still_written",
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
fn a_queue_submission_is_read_with_its_number_and_the_nodes_whose_work_it_carries() {
    let read =
        |attrs| QueueSubmissionRecord::from_log_line(&line(QueueSubmissionRecord::MESSAGE, attrs));

    let of_two = read(serde_json::json!({ "number": 9, "carries": "[[\"A\",42],[\"B\",null]]" }));
    let of_nobody = read(serde_json::json!({ "number": 10, "carries": "[]" }));

    assert_eq!(
        of_two.unwrap().unwrap(),
        QueueSubmissionRecord {
            host_ns: 7,
            number: 9,
            carries: vec![("A".to_owned(), Some(42)), ("B".to_owned(), None)],
        }
    );
    assert!(of_nobody.unwrap().unwrap().carries.is_empty());
    for (attrs, lacking) in [
        (serde_json::json!({ "number": 9 }), "`carries`"),
        (serde_json::json!({ "carries": "[]" }), "`number`"),
    ] {
        let refusal = read(attrs).unwrap_err().to_string();
        assert!(refusal.contains(lacking), "{refusal}");
    }
}

#[test]
fn a_warning_of_records_dropped_is_read_with_its_count() {
    let dropped_in = |message: &str| {
        LogRecordsDroppedRecord::from_log_line(&line(message, serde_json::json!({})))
            .unwrap()
            .map(|record| record.dropped)
    };

    assert_eq!(dropped_in("dropped 12 log records"), Some(12));
    assert_eq!(dropped_in("the node reads its log records"), None);
}

#[test]
fn a_wait_on_the_gpu_is_read_with_the_node_and_what_it_asked_for() {
    let read = HostWaitRecord::from_log_line(&line(
        HostWaitRecord::MESSAGE,
        serde_json::json!({ "op": "run_compute_kernel", "waited_ms": 1.5 }),
    ));

    assert_eq!(
        read.unwrap().unwrap(),
        HostWaitRecord {
            node: "N".to_owned(),
            host_ns: 7,
            op: "run_compute_kernel".to_owned(),
            waited_ms: 1.5,
        }
    );
}

#[test]
fn the_start_of_a_helper_process_is_read_with_its_node_s_type() {
    let read = HelperProcessStartedRecord::from_log_line(&line(
        HelperProcessStartedRecord::MESSAGE,
        serde_json::json!({ "entrypoint": "nodes.mask:Mask", "pid": 12 }),
    ));

    assert_eq!(
        read.unwrap().unwrap(),
        HelperProcessStartedRecord {
            node: "N".to_owned(),
            host_ns: 7,
            node_type: "nodes.mask:Mask".to_owned(),
        }
    );
}

/// A message, field or target renamed in the engine would read as a run that logged none of it.
#[test]
fn the_engine_still_logs_each_record_where_and_as_it_is_read() {
    let repository_root = crate::workspace_root().unwrap();
    let engine = repository_root.join("runtime/streamlib-engine/src");
    let bridge = "core/compiler/compiler_ops/subprocess_bridge";
    let [answered, waited, submitted, dropped] = [
        format!("{bridge}/subprocess_bridge_frame_program_worker.rs"),
        format!("{bridge}/host_wait_on_the_gpu_logged.rs"),
        "vulkan/rhi/device/whose_work_a_queue_submission_carries.rs".to_owned(),
        "core/logging/worker.rs".to_owned(),
    ];

    for (module, spelled) in [
        (
            &answered,
            &[
                FrameProgramTickAnsweredRecord::MESSAGE,
                "target: \"streamlib::frame_program_compile\"",
                "node = ",
                "program_id = ",
                "beat_tick = ",
                "answered_after_us = ",
                "outcome = ",
                "imported_versions_claimed = ",
                "imported_versions_still_written = ",
            ][..],
        ),
        (
            &waited,
            &[
                HostWaitRecord::MESSAGE,
                FRAME_PROGRAM_TICK_OP,
                "waited_ms = ",
                "node_run_id,",
            ][..],
        ),
        (
            &submitted,
            &[
                QueueSubmissionRecord::MESSAGE,
                "target: \"streamlib::queue_submission\"",
                "number,",
                "carries = ",
            ][..],
        ),
        (
            &dropped,
            &["\"dropped {dropped_record_count} log records\""][..],
        ),
    ] {
        let logged_in = std::fs::read_to_string(engine.join(module)).unwrap();
        for spelled in spelled {
            assert!(logged_in.contains(spelled), "{spelled} is not in {module}");
        }
    }
    let the_node_s_helper = "sdk/streamlib-python-wheel/python/tatolab/runtime/\
                             _node_interpreter_bootstrap.py";
    let started = std::fs::read_to_string(repository_root.join(the_node_s_helper)).unwrap();
    let spelled = format!(
        "log.info(\"{}\", entrypoint=",
        HelperProcessStartedRecord::MESSAGE
    );
    assert!(
        started.contains(&spelled),
        "{spelled} is not in {the_node_s_helper}"
    );
    for admitted in [
        "streamlib::frame_program_compile=debug".to_owned(),
        "streamlib::queue_submission=debug".to_owned(),
        format!(
            "streamlib_engine::{}=debug",
            waited.trim_end_matches(".rs").replace('/', "::")
        ),
    ] {
        assert!(
            TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS
                .split(',')
                .any(|directive| directive == admitted),
            "{admitted} is not admitted"
        );
    }
}
