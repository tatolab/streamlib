// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// A record of the comp `comp_name` in the project folder `folder`, its UUIDs derived
/// from both names so one pair always gives one record.
fn a_record_of(folder: &str, comp_name: &str) -> ProjectRecord {
    let project_directory = PathBuf::from(format!("/home/someone/{folder}"));
    let project = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, folder.as_bytes());
    let location = ProjectLocation {
        project_directory: project_directory.clone(),
        project,
        comp_asset: uuid::Uuid::new_v5(&project, comp_name.as_bytes()),
    };
    ProjectRecord::of_a_running_project(
        location.project_id_named(folder, comp_name),
        location,
        &ProjectEnvironment {
            interpreter: project_directory.join(".venv/bin/python"),
            project_directory,
        },
    )
}

fn current(record: ProjectRecord) -> ProjectRecordAsRead {
    ProjectRecordAsRead::Current(record)
}

fn file_names_in(directory: &Path) -> Vec<String> {
    let mut file_names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    file_names.sort();
    file_names
}

#[test]
fn a_written_record_reads_back_whole_from_a_file_named_after_its_project_id() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records =
        ProjectRecordsInTheStateDirectory::open(&state_directory.path().join("projects")).unwrap();
    let mut record = a_record_of("camera-app", "preview");
    record.closed = true;
    let project_id = record.project_id.clone();

    records.write(&record).unwrap();

    assert_eq!(
        records.read(&project_id).unwrap(),
        Some(current(record.clone()))
    );
    assert_eq!(records.read_every(), vec![Ok(current(record))]);
    assert_eq!(
        file_names_in(records.projects_directory()),
        [format!("{project_id}.json")]
    );
}

#[test]
fn a_record_of_schema_8_or_earlier_is_read_as_an_earlier_runtimes() {
    for schema_version in [3, 4, 5, 6, 7, 8] {
        let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
        std::fs::write(
            records.projects_directory().join("hello-main-0a1b2c.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema_version": schema_version,
                "project_id": "hello-main-0a1b2c",
                "location": {
                    "project_directory": "/home/someone/hello",
                    "project_function": "project:main",
                },
                "display_name": "main",
                "interpreter": "/home/someone/hello/.venv/bin/python",
                "graph": {"comp": "main", "nodes": [], "links": []},
                "stopped": false,
                "failed_because": null,
                "runtime_crashes_in_a_row_implicating_it": 0,
                "pending_project_actions": [],
            }))
            .unwrap(),
        )
        .unwrap();

        assert_eq!(
            records.read("hello-main-0a1b2c").unwrap(),
            Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(
                ProjectRecordOfAnEarlierRuntime {
                    project_id: "hello-main-0a1b2c".to_string(),
                    schema_version,
                    project_directory: Some(PathBuf::from("/home/someone/hello")),
                }
            )),
            "schema {schema_version}"
        );
    }
}

#[test]
fn a_current_record_holding_a_graph_is_refused() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of("camera-app", "preview");
    let mut written = serde_json::to_value(&record).unwrap();
    written["graph"] = serde_json::json!({"nodes": [], "links": []});
    std::fs::write(
        records.record_path_of(&record.project_id).unwrap(),
        serde_json::to_vec(&written).unwrap(),
    )
    .unwrap();

    let refusal = records.read(&record.project_id).unwrap_err().to_string();

    assert!(refusal.contains("graph"), "{refusal}");
}

#[test]
fn a_failed_record_reads_back_whole() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let mut record = a_record_of("camera-app", "preview");
    record.failed_because = Some("the graph document does not parse".to_string());

    records.write(&record).unwrap();

    assert_eq!(record.listing_state(), OpenProjectListingState::Failed);
    assert_eq!(
        records.read(&record.project_id).unwrap(),
        Some(current(record))
    );
}

