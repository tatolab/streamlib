// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Project files written, read, listed, saved and undone over the socket, a
//! node file made from the template, and a project renamed, described, covered,
//! duplicated and deleted.

use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

/// `write_project_file` writes a file of the project as one commit that `undo` reverses,
/// `read_project_file` answers its bytes whole, and a path outside the project is refused.
#[tokio::test]
async fn a_project_file_written_over_the_socket_is_read_back_listed_and_undone() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;

    let written = served
        .answered(
            "write_project_file",
            json!({ "path": "views/panel/logo.png", "content_base64": "iVBORw0KGgoA//6A" }),
        )
        .await;
    assert_eq!(written["path"], "views/panel/logo.png");
    assert_eq!(
        served.history_subjects_newest_first()[0],
        "write_project_file views/panel/logo.png"
    );
    let read = served
        .answered(
            "read_project_file",
            json!({ "path": "views/panel/logo.png" }),
        )
        .await;
    assert_eq!(read["content_base64"], "iVBORw0KGgoA//6A");
    assert_eq!(read["byte_len"], 12);
    let listed = served
        .answered("list_project_files", json!({ "under": "views" }))
        .await;
    assert_eq!(
        listed["files"],
        json!([{ "path": "views/panel/logo.png", "byte_len": 12 }])
    );

    served.answered("undo", json!({})).await;

    assert!(
        !served
            .project_directory()
            .join("views/panel/logo.png")
            .exists()
    );
    let refused = the_error_text_of(
        &served
            .tool_call(
                "write_project_file",
                json!({ "path": "../outside.py", "content": "x" }),
            )
            .await,
    );
    assert!(
        refused.starts_with("write_project_file failed: "),
        "{refused}"
    );
    assert!(
        !served
            .project_parent_directory
            .path()
            .join("outside.py")
            .exists()
    );
}

/// A `read_project_file` of a file the project does not hold is refused as `file_not_found`,
/// naming the file, through the one repository call every file operation makes.
#[tokio::test]
async fn a_read_of_a_project_file_the_project_does_not_hold_answers_file_not_found_at_its_path() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let refusal = crate::mcp::tests::the_refusal_of_a_tool_result(
        &served
            .tool_call("read_project_file", json!({ "path": "nodes/absent.py" }))
            .await,
    );
    assert_eq!(
        refusal.refusal_code,
        ControlOperationRefusalCode::FileNotFound
    );
    assert_eq!(
        refusal.refused_file.map(|place| place.path),
        Some("nodes/absent.py".to_owned())
    );
    assert_eq!(refusal.action, "read_project_file");
    assert!(
        refusal
            .runtime_words
            .starts_with("read_project_file failed: "),
        "{}",
        refusal.runtime_words
    );
}

/// `undo` and `add_dependency` pass on the project repository's typed refusal: a project file
/// that does not read answers its code and names the file.
#[tokio::test]
async fn undo_and_add_dependency_answer_the_code_and_file_of_a_project_file_that_does_not_read() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let project_file = served.project_directory().join("tatolab-project.json");
    std::fs::write(&project_file, b"not json").unwrap();
    let project_file_as_the_runtime_resolves_it = resolve_every_link_in(&project_file).unwrap();
    let source = served.a_file_outside_the_project("imported.zip", b"PK");

    for (tool_name, arguments) in [
        ("undo", json!({})),
        ("add_dependency", json!({ "source": source })),
    ] {
        let refusal = crate::mcp::tests::the_refusal_of_a_tool_result(
            &served.tool_call(tool_name, arguments).await,
        );
        assert_eq!(
            refusal.refusal_code,
            ControlOperationRefusalCode::Refused,
            "{tool_name}"
        );
        assert_eq!(
            refusal.refused_file.map(|place| place.path),
            Some(
                project_file_as_the_runtime_resolves_it
                    .to_string_lossy()
                    .into_owned()
            ),
            "{tool_name}: {}",
            refusal.runtime_words
        );
        assert!(
            refusal.runtime_words.contains("could not be read"),
            "{}",
            refusal.runtime_words
        );
    }
}

