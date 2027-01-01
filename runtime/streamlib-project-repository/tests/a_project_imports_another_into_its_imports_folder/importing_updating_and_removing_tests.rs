// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A module copied into a project's imports folder from a folder, a zip or a
//! GitHub archive, what the copy carries and leaves out, the sources refused,
//! and an import updated, removed, undone and redone.

use super::*;
use streamlib_project_repository::ModuleArchiveImport;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

#[test]
fn a_module_is_copied_whole_into_its_imports_folder_and_recorded_with_its_version() {
    let mut imports = CellImportingArm::new();
    create_directory_and_its_missing_parents_at_the_process_umask(
        imports.arm.directory().join("__pycache__"),
    )
    .unwrap();
    std::fs::write(imports.arm.directory().join("__pycache__/x.pyc"), b"cache").unwrap();

    imports.import_the_arm();

    let import_folder = imports.cell.directory().join("imports/robot-arm");
    assert!(import_folder.join("tatolab-project.json").is_file());
    assert!(import_folder.join("comps/main.comp.json").is_file());
    assert_eq!(
        std::fs::read(import_folder.join("grade.cube")).unwrap(),
        b"LUT 1"
    );
    assert!(!import_folder.join(".tatolab").exists());
    assert!(!import_folder.join("__pycache__").exists());
    let import = imports
        .cell
        .repository
        .import(imports.arm.project())
        .unwrap();
    assert_eq!(import.folder, "robot-arm");
    assert_eq!(import.source, imports.arm.directory().display().to_string());
    assert!(import.copied_files.contains_key("grade.cube.asset.json"));
    assert_eq!(import.version.len(), 64);
    assert!(
        imports
            .cell
            .repository
            .assets()
            .unwrap()
            .iter()
            .all(|asset| !asset.path.as_str().starts_with("imports/")),
        "an import's assets are never the cell's own"
    );
    let recorded = imports.cell.repository.history().files_at_head().unwrap();
    assert!(recorded.contains_key("imports/robot-arm/comps/main.comp.json"));
    assert!(recorded.contains_key("imports/robot-arm/grade.cube.asset.json"));
    assert!(
        !recorded.contains_key("imports/robot-arm/grade.cube"),
        "history records an asset's file by its sidecar alone"
    );
}

#[test]
fn a_zip_and_a_github_archive_of_a_module_are_imported_like_its_folder() {
    for top_folder in [None, Some("robot-arm-main")] {
        let mut imports = CellImportingArm::new();
        let archive = imports.root.path().join("robot-arm.zip");
        zip_the_folder(&imports.arm.directory(), &archive, top_folder);

        imports
            .cell
            .repository
            .add_dependency(&a_person(), None, &archive.display().to_string(), None)
            .unwrap()
            .into_applied_transaction();

        let import_folder = imports.cell.directory().join("imports/robot-arm");
        assert!(
            import_folder.join("comps/main.comp.json").is_file(),
            "{top_folder:?}"
        );
        assert!(!import_folder.join(".tatolab").exists(), "{top_folder:?}");
    }
}

#[test]
fn a_module_archive_named_by_its_url_is_fetched_copied_and_recorded_by_that_url() {
    const ARCHIVE_URL: &str = "https://get.tatolab.com/modules/robot-arm-1.0.0.zip";
    let mut imports = CellImportingArm::new();
    let archive = imports.root.path().join("fetched/robot-arm-1.0.0.zip");
    create_directory_and_its_missing_parents_at_the_process_umask(archive.parent().unwrap())
        .unwrap();
    zip_the_folder(&imports.arm.directory(), &archive, None);
    let urls_fetched = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let urls_fetched_by_the_runtime = Arc::clone(&urls_fetched);
    imports
        .cell
        .repository
        .fetch_module_archives_with(Arc::new(move |url: &str| {
            urls_fetched_by_the_runtime
                .lock()
                .unwrap()
                .push(url.to_owned());
            Ok(archive.clone())
        }));

    imports
        .cell
        .repository
        .add_dependency(&a_person(), None, ARCHIVE_URL, None)
        .unwrap()
        .into_applied_transaction();

    assert!(
        imports
            .cell
            .directory()
            .join("imports/robot-arm/comps/main.comp.json")
            .is_file()
    );
    let import = imports
        .cell
        .repository
        .import(imports.arm.project())
        .unwrap();
    assert_eq!(import.source, ARCHIVE_URL);

    imports
        .cell
        .repository
        .update_dependency(&a_person(), None, imports.arm.project(), None, false)
        .unwrap();
    assert_eq!(
        *urls_fetched.lock().unwrap(),
        [ARCHIVE_URL, ARCHIVE_URL],
        "an update copies the import again from the URL it records"
    );
}