#[test]
fn a_failure_reads_back_with_its_kind_and_one_recorded_before_kinds_reads_as_a_refused_load() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    for kind in [
        ProjectFailureKind::ProjectVenvNotMade,
        ProjectFailureKind::LoadRefused,
        ProjectFailureKind::ProjectShuttingDown,
        ProjectFailureKind::GraphEditsHeldOpen,
        ProjectFailureKind::GpuContextNotMade,
        ProjectFailureKind::GpuLost,
        ProjectFailureKind::ProjectClockNotRunnable,
        ProjectFailureKind::ProjectClockBoardNotMade,
        ProjectFailureKind::GraphCompileFailed,
        ProjectFailureKind::StepCoordinatorNotStarted,
        ProjectFailureKind::NodeTypeNotDescribed,
        ProjectFailureKind::LinkRefused,
        ProjectFailureKind::KeepsCrashingTheRuntime,
    ] {
        let mut record = a_record_of("camera-app", "preview");
        record.fail_as(kind, format!("{kind:?}"));
        records.write(&record).unwrap();

        let Some(ProjectRecordAsRead::Current(read)) = records.read(&record.project_id).unwrap()
        else {
            panic!("the record reads back current");
        };
        assert_eq!(
            read.failure(),
            Some(ProjectFailure::of_the_project(kind, format!("{kind:?}")))
        );
    }

    let mut written_before_kinds =
        serde_json::to_value(a_record_of("camera-app", "preview")).unwrap();
    written_before_kinds["failed_because"] = serde_json::json!("it crashed the runtime");
    assert_eq!(written_before_kinds.get("failed_as"), None);
    let read: ProjectRecord = serde_json::from_value(written_before_kinds).unwrap();
    assert_eq!(
        read.failure(),
        Some(ProjectFailure::of_the_project(
            ProjectFailureKind::LoadRefused,
            "it crashed the runtime".to_owned()
        ))
    );
}

#[test]
fn a_record_lists_running_until_it_fails_or_its_project_closes() {
    let mut record = a_record_of("camera-app", "preview");
    assert_eq!(record.listing_state(), OpenProjectListingState::Running);
    record.fail_as(ProjectFailureKind::GpuContextNotMade, "refused".to_owned());
    assert_eq!(record.listing_state(), OpenProjectListingState::Failed);
    record.mark_running_resetting_its_crash_count();
    assert_eq!(record.listing_state(), OpenProjectListingState::Running);
    record.mark_closed();
    assert_eq!(record.listing_state(), OpenProjectListingState::Closed);
}

/// A record whose start was refused starts again by itself while its project is open; one whose
/// shutdown was requested, one failed for another reason, one crashing the runtime, and one
/// closed, closing or being removed does not. A start that lands forgets only a refused start.
///
/// Mental-revert: a refused start recorded as any other failure is held from its document at the
/// runtime's next start and never tried again.
#[test]
fn a_record_whose_start_was_refused_starts_again_by_itself_until_its_project_closes() {
    for kind in [
        ProjectFailureKind::GraphEditsHeldOpen,
        ProjectFailureKind::GpuContextNotMade,
        ProjectFailureKind::GpuLost,
        ProjectFailureKind::ProjectClockNotRunnable,
        ProjectFailureKind::ProjectClockBoardNotMade,
        ProjectFailureKind::GraphCompileFailed,
        ProjectFailureKind::StepCoordinatorNotStarted,
    ] {
        let mut record = a_record_of("camera-app", "preview");
        record.fail_as(kind, "refused".to_owned());
        assert!(record.starts_again_by_itself(), "{kind:?}");
        record.forget_its_refused_start();
        assert_eq!(record.failure(), None, "{kind:?}");
    }
    for kind in [
        ProjectFailureKind::ProjectVenvNotMade,
        ProjectFailureKind::LoadRefused,
        ProjectFailureKind::ProjectShuttingDown,
        ProjectFailureKind::NodeTypeNotDescribed,
        ProjectFailureKind::LinkRefused,
        ProjectFailureKind::KeepsCrashingTheRuntime,
    ] {
        let mut record = a_record_of("camera-app", "preview");
        record.fail_as(kind, "failed".to_owned());
        assert!(!record.starts_again_by_itself(), "{kind:?}");
        record.forget_its_refused_start();
        assert!(record.is_failed(), "{kind:?}");
    }

    let refused = || {
        let mut record = a_record_of("camera-app", "preview");
        record.fail_as(ProjectFailureKind::GpuContextNotMade, "refused".to_owned());
        record
    };
    let mut closed = refused();
    closed.mark_closed();
    let mut closing = refused();
    closing.queue_the_pending_project_action("action-1", PendingProjectActionKind::Close);
    let mut being_removed = refused();
    being_removed.queue_the_pending_project_action("action-2", PendingProjectActionKind::Remove);
    for record in [&closing, &being_removed] {
        assert!(
            record.waits_to_start_again(),
            "a queued close or removal may yet be canceled: {record:?}"
        );
    }
    assert!(!closed.waits_to_start_again(), "{closed:?}");
    for record in [closed, closing, being_removed] {
        assert!(!record.starts_again_by_itself(), "{record:?}");
    }
    assert!(!a_record_of("camera-app", "preview").starts_again_by_itself());
}