/// A `write_project_file` carrying the `content_sha256` its `read_project_file` answered is
/// refused in the runtime's words once another write changed the file, leaving the file as the
/// other write left it; the hash the read and each write answer chains the next save.
#[tokio::test]
async fn a_project_file_save_carrying_a_stale_hash_is_refused_over_the_socket() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let first_written = served
        .answered(
            "write_project_file",
            json!({ "path": "nodes/camera.py", "content": "as read\n" }),
        )
        .await;
    let read = served
        .answered("read_project_file", json!({ "path": "nodes/camera.py" }))
        .await;
    assert_eq!(read["content_sha256"], first_written["content_sha256"]);
    assert_eq!(
        read["content_sha256"],
        content_sha256_of(b"as read\n").as_str()
    );
    let saved = served
        .answered(
            "write_project_file",
            json!({
                "path": "nodes/camera.py",
                "content": "saved\n",
                "expected_sha256": read["content_sha256"],
            }),
        )
        .await;
    served
        .answered(
            "write_project_file",
            json!({ "path": "nodes/camera.py", "content": "by the agent\n" }),
        )
        .await;

    let refusal = crate::mcp::tests::the_refusal_of_a_tool_result(
        &served
            .tool_call(
                "write_project_file",
                json!({
                    "path": "nodes/camera.py",
                    "content": "the studio save\n",
                    "expected_sha256": saved["content_sha256"],
                }),
            )
            .await,
    );
    assert_eq!(
        refusal.refusal_code,
        ControlOperationRefusalCode::FileChangedSinceItWasRead
    );
    assert_eq!(
        refusal.refused_file.map(|place| place.path),
        Some("nodes/camera.py".to_owned())
    );
    let refused = refusal.runtime_words;
    assert_eq!(
        refused,
        "write_project_file failed: `nodes/camera.py` changed since it was read, so this write \
         would overwrite that change; nothing was written. Read the file again to see what it \
         holds now"
    );
    assert_eq!(
        std::fs::read(served.project_directory().join("nodes/camera.py")).unwrap(),
        b"by the agent\n"
    );

    let already_held = the_error_text_of(
        &served
            .tool_call(
                "write_project_file",
                json!({ "path": "nodes/camera.py", "content": "by the agent\n" }),
            )
            .await,
    );
    assert_eq!(
        already_held,
        "write_project_file failed: `nodes/camera.py` already holds this content, so the write \
         has nothing to change"
    );
}

/// `create_node_file` writes the runtime's node template, its node named after the file, as
/// one commit that `undo` takes out, and refuses a path that already holds a file or names no
/// importable module.
#[tokio::test]
async fn a_node_file_created_from_the_template_names_its_node_type_and_undoes() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;

    let created = served
        .answered("create_node_file", json!({ "path": "nodes/edge_glow.py" }))
        .await;

    assert_eq!(created["path"], "nodes/edge_glow.py", "{created}");
    assert_eq!(
        created["node_type"], "nodes.edge_glow:EdgeGlow",
        "{created}"
    );
    assert_eq!(
        served.history_subjects_newest_first()[0],
        "write_project_file nodes/edge_glow.py"
    );
    let node_file = served.project_directory().join("nodes/edge_glow.py");
    let content = std::fs::read_to_string(&node_file).unwrap();
    assert!(content.contains("@node.meta(description="), "{content}");
    assert!(
        content.contains("@node(execution=\"reactive\")\ndef EdgeGlow[Frame: Texture](\n"),
        "{content}"
    );

    let refused_over_a_file = the_error_text_of(
        &served
            .tool_call("create_node_file", json!({ "path": "nodes/edge_glow.py" }))
            .await,
    );
    assert!(
        refused_over_a_file.starts_with("create_node_file failed: ")
            && refused_over_a_file.contains("already holds `nodes/edge_glow.py`"),
        "{refused_over_a_file}"
    );
    assert_eq!(std::fs::read_to_string(&node_file).unwrap(), content);
    let refused_as_no_module = the_error_text_of(
        &served
            .tool_call("create_node_file", json!({ "path": "nodes/edge-glow.py" }))
            .await,
    );
    assert!(
        refused_as_no_module.starts_with("create_node_file failed: "),
        "{refused_as_no_module}"
    );
    assert!(!exists_under(
        &served.project_directory(),
        "nodes/edge-glow.py"
    ));

    served.answered("undo", json!({})).await;

    assert!(!node_file.exists());
}