/// A fetcher serving each archive URL from the `.zip` of a module folder, zipped as it is when
/// handed in.
fn a_fetcher_serving(
    root: &Path,
    archives: &[(&str, std::path::PathBuf)],
) -> streamlib_project_repository::ModuleArchivesTheRuntimeFetches {
    let mut zip_of_each_url = std::collections::BTreeMap::new();
    for (url, module_directory) in archives {
        let archive = root.join("fetched").join(url.rsplit('/').next().unwrap());
        create_directory_and_its_missing_parents_at_the_process_umask(archive.parent().unwrap())
            .unwrap();
        zip_the_folder(module_directory, &archive, None);
        zip_of_each_url.insert((*url).to_owned(), archive);
    }
    Arc::new(move |url: &str| {
        zip_of_each_url
            .get(url)
            .cloned()
            .ok_or_else(|| "the server answered 404 Not Found".to_owned())
    })
}

#[test]
fn module_archives_are_added_and_moved_as_one_transaction_an_undo_reverses() {
    const ARM_1_0: &str = "https://get.tatolab.com/modules/robot-arm-1.0.0.zip";
    const ARM_1_1: &str = "https://get.tatolab.com/modules/robot-arm-1.1.0.zip";
    const GRIPPER_1_0: &str = "https://get.tatolab.com/modules/gripper-1.0.0.zip";
    let mut imports = CellImportingArm::new();
    let gripper = ProjectWithOneComp::created_in(imports.root.path(), "gripper");
    let arm_1_0 = a_fetcher_serving(imports.root.path(), &[(ARM_1_0, imports.arm.directory())]);
    imports.cell.repository.fetch_module_archives_with(arm_1_0);
    imports
        .cell
        .repository
        .add_dependency(&a_person(), None, ARM_1_0, None)
        .unwrap();
    imports.arm.add_a_node("tint", "nodes.arm:Tint", json!({}));
    imports
        .cell
        .repository
        .fetch_module_archives_with(a_fetcher_serving(
            imports.root.path(),
            &[
                (ARM_1_1, imports.arm.directory()),
                (GRIPPER_1_0, gripper.directory()),
            ],
        ));

    imports
        .cell
        .repository
        .import_module_archives(
            &ProjectTransactionAuthor::the_runtime(),
            None,
            &[
                ModuleArchiveImport::Moved {
                    project: imports.arm.project(),
                    source: ARM_1_1.to_owned(),
                },
                ModuleArchiveImport::Added {
                    source: GRIPPER_1_0.to_owned(),
                },
            ],
        )
        .unwrap()
        .into_applied_transaction();

    let repository = &imports.cell.repository;
    assert_eq!(
        repository.import(imports.arm.project()).unwrap().source,
        ARM_1_1
    );
    assert_eq!(
        repository.import(gripper.project()).unwrap().folder,
        "gripper"
    );
    assert!(
        imports
            .cell
            .directory()
            .join("imports/gripper/comps/main.comp.json")
            .is_file()
    );

    let reversal = imports
        .cell
        .repository
        .undo_by(&ProjectTransactionAuthor::the_runtime())
        .unwrap();
    imports
        .cell
        .repository
        .apply_project_operations(
            &ProjectTransactionAuthor::the_runtime(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();

    let repository = &imports.cell.repository;
    assert_eq!(
        repository.import(imports.arm.project()).unwrap().source,
        ARM_1_0,
        "one undo puts the moved import back"
    );
    assert!(
        repository.import(gripper.project()).is_err(),
        "and takes the added one out"
    );
}

#[test]
fn module_archives_are_refused_whole_when_one_does_not_fetch() {
    const ARM_1_0: &str = "https://get.tatolab.com/modules/robot-arm-1.0.0.zip";
    const MISSING: &str = "https://get.tatolab.com/modules/gripper-9.0.0.zip";
    let mut imports = CellImportingArm::new();
    let fetcher = a_fetcher_serving(imports.root.path(), &[(ARM_1_0, imports.arm.directory())]);
    imports.cell.repository.fetch_module_archives_with(fetcher);

    let refusal = imports
        .cell
        .repository
        .import_module_archives(
            &ProjectTransactionAuthor::the_runtime(),
            None,
            &[
                ModuleArchiveImport::Added {
                    source: ARM_1_0.to_owned(),
                },
                ModuleArchiveImport::Added {
                    source: MISSING.to_owned(),
                },
            ],
        )
        .unwrap_err();

    assert_eq!(
        refusal.to_string(),
        format!(
            "the module archive {MISSING} could not be fetched: the server answered 404 Not Found"
        )
    );
    assert!(
        imports
            .cell
            .repository
            .project_file()
            .dependencies
            .is_empty()
    );
    assert!(!imports.cell.directory().join("imports/robot-arm").exists());
    let staged = std::fs::read_dir(imports.cell.directory().join(".tatolab/staged-imports"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(staged, 0, "nothing is left staged");
}

#[test]
fn a_module_archive_url_is_refused_when_it_cannot_be_fetched_or_nothing_fetches_one() {
    const ARCHIVE_URL: &str = "https://get.tatolab.com/modules/robot-arm-1.0.0.zip";
    let mut imports = CellImportingArm::new();

    let refusal = imports
        .cell
        .repository
        .add_dependency(&a_person(), None, ARCHIVE_URL, None)
        .unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!(
            "the module archive {ARCHIVE_URL} could not be fetched: this runtime fetches no module archive"
        )
    );

    imports
        .cell
        .repository
        .fetch_module_archives_with(Arc::new(|_: &str| Err("HTTP 404 Not Found".to_owned())));
    let refusal = imports
        .cell
        .repository
        .add_dependency(&a_person(), None, ARCHIVE_URL, None)
        .unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!("the module archive {ARCHIVE_URL} could not be fetched: HTTP 404 Not Found")
    );
    assert!(
        imports
            .cell
            .repository
            .project_file()
            .dependencies
            .is_empty()
    );
    assert!(!imports.cell.directory().join("imports/robot-arm").exists());
}

#[test]
fn a_source_holding_no_project_file_or_no_project_uuid_is_refused_by_what_is_missing() {
    let mut imports = CellImportingArm::new();
    let not_a_project = imports.root.path().join("loose-files");
    create_directory_and_its_missing_parents_at_the_process_umask(&not_a_project).unwrap();
    std::fs::write(not_a_project.join("readme.txt"), b"hello").unwrap();

    let refusal = imports
        .cell
        .repository
        .add_dependency(
            &a_person(),
            None,
            &not_a_project.display().to_string(),
            None,
        )
        .unwrap_err();
    assert!(
        refusal.to_string().contains("tatolab-project.json"),
        "{refusal}"
    );

    std::fs::write(
        not_a_project.join("tatolab-project.json"),
        b"{\"name\": \"x\"}",
    )
    .unwrap();
    let refusal = imports
        .cell
        .repository
        .add_dependency(
            &a_person(),
            None,
            &not_a_project.display().to_string(),
            None,
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("project UUID"), "{refusal}");
    assert!(!imports.cell.directory().join("imports").exists());
    assert!(
        std::fs::read_dir(imports.cell.directory().join(".tatolab/staged-imports"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true),
        "a refused import leaves nothing staged"
    );
}

#[test]
fn a_project_is_refused_as_its_own_import_and_a_second_import_of_one_is_refused() {
    let mut imports = CellImportingArm::new();
    let cell_source = imports.cell.directory().display().to_string();
    assert!(matches!(
        imports
            .cell
            .repository
            .add_dependency(&a_person(), None, &cell_source, Some("me")),
        Err(ProjectRepositoryRefusal::ProjectImportsItself(_))
    ));
    imports.import_the_arm();
    let arm_source = imports.arm.directory().display().to_string();
    assert!(matches!(
        imports
            .cell
            .repository
            .add_dependency(&a_person(), None, &arm_source, Some("arm-again")),
        Err(ProjectRepositoryRefusal::ImportAlreadyHeld(_))
    ));
}

#[test]
fn an_import_is_removed_only_once_nothing_references_it_and_undo_puts_it_back() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let arm = imports.arm.project();
    imports.place_the_arms_comp_as_a_fragment();

    let refusal = imports
        .cell
        .repository
        .remove_dependency(&a_person(), None, arm)
        .unwrap_err();
    assert!(
        matches!(
            refusal,
            ProjectRepositoryRefusal::ImportStillReferenced { .. }
        ),
        "{refusal}"
    );

    imports.cell.undo();
    imports
        .cell
        .repository
        .remove_dependency(&a_person(), None, arm)
        .unwrap()
        .into_applied_transaction();
    let import_folder = imports.cell.directory().join("imports/robot-arm");
    assert!(!import_folder.exists());
    assert!(imports.cell.repository.import(arm).is_err());

    imports.cell.undo();
    assert!(import_folder.join("comps/main.comp.json").is_file());
    assert!(import_folder.join("grade.cube.asset.json").is_file());
    assert!(
        !import_folder.join("grade.cube").exists(),
        "an asset's file history never held reads as missing after an undo"
    );
    assert!(imports.cell.repository.import(arm).is_ok());
}

#[test]
fn undoing_an_imports_removal_puts_back_its_large_textures() {
    let mut imports = CellImportingArm::new();
    let texture = vec![7u8; 64 * 1024];
    std::fs::write(imports.arm.directory().join("steel.png"), &texture).unwrap();
    imports.import_the_arm();
    let arm = imports.arm.project();
    imports
        .cell
        .repository
        .remove_dependency(&a_person(), None, arm)
        .unwrap()
        .into_applied_transaction();
    let imported_texture = imports.cell.directory().join("imports/robot-arm/steel.png");
    assert!(!imported_texture.exists());

    imports.cell.undo();
    assert_eq!(std::fs::read(imported_texture).unwrap(), texture);
}

#[test]
fn undo_of_an_import_takes_its_folder_out_and_redo_puts_it_back_from_history() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let import_folder = imports.cell.directory().join("imports/robot-arm");

    imports.cell.undo();
    assert!(!import_folder.exists());
    assert!(
        imports
            .cell
            .repository
            .project_file()
            .dependencies
            .is_empty()
    );

    imports.cell.redo();
    assert!(import_folder.join("comps/main.comp.json").is_file());
    assert_eq!(imports.cell.repository.project_file().dependencies.len(), 1);
}

#[test]
fn an_update_over_edited_files_answers_them_and_overwrites_once_confirmed() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let arm = imports.arm.project();
    imports.arm.add_a_node("tint", "nodes.arm:Tint", json!({}));
    let edited_in_the_cell = imports
        .cell
        .directory()
        .join("imports/robot-arm/comps/main.comp.json");
    std::fs::write(&edited_in_the_cell, b"{\"asset\": \"edited\"}").unwrap();

    let refusal = imports
        .cell
        .repository
        .update_dependency(&a_person(), None, arm, None, false)
        .unwrap_err();
    match refusal {
        ProjectRepositoryRefusal::ImportEditedSinceItsCopy { edited_files, .. } => {
            assert_eq!(edited_files, vec!["comps/main.comp.json".to_owned()]);
        }
        refusal => panic!("{refusal}"),
    }

    let version_before = imports.cell.repository.import(arm).unwrap().version;
    imports
        .cell
        .repository
        .update_dependency(&a_person(), None, arm, None, true)
        .unwrap()
        .into_applied_transaction();
    let updated: Value =
        serde_json::from_slice(&std::fs::read(&edited_in_the_cell).unwrap()).unwrap();
    assert_eq!(updated["nodes"][1]["name"], "tint");
    assert_ne!(
        imports.cell.repository.import(arm).unwrap().version,
        version_before
    );
    assert!(
        imports
            .cell
            .repository
            .files_edited_in_the_import(&imports.cell.repository.import(arm).unwrap())
            .unwrap()
            .is_empty()
    );

    imports.cell.undo();
    assert_eq!(
        imports.cell.repository.import(arm).unwrap().version,
        version_before
    );
}