#[test]
fn a_record_whose_id_begins_with_a_dot_is_read_like_any_other() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of(".config-app", "preview");
    assert!(
        record.project_id.starts_with(".config-app-"),
        "{}",
        record.project_id
    );

    records.write(&record).unwrap();

    assert_eq!(records.read_every(), vec![Ok(current(record))]);
}

#[test]
fn a_record_holds_its_id_and_location_under_the_current_schema_and_no_display_name() {
    let record = a_record_of("camera-app", "preview");

    let written = serde_json::to_value(&record).unwrap();

    assert_eq!(written["schema_version"], PROJECT_RECORD_SCHEMA_VERSION);
    assert_eq!(written["pending_project_actions"], serde_json::json!([]));
    assert_eq!(written["project_id"], record.project_id);
    assert_eq!(
        written["location"],
        serde_json::json!({
            "project_directory": "/home/someone/camera-app",
            "project": record.location.project.to_string(),
            "comp_asset": record.location.comp_asset.to_string(),
        })
    );
    assert_eq!(written.get("graph"), None);
    assert_eq!(written.get("display_name"), None);
}

#[cfg(unix)]
#[test]
fn the_projects_directory_is_owner_only_and_each_record_is_its_owners_alone() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let projects_directory = state_directory.path().join("projects");
    let records = ProjectRecordsInTheStateDirectory::open(&projects_directory).unwrap();
    let record = a_record_of("camera-app", "preview");

    records.write(&record).unwrap();

    let mode_of = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode_of(&projects_directory), 0o700);
    assert_eq!(
        mode_of(&records.record_path_of(&record.project_id).unwrap()),
        0o600
    );
}

#[test]
fn a_rewrite_replaces_the_record_whole_and_leaves_no_temporary_file() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let first = a_record_of("camera-app", "preview");
    records.write(&first).unwrap();

    let mut closed = first.clone();
    closed.closed = true;
    records.write(&closed).unwrap();

    assert_eq!(
        records.read(&first.project_id).unwrap(),
        Some(current(closed))
    );
    assert_eq!(
        file_names_in(records.projects_directory()),
        [format!("{}.json", first.project_id)]
    );
}

#[test]
fn every_record_is_read_and_each_unreadable_one_is_reported_by_its_path() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let directory = records.projects_directory().to_path_buf();
    let camera = a_record_of("a-camera", "main");
    records.write(&camera).unwrap();
    std::fs::write(directory.join("b-malformed.json"), b"{ not json").unwrap();
    let mut later_schema = serde_json::to_value(a_record_of("c-later", "main")).unwrap();
    later_schema["schema_version"] = serde_json::json!(PROJECT_RECORD_SCHEMA_VERSION + 1);
    later_schema["crashed_at"] = serde_json::json!("2026-10-10T00:00:00Z");
    std::fs::write(
        directory.join("c-later.json"),
        serde_json::to_vec(&later_schema).unwrap(),
    )
    .unwrap();
    std::fs::write(directory.join("notes.txt"), b"not a record").unwrap();
    std::fs::write(directory.join(".e-half.json.1.0.tmp"), b"{").unwrap();

    let every_record = records.read_every();

    assert_eq!(every_record.len(), 3, "{every_record:?}");
    assert_eq!(every_record[0], Ok(current(camera)));
    let malformed = every_record[1].as_ref().unwrap_err();
    assert_eq!(malformed.path, directory.join("b-malformed.json"));
    assert!(malformed.reason.contains("not JSON"), "{malformed}");
    let later = every_record[2].as_ref().unwrap_err();
    assert_eq!(later.path, directory.join("c-later.json"));
    assert!(
        later.reason.contains(&format!(
            "schema version {}",
            PROJECT_RECORD_SCHEMA_VERSION + 1
        )),
        "{later}"
    );
}

#[test]
fn updates_from_many_threads_each_keep_what_the_others_changed() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of("camera-app", "preview");
    records.write(&record).unwrap();

    std::thread::scope(|scope| {
        for action_number in 0..16 {
            let records = records.clone();
            let project_id = record.project_id.clone();
            scope.spawn(move || {
                records
                    .change_the_record(&project_id, |recorded| {
                        recorded.queue_the_pending_project_action(
                            &format!("R-{action_number}"),
                            PendingProjectActionKind::Close,
                        );
                    })
                    .unwrap();
            });
        }
    });

    let Some(ProjectRecordAsRead::Current(updated)) = records.read(&record.project_id).unwrap()
    else {
        panic!("the record is gone");
    };
    assert_eq!(updated.pending_project_actions.len(), 16);
}