#[tokio::test]
async fn a_node_file_created_as_a_picture_effect_declares_a_shader_node() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;

    let created = served
        .answered(
            "create_node_file",
            json!({ "path": "nodes/edge_glow.py", "starting_point": "picture_effect" }),
        )
        .await;

    assert_eq!(
        created["node_type"], "nodes.edge_glow:EdgeGlow",
        "{created}"
    );
    let content =
        std::fs::read_to_string(served.project_directory().join("nodes/edge_glow.py")).unwrap();
    assert!(
        content.contains("@node.shader(")
            && content.contains("float4 EdgeGlow(ImageInput image, float amount)"),
        "{content}"
    );
}

#[tokio::test]
async fn list_assets_names_each_unrecorded_import_folder_and_the_runtime_the_project_was_updated_with()
 {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let imports = served.project_directory().join("imports");
    create_directory_and_its_missing_parents_at_the_process_umask(imports.join("left-behind"))
        .unwrap();
    let project_runtime_directory = served.project_directory().join(".tatolab");
    create_directory_and_its_missing_parents_at_the_process_umask(&project_runtime_directory)
        .unwrap();
    std::fs::write(
        project_runtime_directory.join("runtime-version-last-updated-with"),
        "0.1.2\n",
    )
    .unwrap();

    let listed = served.answered("list_assets", json!({})).await;

    assert_eq!(
        listed["project_unrecorded_import_folders"],
        json!(["left-behind"])
    );
    assert_eq!(listed["project_runtime_version_last_updated_with"], "0.1.2");
}

/// A from-scratch open copies each recorded import again from its source before the open is
/// queued and leaves one edited since its copy as it is, and a from-scratch reload of a
/// project that is not open, which is refused, copies nothing.
#[tokio::test]
async fn a_from_scratch_load_copies_each_recorded_import_again_unless_refused_and_leaves_an_edited_one()
 {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let source = served.project_parent_directory.path().join("robot-arm");
    ProjectRepository::create(
        &source,
        "robot-arm",
        &ProjectTransactionAuthor::the_runtime(),
    )
    .unwrap();
    served
        .answered("add_dependency", json!({ "source": source }))
        .await;
    let import_folder = served.project_directory().join("imports/robot-arm");
    assert!(import_folder.is_dir());
    create_directory_and_its_missing_parents_at_the_process_umask(source.join("nodes")).unwrap();
    std::fs::write(source.join("nodes/tint.py"), "class Tint: pass\n").unwrap();

    served
        .tool_call("open_project", json!({ "from_scratch": true }))
        .await;

    assert_eq!(
        std::fs::read_to_string(import_folder.join("nodes/tint.py")).unwrap(),
        "class Tint: pass\n"
    );
    assert_eq!(
        served.history_subjects_newest_first().len(),
        3,
        "the copy is one more transaction: {:?}",
        served.history_subjects_newest_first()
    );

    std::fs::write(source.join("nodes/tint.py"), "class Tint: ...\n").unwrap();
    served
        .tool_call("reload_project", json!({ "from_scratch": true }))
        .await;

    assert_eq!(
        std::fs::read_to_string(import_folder.join("nodes/tint.py")).unwrap(),
        "class Tint: pass\n",
        "a reload refused for a project that is not open copies nothing"
    );

    served
        .tool_call("open_project", json!({ "from_scratch": true }))
        .await;

    assert_eq!(
        std::fs::read_to_string(import_folder.join("nodes/tint.py")).unwrap(),
        "class Tint: ...\n"
    );

    std::fs::write(
        import_folder.join("nodes/tint.py"),
        "edited in the import\n",
    )
    .unwrap();
    std::fs::write(source.join("nodes/tint.py"), "class Tint: pass\n").unwrap();
    served
        .tool_call("open_project", json!({ "from_scratch": true }))
        .await;

    assert_eq!(
        std::fs::read_to_string(import_folder.join("nodes/tint.py")).unwrap(),
        "edited in the import\n"
    );
}