#[test]
fn a_listing_checked_for_newer_answers_the_version_the_source_holds_now() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let recorded = imports.cell.repository.import_listing(true);
    assert_eq!(
        recorded[0].version_on_the_source,
        Some(Ok(recorded[0].import.version.clone()))
    );

    imports.arm.add_a_node("tint", "nodes.arm:Tint", json!({}));
    let listed = imports.cell.repository.import_listing(true);
    assert!(
        matches!(&listed[0].version_on_the_source, Some(Ok(newer)) if *newer != listed[0].import.version)
    );
    assert_eq!(listed[0].edited_files, Ok(Vec::new()));
    assert_eq!(
        imports.cell.repository.import_listing(false)[0].version_on_the_source,
        None
    );
}

#[test]
fn finder_metadata_is_never_copied_nor_answered_as_an_edit() {
    let mut imports = CellImportingArm::new();
    std::fs::write(imports.arm.directory().join("comps/.DS_Store"), b"finder").unwrap();
    imports.import_the_arm();
    let arm = imports.arm.project();
    let import_folder = imports.cell.directory().join("imports/robot-arm");
    assert!(!import_folder.join("comps/.DS_Store").exists());

    std::fs::write(import_folder.join(".DS_Store"), b"finder").unwrap();
    let import = imports.cell.repository.import(arm).unwrap();
    assert!(
        imports
            .cell
            .repository
            .files_edited_in_the_import(&import)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_zipped_module_holding_pyvenv_cfg_at_its_root_is_still_copied() {
    let mut imports = CellImportingArm::new();
    std::fs::write(imports.arm.directory().join("pyvenv.cfg"), b"home = /usr").unwrap();
    let archive = imports.root.path().join("robot-arm.zip");
    zip_the_folder(&imports.arm.directory(), &archive, Some("robot-arm-main"));

    imports
        .cell
        .repository
        .add_dependency(&a_person(), None, &archive.display().to_string(), None)
        .unwrap()
        .into_applied_transaction();

    assert!(
        imports
            .cell
            .directory()
            .join("imports/robot-arm/comps/main.comp.json")
            .is_file()
    );
}

#[cfg(unix)]
#[test]
fn an_import_already_in_a_folder_windows_cannot_hold_is_updated_removed_and_put_back() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let cell = imports.cell.directory();
    std::fs::rename(cell.join("imports/robot-arm"), cell.join("imports/aux")).unwrap();
    let project_file = cell.join(streamlib_project_repository::PROJECT_FILE_NAME);
    let mut recorded: Value =
        serde_json::from_slice(&std::fs::read(&project_file).unwrap()).unwrap();
    recorded["dependencies"][0]["folder"] = json!("aux");
    std::fs::write(&project_file, recorded.to_string()).unwrap();
    imports.cell.repository = ProjectRepository::open(&cell).unwrap();
    let arm = imports.arm.project();
    let import_folder = imports.cell.directory().join("imports/aux");
    imports.arm.add_a_node("tint", "nodes.arm:Tint", json!({}));

    imports
        .cell
        .repository
        .update_dependency(&a_person(), None, arm, None, true)
        .unwrap()
        .into_applied_transaction();
    assert_eq!(imports.cell.repository.import(arm).unwrap().folder, "aux");

    imports
        .cell
        .repository
        .remove_dependency(&a_person(), None, arm)
        .unwrap()
        .into_applied_transaction();
    assert!(!import_folder.exists());

    imports.cell.undo();
    assert!(import_folder.join("comps/main.comp.json").is_file());
    assert_eq!(imports.cell.repository.import(arm).unwrap().folder, "aux");
}

#[test]
fn a_new_import_is_refused_a_folder_windows_cannot_hold_and_nothing_is_copied() {
    let mut imports = CellImportingArm::new();
    let source = imports.arm.directory().display().to_string();
    let refusal = imports
        .cell
        .repository
        .add_dependency(&a_person(), None, &source, Some("aux"))
        .unwrap_err();
    assert!(
        matches!(
            refusal,
            ProjectRepositoryRefusal::ImportFolderRefused { .. }
        ),
        "{refusal}"
    );
    assert!(
        imports
            .cell
            .repository
            .project_file()
            .dependencies
            .is_empty()
    );
    assert!(!imports.cell.directory().join("imports/aux").exists());
}

#[test]
fn a_module_named_as_windows_names_a_device_is_imported_beside_that_name() {
    let mut imports = CellImportingArm::new();
    // Windows 10 makes no folder named `Con`, so only the project is named so.
    let module =
        ProjectWithOneComp::created_at(&imports.root.path().join("modules/console"), "Con");
    imports
        .cell
        .repository
        .add_dependency(
            &a_person(),
            None,
            &module.directory().display().to_string(),
            None,
        )
        .unwrap()
        .into_applied_transaction();
    assert_eq!(
        imports
            .cell
            .repository
            .import(module.project())
            .unwrap()
            .folder,
        "con-module"
    );
}