#[test]
fn a_loads_record_keeps_the_pending_actions_queued_while_it_loaded() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let mut renamed_while_it_loaded = a_record_of("camera-app", "preview");
    renamed_while_it_loaded
        .queue_the_pending_project_action("R-3", PendingProjectActionKind::Close);
    records.write(&renamed_while_it_loaded).unwrap();
    let mut what_the_load_made = a_record_of("camera-app", "preview");
    what_the_load_made.failed_because = Some("it raised".to_string());

    let written = records
        .write_the_record_a_load_made(what_the_load_made)
        .unwrap();

    assert_eq!(written.failed_because.as_deref(), Some("it raised"));
    assert_eq!(
        written.pending_project_actions,
        renamed_while_it_loaded.pending_project_actions
    );
    assert_eq!(
        records.read(&written.project_id).unwrap(),
        Some(current(written))
    );
}

#[test]
fn a_loads_record_keeps_the_project_time_held_as_a_close_and_open_of_its_project_leaves_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let mut held_before_it_closed = a_record_of("camera-app", "preview");
    held_before_it_closed.project_time_held = true;
    records.write(&held_before_it_closed).unwrap();

    let written = records
        .write_the_record_a_load_made(a_record_of("camera-app", "preview"))
        .unwrap();

    assert!(written.project_time_held);
    assert_eq!(
        records.read(&written.project_id).unwrap(),
        Some(current(written))
    );
}

/// Write `record` as an earlier runtime of the current schema did, `retired` laid over its
/// fields, and answer what this runtime reads back.
fn read_back_as_written_with(
    records: &ProjectRecordsInTheStateDirectory,
    record: &ProjectRecord,
    retired: serde_json::Value,
) -> ProjectRecord {
    let mut written = serde_json::to_value(record).unwrap();
    for (field, value) in retired.as_object().unwrap() {
        written[field] = value.clone();
    }
    std::fs::write(
        records.record_path_of(&record.project_id).unwrap(),
        serde_json::to_vec(&written).unwrap(),
    )
    .unwrap();
    let Some(ProjectRecordAsRead::Current(read_back)) = records.read(&record.project_id).unwrap()
    else {
        panic!("the record reads back current");
    };
    read_back
}

/// A record an earlier runtime wrote paused or stopped, or with a stop queued on it, reads back
/// running: a comp is stopped only by its project's close.
///
/// Mental-revert: reading the retired fields as unknown reports each such record unreadable, so
/// its project is never loaded again.
#[test]
fn a_record_an_earlier_runtime_wrote_paused_or_stopped_reads_back_running() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let mut record = a_record_of("camera-app", "preview");
    record.queue_the_pending_project_action("R-2", PendingProjectActionKind::Remove);

    let read_back = read_back_as_written_with(
        &records,
        &record,
        serde_json::json!({
            "paused": true,
            "stopped": true,
            "pending_project_actions": [
                { "action_id": "R-1", "kind": "stop" },
                { "action_id": "R-2", "kind": "remove" },
            ],
        }),
    );

    assert_eq!(read_back, record);
    assert_eq!(read_back.listing_state(), OpenProjectListingState::Running);
}

/// A record whose start an earlier runtime refused under the one kind it gave every refused
/// start reads back with that failure forgotten, so the project starts and a refusal names its
/// own cause.
#[test]
fn a_start_an_earlier_runtime_refused_without_its_cause_reads_back_forgotten() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of("camera-app", "preview");

    let read_back = read_back_as_written_with(
        &records,
        &record,
        serde_json::json!({ "failed_as": "start_refused", "failed_because": "refused" }),
    );

    assert_eq!(read_back, record);
    assert_eq!(read_back.failure(), None);
}

#[test]
fn a_record_this_runtime_writes_carries_no_pause_and_no_stop() {
    let record = serde_json::to_value(a_record_of("camera-app", "preview")).unwrap();
    assert!(record.get("paused").is_none(), "{record}");
    assert!(record.get("stopped").is_none(), "{record}");
}

#[test]
fn a_pending_close_records_a_record_closed_until_its_action_finishes_it() {
    let mut record = a_record_of("camera-app", "preview");
    assert!(!record.is_closed_once_its_pending_project_actions_run());

    record.queue_the_pending_project_action("R-1", PendingProjectActionKind::Close);
    assert!(record.is_closed_once_its_pending_project_actions_run());
    record.finish_the_pending_project_action("R-1");
    assert!(!record.is_closed_once_its_pending_project_actions_run());
    assert!(record.pending_project_actions.is_empty());
}