#[tokio::test]
async fn a_project_is_renamed_described_and_covered_and_list_assets_serves_each() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let listed_before = served.answered("list_assets", json!({})).await;
    assert_eq!(listed_before["project_description"], Value::Null);
    assert_eq!(listed_before["project_cover"], Value::Null);
    let created_at = listed_before["project_last_edited_at"].as_i64().unwrap();
    assert_eq!(
        listed_before["project_runtime_version_last_updated_with"],
        env!("CARGO_PKG_VERSION"),
        "a project this runtime created was last updated with it"
    );
    assert_eq!(
        listed_before["project_unrecorded_import_folders"],
        json!([])
    );

    let renamed = served
        .answered("rename_project", json!({ "name": "Arm control" }))
        .await;
    assert_eq!(renamed["project_name"], "Arm control");
    assert_eq!(renamed["project"], listed_before["project"]);
    let described = served
        .answered(
            "set_project_description",
            json!({ "description": "Two arms and a camera" }),
        )
        .await;
    assert_eq!(described["project_description"], "Two arms and a camera");
    let image = served.a_file_outside_the_project("cover.png", b"png");
    let imported = served
        .answered(
            "import_asset",
            json!({ "source": image, "asset_path": "assets/cover.png" }),
        )
        .await;
    let cover = imported["asset"]["asset"].as_str().unwrap().to_owned();
    let covered = served
        .answered("set_project_cover", json!({ "cover": cover }))
        .await;
    assert_eq!(covered["project_cover"], cover.as_str());

    let listed = served.answered("list_assets", json!({})).await;
    assert_eq!(listed["project_name"], "Arm control");
    assert_eq!(listed["project_description"], "Two arms and a camera");
    assert_eq!(listed["project_cover"], cover.as_str());
    assert!(listed["project_last_edited_at"].as_i64().unwrap() >= created_at);
    let subjects = served.history_subjects_newest_first();
    assert_eq!(
        &subjects[..4],
        [
            "set_project_cover",
            "import_asset assets/cover.png",
            "set_project_description",
            "rename_project Arm control"
        ],
        "{subjects:?}"
    );

    let blank = served
        .tool_call("rename_project", json!({ "name": " " }))
        .await;
    assert!(the_error_text_of(&blank).contains("cannot be blank"));
    let deleted_cover = served
        .tool_call("delete_asset", json!({ "asset": cover }))
        .await;
    assert!(the_error_text_of(&deleted_cover).contains("the project's cover"));
}

#[tokio::test]
async fn a_project_is_duplicated_with_its_history_under_a_new_uuid() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let original = served.answered("list_assets", json!({})).await;
    let into = served
        .project_parent_directory
        .path()
        .join("arm-control-copy");

    let duplicated = served
        .answered("duplicate_project", json!({ "into": into }))
        .await;

    assert_ne!(duplicated["project"], original["project"]);
    assert_eq!(duplicated["project_name"], "arm-control copy");
    assert_eq!(duplicated["commit"].as_str().unwrap().len(), 40);
    assert!(into.join(PROJECT_HISTORY_DIRECTORY).is_dir());
    let again = served
        .tool_call("duplicate_project", json!({ "into": into }))
        .await;
    assert!(the_error_text_of(&again).contains("already exists"));
}

#[tokio::test]
async fn a_delete_project_is_queued_on_the_runtime_that_runs_the_project_actions() {
    let served = AssetToolsServedOverAProject::over_a_new_project().await;
    let refused = served.tool_call("delete_project", json!({})).await;
    assert!(the_error_text_of(&refused).contains("delete_project"));
    assert!(served.project_directory().exists());
}
