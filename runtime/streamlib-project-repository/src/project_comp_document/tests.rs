// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

fn document_at(path: &str, bytes: &str) -> ProjectCompDocument {
    ProjectCompDocument {
        path: ProjectRelativeAssetPath::parse(path).unwrap(),
        bytes: Ok(bytes.as_bytes().to_vec()),
    }
}

#[test]
fn a_document_names_its_comp_asset_and_its_comp() {
    let asset = Uuid::new_v4();
    let document = document_at(
        "comps/arm-control.comp.json",
        &format!("{{\"asset\": \"{asset}\", \"nodes\": []}}"),
    );
    assert_eq!(document.comp_name(), "arm-control");
    assert_eq!(document.asset_written_in_it(), Ok(asset));
    assert_eq!(document.comp_asset(Uuid::new_v4()), asset);
}

#[test]
fn a_document_holding_no_readable_asset_still_has_one_stable_identity() {
    let project = Uuid::new_v4();
    for unreadable in ["{", "{\"nodes\": []}", "{\"asset\": \"not-a-uuid\"}"] {
        let document = document_at("comps/main.comp.json", unreadable);
        assert!(document.asset_written_in_it().is_err(), "{unreadable}");
        assert_eq!(
            document.comp_asset(project),
            document_at("comps/main.comp.json", "[]").comp_asset(project)
        );
    }
    assert_ne!(
        document_at("comps/main.comp.json", "{").comp_asset(project),
        document_at("comps/other.comp.json", "{").comp_asset(project)
    );
}

#[test]
fn a_document_that_does_not_read_says_why_and_keeps_a_stable_identity() {
    let project = Uuid::new_v4();
    let unread = ProjectCompDocument {
        path: ProjectRelativeAssetPath::parse("comps/main.comp.json").unwrap(),
        bytes: Err("Permission denied (os error 13)".to_owned()),
    };
    let why = unread.asset_written_in_it().unwrap_err();
    assert!(why.contains("does not read"), "{why}");
    assert_eq!(
        unread.comp_asset(project),
        document_at("comps/main.comp.json", "{").comp_asset(project)
    );
}

#[test]
fn the_project_scan_finds_every_document_outside_what_the_runtime_keeps() {
    let project_directory = tempfile::tempdir().unwrap();
    for path in [
        "comps/main.comp.json",
        "comps/nested/second.comp.json",
        ".tatolab/hidden.comp.json",
        "node_modules/skipped.comp.json",
        "comps/notes.json",
    ] {
        let on_disk = project_directory.path().join(path);
        create_directory_and_its_missing_parents_at_the_process_umask(on_disk.parent().unwrap())
            .unwrap();
        std::fs::write(on_disk, "{}").unwrap();
    }
    let found: Vec<String> = project_comp_documents(project_directory.path())
        .unwrap()
        .into_iter()
        .map(|document| document.path.to_string())
        .collect();
    assert_eq!(
        found,
        ["comps/main.comp.json", "comps/nested/second.comp.json"]
    );
}

#[test]
fn a_project_holding_a_streams_folder_is_refused_saying_streams_are_no_longer_supported() {
    let project_directory = tempfile::tempdir().unwrap();
    let retired = project_directory.path().join("streams");
    create_directory_and_its_missing_parents_at_the_process_umask(&retired).unwrap();
    std::fs::write(retired.join("main.graph.json"), "{}").unwrap();

    let refusal = project_comp_documents(project_directory.path())
        .expect_err("a project holding streams is refused")
        .to_string();

    assert!(
        refusal.contains("streams are no longer supported")
            && refusal.contains("comps/<name>.comp.json"),
        "{refusal}"
    );
}

/// Fail-without-fix: check the top-level comps alone, and what a placed comp names is left
/// out of its fragment without a word.
#[test]
fn a_comp_placing_one_that_names_a_clock_or_its_frames_in_flight_does_not_read() {
    for (key, named, words) in [
        (
            COMP_DOCUMENT_CLOCK_KEY,
            json!({ "mode": "real" }),
            "names a `clock`, which a comp never names",
        ),
        (
            COMP_DOCUMENT_GRAPHICS_FRAMES_IN_FLIGHT_KEY,
            json!(1),
            "names `graphics_frames_in_flight`, which a comp never names",
        ),
    ] {
        a_comp_placing_one_that_names(key, &named, words);
    }
}

/// Assert a comp placing one whose document holds `named` under `key` is left out for `words`.
fn a_comp_placing_one_that_names(key: &str, named: &serde_json::Value, words: &str) {
    let project_directory = tempfile::tempdir().unwrap();
    let project_file = TatolabProjectFile::of_a_new_project("rig");
    std::fs::write(
        project_directory.path().join(crate::PROJECT_FILE_NAME),
        project_file.canonical_bytes().unwrap(),
    )
    .unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(
        project_directory.path().join("comps"),
    )
    .unwrap();
    let (placing, placed) = (Uuid::new_v4(), Uuid::new_v4());
    for (name, document) in [
        (
            "wall",
            json!({
                "asset": placing.to_string(),
                "nodes": [{
                    "id": Uuid::new_v4().to_string(),
                    "name": "camera",
                    "type": COMP_NODE_TYPE,
                    (NODE_INPUT_VALUES_KEY): {
                        (COMP_NODE_HELD_COMP_CONFIG_KEY): {
                            (COMP_DOCUMENT_ASSET_KEY): placed.to_string(),
                        },
                    },
                }],
            }),
        ),
        (
            "camera",
            json!({
                "asset": placed.to_string(),
                "nodes": [],
                (key): named,
            }),
        ),
    ] {
        std::fs::write(
            project_directory
                .path()
                .join(format!("comps/{name}.comp.json")),
            document.to_string(),
        )
        .unwrap();
    }

    let top_level =
        the_top_level_comp_documents(project_directory.path(), project_file.project).unwrap();
    let (reads, does_not_read) =
        the_top_level_comps_that_read(project_directory.path(), &top_level);

    assert!(reads.is_empty(), "{reads:?}");
    assert!(
        matches!(does_not_read.as_slice(), [wall]
            if wall.comp == "wall"
                && wall.why.contains("`camera`")
                && wall.why.contains(words)),
        "{does_not_read:?}"
    );
}