#[test]
fn a_schema_2_record_is_read_as_an_earlier_runtimes_keyed_by_its_file_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    std::fs::write(
        records.projects_directory().join("main.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 2,
            "comp_name": "main",
            "project_directory": "/home/someone/hello",
            "interpreter": "/home/someone/hello/.venv/bin/python",
            "project_function": null,
            "graph": {"comp": "main", "nodes": [], "links": []},
            "stopped": false,
            "failed_because": null,
            "runtime_crashes_in_a_row_implicating_it": 0,
            "exposure_rulings": [],
        }))
        .unwrap(),
    )
    .unwrap();

    let earlier = ProjectRecordOfAnEarlierRuntime {
        project_id: "main".to_string(),
        schema_version: 2,
        project_directory: Some(PathBuf::from("/home/someone/hello")),
    };
    assert_eq!(
        records.read_every(),
        vec![Ok(ProjectRecordAsRead::RecordedByAnEarlierRuntime(
            earlier.clone()
        ))]
    );
    assert_eq!(
        records.read("main").unwrap(),
        Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(
            earlier.clone()
        ))
    );
    let failed_because = earlier.failed_because();
    assert!(
        failed_because.contains("an earlier runtime recorded it"),
        "{failed_because}"
    );
    assert!(
        failed_because.contains("run it again with `tatolab open` in /home/someone/hello"),
        "{failed_because}"
    );
    assert!(records.remove("main").unwrap());
    assert!(records.read_every().is_empty());
}

#[test]
fn a_record_whose_project_id_is_not_its_file_name_is_reported_unreadable_by_its_path() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let camera = a_record_of("a-camera", "main");
    records.write(&camera).unwrap();
    let renamed_copy = records.projects_directory().join("zz-copy.json");
    std::fs::copy(
        records.record_path_of(&camera.project_id).unwrap(),
        &renamed_copy,
    )
    .unwrap();

    let every_record = records.read_every();

    assert_eq!(every_record.len(), 2, "{every_record:?}");
    assert_eq!(every_record[0], Ok(current(camera.clone())));
    let mismatched = every_record[1].as_ref().unwrap_err();
    assert_eq!(mismatched.path, renamed_copy);
    assert!(
        mismatched
            .reason
            .contains(&format!("`{}`", camera.project_id)),
        "{mismatched}"
    );
    let refusal = records.read("zz-copy").unwrap_err();
    assert_eq!(refusal.path, renamed_copy);
}

#[test]
fn a_record_carrying_a_field_this_runtime_does_not_read_is_reported_naming_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of("camera-app", "preview");
    let mut record_document = serde_json::to_value(&record).unwrap();
    record_document["stoped"] = serde_json::json!(true);
    std::fs::write(
        records.record_path_of(&record.project_id).unwrap(),
        serde_json::to_vec(&record_document).unwrap(),
    )
    .unwrap();

    let refusal = records.read(&record.project_id).unwrap_err().to_string();

    assert!(
        refusal.contains(&format!("{}.json", record.project_id)),
        "{refusal}"
    );
    assert!(refusal.contains("stoped"), "{refusal}");
}

#[test]
fn a_removed_record_is_gone_and_removing_it_again_reports_there_was_none() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();
    let record = a_record_of("camera-app", "preview");
    records.write(&record).unwrap();

    assert!(records.remove(&record.project_id).unwrap());
    assert_eq!(records.read(&record.project_id).unwrap(), None);
    assert!(!records.remove(&record.project_id).unwrap());
    assert!(records.read_every().is_empty());
}

#[test]
fn a_name_that_is_not_a_project_id_names_no_record() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let records = ProjectRecordsInTheStateDirectory::open(state_directory.path()).unwrap();

    assert_eq!(records.record_path_of("../escape"), None);
    assert_eq!(records.read("Camera Preview").unwrap(), None);
    assert!(!records.remove("Camera Preview").unwrap());
}

#[test]
fn a_comps_path_that_is_not_a_directory_is_refused_by_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let not_a_directory = state_directory.path().join("projects");
    std::fs::write(&not_a_directory, b"").unwrap();

    let refusal = ProjectRecordsInTheStateDirectory::open(&not_a_directory)
        .unwrap_err()
        .to_string();

    assert!(
        refusal.contains(&not_a_directory.display().to_string()),
        "{refusal}"
    );
}
