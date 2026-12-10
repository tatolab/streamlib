// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `set_project_colour_config` saves the OpenColorIO config a project names with it, and
//! `list_colour_config` answers what that config offers as the project's interpreter reads it.

use std::os::unix::fs::PermissionsExt;

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// Stand the project's venv interpreter in with a shell script printing `document`, as the
/// listing entry prints it, so the operation is driven without a Python environment.
fn the_projects_interpreter_prints(project_directory: &Path, document: &Value) {
    let interpreter = project_directory.join(".venv/bin/python");
    create_directory_and_its_missing_parents_at_the_process_umask(interpreter.parent().unwrap())
        .unwrap();
    std::fs::write(
        &interpreter,
        format!("#!/bin/sh\ncat > /dev/null\nprintf '%s\\n' '{document}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&interpreter, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn a_colour_config_in_the_project_is_saved_with_it_and_one_that_is_not_there_is_refused() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let missing = served
        .tool_call(
            "set_project_colour_config",
            json!({ "config": "colour/config.ocio" }),
        )
        .await;
    assert!(
        the_error_text_of(&missing)
            .contains("there is no OpenColorIO config at `colour/config.ocio`"),
        "{missing}"
    );
    let leaving = served
        .tool_call(
            "set_project_colour_config",
            json!({ "config": "../elsewhere.ocio" }),
        )
        .await;
    assert!(
        the_error_text_of(&leaving).contains("there is no OpenColorIO config"),
        "{leaving}"
    );

    let colour_folder = served.project_directory().join("colour");
    create_directory_and_its_missing_parents_at_the_process_umask(&colour_folder).unwrap();
    std::fs::write(
        colour_folder.join("config.ocio"),
        "ocio_profile_version: 2\n",
    )
    .unwrap();
    let named = served
        .answered(
            "set_project_colour_config",
            json!({ "config": "colour/config.ocio" }),
        )
        .await;
    assert_eq!(named["project_colour_config"], "colour/config.ocio");
    let project_file: Value = serde_json::from_slice(
        &std::fs::read(served.project_directory().join("tatolab-project.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(project_file["colour_config"], "colour/config.ocio");

    let built_in = served
        .answered(
            "set_project_colour_config",
            json!({ "config": "ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5" }),
        )
        .await;
    assert_eq!(
        built_in["project_colour_config"],
        "ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5"
    );
    let cleared = served
        .answered("set_project_colour_config", json!({ "config": " " }))
        .await;
    assert_eq!(cleared["project_colour_config"], Value::Null);
    assert_eq!(
        &served.history_subjects_newest_first()[..3],
        [
            "set_project_colour_config",
            "set_project_colour_config",
            "set_project_colour_config"
        ]
    );
}

#[tokio::test]
async fn the_listing_answers_the_config_the_projects_interpreter_reads_by_name_and_family() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    the_projects_interpreter_prints(
        &served.project_directory(),
        &json!({
            "config": "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6",
            "listing": {
                "default_display": "sRGB - Display",
                "default_view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "colour_spaces": [
                    { "name": "ACEScg", "family": "ACES", "encoding": "scene-linear", "aliases": ["aces2065-1"] }
                ],
                "displays": [{ "name": "sRGB - Display", "views": ["ACES 2.0 - SDR 100 nits (Rec.709)", "Un-tone-mapped"] }],
                "looks": [{ "name": "ACES 1.3 Reference Gamut Compression", "process_space": "ACES2065-1" }]
            }
        }),
    );

    let listed = served.answered("list_colour_config", json!({})).await;

    assert_eq!(
        listed["config"],
        "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6"
    );
    assert_eq!(listed["colour_spaces"][0]["name"], "ACEScg");
    assert_eq!(listed["colour_spaces"][0]["family"], "ACES");
    assert_eq!(listed["displays"][0]["views"][1], "Un-tone-mapped");
    assert_eq!(listed["looks"][0]["process_space"], "ACES2065-1");
    assert_eq!(listed["default_view"], "ACES 2.0 - SDR 100 nits (Rec.709)");
}

#[tokio::test]
async fn a_config_that_does_not_open_is_refused_in_the_interpreters_words() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    the_projects_interpreter_prints(
        &served.project_directory(),
        &json!({
            "config": "colour/config.ocio",
            "failed_because": "the OCIO config colour/config.ocio does not open: not a config"
        }),
    );

    let refused = served.tool_call("list_colour_config", json!({})).await;

    let words = the_error_text_of(&refused);
    assert!(words.contains("list_colour_config failed"), "{words}");
    assert!(words.contains("does not open: not a config"), "{words}");
}
