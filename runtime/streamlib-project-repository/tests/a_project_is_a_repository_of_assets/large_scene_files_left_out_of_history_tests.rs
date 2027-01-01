// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A scene folder copied into a project by hand: history holds its small files and none of its
//! large textures, geometry and media, and every file written through the project is undone and
//! redone whatever its size.

use super::*;

const LARGE_FILE_BYTE_LEN: usize = 64 * 1024;

fn large_file_of(byte: u8) -> Vec<u8> {
    vec![byte; LARGE_FILE_BYTE_LEN]
}

fn copy_by_hand(project_directory: &Path, path: &str, bytes: &[u8]) {
    let on_disk = project_directory.join(path);
    create_directory_and_its_missing_parents_at_the_process_umask(on_disk.parent().unwrap())
        .unwrap();
    std::fs::write(on_disk, bytes).unwrap();
}

fn make_an_edit(repository: &mut ProjectRepository, fixture: &ProjectBesideItsImportSources) {
    let name = format!("{}.fmu", Uuid::new_v4());
    let source = fixture.import_source(&name, b"PK fmu");
    repository
        .apply_asset_changes(
            &agent(),
            None,
            vec![import_from(&source, &format!("data/{name}"))],
        )
        .unwrap()
        .into_applied_transaction();
}

fn paths_at_head(repository: &ProjectRepository) -> Vec<String> {
    repository
        .history()
        .files_at_head()
        .unwrap()
        .into_keys()
        .filter(|path| !path.starts_with("data/") && path != PROJECT_FILE_NAME)
        .collect()
}

fn undo(repository: &mut ProjectRepository) {
    let reversal = repository.undo_by(&agent()).unwrap();
    repository
        .apply_project_operations(
            &agent(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();
}

fn redo(repository: &mut ProjectRepository) {
    let reversal = repository.redo_by(&agent()).unwrap();
    repository
        .apply_project_operations(
            &agent(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();
}

#[test]
fn a_scene_folder_copied_in_leaves_its_large_files_out_of_history_and_its_small_ones_in() {
    let fixture = ProjectBesideItsImportSources::new();
    let project = &fixture.project_directory;
    let mut repository = ProjectRepository::create(project, "robot-cell", &agent()).unwrap();
    for large in [
        "scenes/lab/geometry/bench.usdc",
        "scenes/lab/geometry/bench.bin",
        "scenes/lab/textures/bench.EXR",
        "scenes/lab/textures/bench.dds",
        "scenes/lab/textures/bench.ktx2",
        "scenes/lab/textures/bench.tx",
        "scenes/lab/smoke.vdb",
        "scenes/lab/room.wav",
    ] {
        copy_by_hand(project, large, &large_file_of(1));
    }
    let just_small_enough = vec![1; LARGE_FILE_BYTE_LEN - 1];
    copy_by_hand(project, "scenes/lab/lab.usda", &just_small_enough);
    copy_by_hand(project, "scenes/lab/notes.txt", &large_file_of(2));

    make_an_edit(&mut repository, &fixture);

    assert_eq!(
        paths_at_head(&repository),
        ["scenes/lab/lab.usda", "scenes/lab/notes.txt"]
    );
}

#[test]
fn a_large_texture_written_over_through_the_project_is_undone_and_redone() {
    let fixture = ProjectBesideItsImportSources::new();
    let project = &fixture.project_directory;
    let mut repository = ProjectRepository::create(project, "robot-cell", &agent()).unwrap();
    let texture = "scenes/lab/bench.png";
    copy_by_hand(project, texture, &large_file_of(1));
    copy_by_hand(project, "scenes/lab/wall.png", &large_file_of(9));
    make_an_edit(&mut repository, &fixture);

    repository
        .write_project_file(&agent(), None, texture, &large_file_of(2), None)
        .unwrap();
    let on_disk = || std::fs::read(project.join(texture)).unwrap();
    assert_eq!(on_disk(), large_file_of(2));
    undo(&mut repository);
    assert_eq!(on_disk(), large_file_of(1));
    redo(&mut repository);
    assert_eq!(on_disk(), large_file_of(2));
    undo(&mut repository);
    assert_eq!(on_disk(), large_file_of(1));

    assert_eq!(
        paths_at_head(&repository),
        [texture],
        "the texture written is recorded, the one beside it is not"
    );
}

#[test]
fn a_new_large_scene_written_through_the_project_is_taken_out_by_undo_and_back_by_redo() {
    let fixture = ProjectBesideItsImportSources::new();
    let project = &fixture.project_directory;
    let mut repository = ProjectRepository::create(project, "robot-cell", &agent()).unwrap();
    let scene = "scenes/lab.usda";

    repository
        .write_project_file(&agent(), None, scene, &large_file_of(3), None)
        .unwrap();
    undo(&mut repository);
    assert!(!project.join(scene).exists());
    redo(&mut repository);
    assert_eq!(
        std::fs::read(project.join(scene)).unwrap(),
        large_file_of(3)
    );
}

#[test]
fn a_large_texture_history_already_holds_stays_in_it_after_a_later_edit() {
    let fixture = ProjectBesideItsImportSources::new();
    let project = &fixture.project_directory;
    let mut repository = ProjectRepository::create(project, "robot-cell", &agent()).unwrap();
    let texture = "scenes/lab/bench.png";
    copy_by_hand(project, texture, &large_file_of(1));
    let mut files_at_head = repository.history().files_at_head().unwrap();
    files_at_head.insert(texture.to_owned(), large_file_of(1));
    repository
        .history()
        .commit_tracked_files(&files_at_head, &agent(), "recorded by an earlier runtime")
        .unwrap();

    make_an_edit(&mut repository, &fixture);

    assert_eq!(paths_at_head(&repository), [texture]);
}

#[test]
fn a_redo_is_undone_after_the_scene_folder_was_moved_away_and_back_by_hand() {
    let fixture = ProjectBesideItsImportSources::new();
    let project = &fixture.project_directory;
    let mut repository = ProjectRepository::create(project, "robot-cell", &agent()).unwrap();
    let texture = "scenes/lab/bench.png";
    copy_by_hand(project, texture, &large_file_of(1));
    repository
        .write_project_file(&agent(), None, texture, &large_file_of(2), None)
        .unwrap();
    undo(&mut repository);
    let another = ProjectTransactionAuthor {
        name: "another agent".to_owned(),
        ..agent()
    };
    let moved_away = project.parent().unwrap().join("scenes-moved-away");
    std::fs::rename(project.join("scenes"), &moved_away).unwrap();
    repository
        .write_project_file(&another, None, "notes.txt", b"away", None)
        .unwrap();
    std::fs::rename(&moved_away, project.join("scenes")).unwrap();
    repository
        .write_project_file(&another, None, "notes.txt", b"back", None)
        .unwrap();

    redo(&mut repository);
    undo(&mut repository);

    assert_eq!(
        std::fs::read(project.join(texture)).unwrap(),
        large_file_of(1)
    );
}
