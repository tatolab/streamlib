// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};

use serde_json::Map;
use streamlib_project_repository::{
    PROJECT_HISTORY_DIRECTORY, ProjectAssetAction, ProjectAssetImportSource, ProjectAssetOperation,
    ProjectOperation, ProjectRepository, ProjectRepositoryRefusal, ProjectSettingsAction,
    ProjectTransactionAuthor, ProjectTransactionAuthorKind, ProjectTransactionLineage,
    StreamGraphOperation, StreamGraphOperationOnAStream, TatolabProjectFile,
    every_view_a_project_and_its_imports_bring, the_view_type_of,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use uuid::Uuid;

struct ProjectInATemporaryRoot {
    root: tempfile::TempDir,
    project_directory: PathBuf,
}

impl ProjectInATemporaryRoot {
    fn created() -> (Self, ProjectRepository) {
        let root = tempfile::tempdir().unwrap();
        let project_directory = root.path().join("robot-cell");
        let repository =
            ProjectRepository::create(&project_directory, "Robot cell", &person()).unwrap();
        (
            Self {
                root,
                project_directory,
            },
            repository,
        )
    }

    fn beside_the_project(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
}

fn person() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Person,
        name: "Jonathan".to_owned(),
    }
}

fn apply_settings(
    repository: &mut ProjectRepository,
    settings_action: ProjectSettingsAction,
) -> Result<(), ProjectRepositoryRefusal> {
    repository
        .apply_project_settings_action(&person(), None, settings_action)
        .map(|_| ())
}

fn undo(repository: &mut ProjectRepository) {
    let reversal = repository.undo_by(&person()).unwrap();
    repository
        .apply_project_operations(
            &person(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();
}

fn project_file_on_disk(project_directory: &Path) -> TatolabProjectFile {
    TatolabProjectFile::read_from_project_directory(project_directory).unwrap()
}

fn import_an_image(repository: &mut ProjectRepository, source_directory: &Path) -> Uuid {
    let source = source_directory.join("cover.png");
    std::fs::write(&source, b"\x89PNG not really").unwrap();
    let applied = repository
        .apply_asset_changes(
            &person(),
            None,
            vec![ProjectAssetAction::ImportAsset {
                source: ProjectAssetImportSource::FileOnThisMachine(source),
                asset_path: Some("assets/cover.png".to_owned()),
                file_name: None,
                kind: None,
                import_settings: Map::new(),
            }],
        )
        .unwrap()
        .into_applied_transaction();
    match &applied.transaction.operations[0] {
        ProjectOperation::Asset(ProjectAssetOperation::ImportAsset { asset }) => asset.asset,
        other => panic!("expected an import, got {other:?}"),
    }
}

#[test]
fn a_rename_writes_the_project_file_keeps_its_uuid_and_undoes() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    let uuid = repository.project_file().project;
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectName {
            name: "Weld line".to_owned(),
        },
    )
    .unwrap();
    let on_disk = project_file_on_disk(&project.project_directory);
    assert_eq!(on_disk.name, "Weld line");
    assert_eq!(on_disk.project, uuid);
    assert!(
        repository.history().commits_newest_first().unwrap()[0]
            .message
            .starts_with("rename_project Weld line")
    );

    undo(&mut repository);
    assert_eq!(
        project_file_on_disk(&project.project_directory).name,
        "Robot cell"
    );
    assert_eq!(repository.project_file().name, "Robot cell");
}

#[test]
fn a_blank_name_is_refused_with_nothing_committed() {
    let (_project, mut repository) = ProjectInATemporaryRoot::created();
    let commits_before = repository.history().commits_newest_first().unwrap().len();
    let refusal = apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectName {
            name: "  ".to_owned(),
        },
    )
    .unwrap_err();
    assert!(matches!(
        refusal,
        ProjectRepositoryRefusal::BlankProjectName
    ));
    assert_eq!(
        repository.history().commits_newest_first().unwrap().len(),
        commits_before
    );
}

#[test]
fn a_description_and_a_cover_are_set_cleared_and_undone_independently() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    let cover = import_an_image(&mut repository, project.root.path());
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectDescription {
            description: Some("Two arms and a camera".to_owned()),
        },
    )
    .unwrap();
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectCover { cover: Some(cover) },
    )
    .unwrap();
    let on_disk = project_file_on_disk(&project.project_directory);
    assert_eq!(
        on_disk.description.as_deref(),
        Some("Two arms and a camera")
    );
    assert_eq!(on_disk.cover, Some(cover));

    undo(&mut repository);
    let on_disk = project_file_on_disk(&project.project_directory);
    assert_eq!(on_disk.cover, None);
    assert_eq!(
        on_disk.description.as_deref(),
        Some("Two arms and a camera")
    );
}

#[test]
fn a_cover_must_be_a_media_asset_the_project_holds_and_cannot_be_deleted_while_it_is_one() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    let no_such_asset = Uuid::new_v4();
    assert!(matches!(
        apply_settings(
            &mut repository,
            ProjectSettingsAction::SetProjectCover {
                cover: Some(no_such_asset),
            },
        ),
        Err(ProjectRepositoryRefusal::NoSuchAsset(refused)) if refused == no_such_asset
    ));

    let cover = import_an_image(&mut repository, project.root.path());
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectCover { cover: Some(cover) },
    )
    .unwrap();
    let refusal = repository
        .apply_asset_changes(
            &person(),
            None,
            vec![ProjectAssetAction::DeleteAsset { asset: cover }],
        )
        .unwrap_err();
    assert!(
        matches!(refusal, ProjectRepositoryRefusal::AssetIsTheProjectCover(refused) if refused == cover),
        "{refusal}"
    );
}

#[test]
fn last_edited_is_the_newest_commit_of_history() {
    let (_project, mut repository) = ProjectInATemporaryRoot::created();
    let created_at = repository.last_edited_at_unix_seconds().unwrap().unwrap();
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectDescription {
            description: Some("a cell".to_owned()),
        },
    )
    .unwrap();
    let edited_at = repository.last_edited_at_unix_seconds().unwrap().unwrap();
    assert!(edited_at >= created_at);
    assert_eq!(
        Some(edited_at),
        repository
            .history()
            .commits_newest_first()
            .unwrap()
            .first()
            .map(|commit| commit.committed_at_unix_seconds)
    );
}

#[test]
fn a_duplicate_carries_the_files_and_history_under_a_new_uuid_and_leaves_the_runtime_folder() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    import_an_image(&mut repository, project.root.path());
    create_directory_and_its_missing_parents_at_the_process_umask(
        project.project_directory.join(".venv"),
    )
    .unwrap();
    std::fs::write(
        project.project_directory.join(".venv/pyvenv.cfg"),
        b"home = /x",
    )
    .unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(
        project.project_directory.join(".tatolab/logs"),
    )
    .unwrap();
    std::fs::write(
        project
            .project_directory
            .join(".tatolab/logs/project.jsonl"),
        b"{}\n",
    )
    .unwrap();
    let commits_of_the_original = repository.history().commits_newest_first().unwrap().len();

    let into = project.beside_the_project("robot-cell-copy");
    let duplicate = repository.duplicate_into(&into, &person()).unwrap();

    let duplicate_file = project_file_on_disk(&into);
    assert_ne!(duplicate_file.project, repository.project_file().project);
    assert_eq!(duplicate_file.name, "Robot cell copy");
    assert!(into.join("assets/cover.png").is_file());
    assert!(into.join("assets/cover.png.asset.json").is_file());
    assert!(into.join(PROJECT_HISTORY_DIRECTORY).is_dir());
    assert!(!into.join(".venv").exists());
    assert!(!into.join(".tatolab/logs").exists());

    let duplicate_commits = duplicate.history().commits_newest_first().unwrap();
    assert_eq!(duplicate_commits.len(), commits_of_the_original + 1);
    assert_eq!(
        duplicate_commits[0].message,
        format!(
            "duplicate_project Robot cell copy from {}",
            repository.project_file().project
        )
    );
    assert_eq!(duplicate.assets().unwrap(), repository.assets().unwrap());
    assert_eq!(
        repository.history().commits_newest_first().unwrap().len(),
        commits_of_the_original
    );
}

/// Give the project at `project_directory` a view `stage` and a stream `show` placing it by the
/// type `stage_placed_as`.
fn a_stage_view_and_a_stream_placing_it_as(project_directory: &Path, stage_placed_as: &str) {
    create_directory_and_its_missing_parents_at_the_process_umask(
        project_directory.join("views/stage"),
    )
    .unwrap();
    std::fs::write(
        project_directory.join("views/stage/tatolab_view.json"),
        br#"{"contract": "1.1", "title": "Stage", "entry": "index.html", "placement": "node"}"#,
    )
    .unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(
        project_directory.join("streams"),
    )
    .unwrap();
    std::fs::write(
        project_directory.join("streams/show.graph.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "asset": Uuid::new_v4(),
            "nodes": [{ "id": Uuid::new_v4(), "name": "stage", "type": stage_placed_as }],
            "links": [],
        }))
        .unwrap(),
    )
    .unwrap();
}

fn the_type_the_show_stream_places_its_stage_by(project_directory: &Path) -> String {
    let show: serde_json::Value = serde_json::from_slice(
        &std::fs::read(project_directory.join("streams/show.graph.json")).unwrap(),
    )
    .unwrap();
    show["nodes"][0]["type"].as_str().unwrap().to_owned()
}

#[test]
fn a_rename_keeps_each_view_type_and_a_duplicate_places_its_own_views_by_its_own_uuid() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    let stage = the_view_type_of(repository.project_file().project, "stage");
    a_stage_view_and_a_stream_placing_it_as(&project.project_directory, &stage);

    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectName {
            name: "Weld line".to_owned(),
        },
    )
    .unwrap();
    let view_types: Vec<String> =
        every_view_a_project_and_its_imports_bring(&project.project_directory)
            .unwrap()
            .into_iter()
            .map(|view| view.view_type)
            .collect();
    assert_eq!(
        view_types,
        std::slice::from_ref(&stage),
        "a rename leaves the view's type as it was"
    );

    let into = project.beside_the_project("weld-line-copy");
    let duplicate = repository.duplicate_into(&into, &person()).unwrap();

    assert_eq!(
        the_type_the_show_stream_places_its_stage_by(&into),
        the_view_type_of(duplicate.project_file().project, "stage")
    );
    assert_eq!(
        the_type_the_show_stream_places_its_stage_by(&project.project_directory),
        stage,
        "the original's stream is left as it was"
    );
}

/// A stream placing its project's view by `<project name>:<view folder>` or by
/// `<project uuid>:<view folder>` reads, for an edit, as placing it by the UUID the view is given
/// when the project opens, and the edit saves it so.
///
/// Mental-revert: reading the stream as it is on disk saves the folder the edit never touched.
#[test]
fn an_edit_of_a_stream_placing_a_view_by_its_folder_saves_it_placed_by_the_views_uuid() {
    for placed_by_its_projects_uuid in [false, true] {
        an_edit_of_a_stream_placing_its_stage_saves_it_placed_by_the_views_uuid(
            placed_by_its_projects_uuid,
        );
    }
}

fn an_edit_of_a_stream_placing_its_stage_saves_it_placed_by_the_views_uuid(
    placed_by_its_projects_uuid: bool,
) {
    let (project, repository) = ProjectInATemporaryRoot::created();
    let placed_as = if placed_by_its_projects_uuid {
        the_view_type_of(repository.project_file().project, "stage")
    } else {
        "Robot cell:stage".to_owned()
    };
    a_stage_view_and_a_stream_placing_it_as(&project.project_directory, &placed_as);
    let mut repository = ProjectRepository::open(&project.project_directory).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(
            project
                .project_directory
                .join("views/stage/tatolab_view.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let stage = manifest["view"]
        .as_str()
        .unwrap()
        .parse::<Uuid>()
        .unwrap()
        .to_string();
    assert_eq!(
        repository.history().commits_newest_first().unwrap()[0].message,
        "give_each_view_its_uuid Robot cell",
        "the UUID the view is given is committed on its own"
    );
    let show: serde_json::Value = serde_json::from_slice(
        &std::fs::read(project.project_directory.join("streams/show.graph.json")).unwrap(),
    )
    .unwrap();
    let stream: Uuid = show["asset"].as_str().unwrap().parse().unwrap();
    let node: Uuid = show["nodes"][0]["id"].as_str().unwrap().parse().unwrap();

    assert_eq!(
        repository
            .stream_graph_document(stream)
            .unwrap()
            .node(node)
            .unwrap()
            .node_type,
        stage
    );
    repository
        .apply_project_operations(
            &person(),
            None,
            Vec::new(),
            vec![ProjectOperation::StreamGraph(
                StreamGraphOperationOnAStream {
                    stream,
                    graph_operation: StreamGraphOperation::RenameNode {
                        node,
                        from: "stage".to_owned(),
                        to: "main stage".to_owned(),
                    },
                },
            )],
            ProjectTransactionLineage::NewEdit,
        )
        .unwrap();

    assert_eq!(
        the_type_the_show_stream_places_its_stage_by(&project.project_directory),
        stage
    );
}

#[test]
fn an_edit_of_the_duplicate_leaves_the_original_as_it_was() {
    let (project, repository) = ProjectInATemporaryRoot::created();
    let into = project.beside_the_project("robot-cell-copy");
    let mut duplicate = repository.duplicate_into(&into, &person()).unwrap();
    apply_settings(
        &mut duplicate,
        ProjectSettingsAction::SetProjectName {
            name: "Weld line".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(project_file_on_disk(&into).name, "Weld line");
    assert_eq!(
        project_file_on_disk(&project.project_directory).name,
        "Robot cell"
    );
}

#[test]
fn a_duplicate_into_an_existing_path_or_inside_the_project_is_refused_leaving_nothing() {
    let (project, repository) = ProjectInATemporaryRoot::created();
    let existing = project.beside_the_project("taken");
    create_directory_and_its_missing_parents_at_the_process_umask(&existing).unwrap();
    assert!(matches!(
        repository.duplicate_into(&existing, &person()),
        Err(ProjectRepositoryRefusal::DuplicateIntoAnExistingPath { .. })
    ));
    assert_eq!(std::fs::read_dir(&existing).unwrap().count(), 0);

    let inside = project.project_directory.join("nested/copy");
    assert!(matches!(
        repository.duplicate_into(&inside, &person()),
        Err(ProjectRepositoryRefusal::DuplicateIntoTheProjectItself { .. })
    ));
    assert!(!project.project_directory.join("nested").exists());

    assert!(matches!(
        repository.duplicate_into(Path::new("relative/copy"), &person()),
        Err(ProjectRepositoryRefusal::ProjectDirectoryNotAbsolute(_))
    ));
}

#[test]
fn an_ocio_file_is_saved_with_the_project_undoes_and_one_missing_or_outside_it_is_refused() {
    let (project, mut repository) = ProjectInATemporaryRoot::created();
    let missing = apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectOcio {
            ocio: Some("colour/config.ocio".to_owned()),
        },
    )
    .unwrap_err();
    assert!(matches!(
        missing,
        ProjectRepositoryRefusal::NoOcioFileInTheProject { .. }
    ));
    create_directory_and_its_missing_parents_at_the_process_umask(
        project.project_directory.join("colour"),
    )
    .unwrap();
    std::fs::write(
        project.project_directory.join("colour/config.ocio"),
        "ocio_profile_version: 2\n",
    )
    .unwrap();
    apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectOcio {
            ocio: Some("colour/config.ocio".to_owned()),
        },
    )
    .unwrap();
    assert_eq!(
        project_file_on_disk(&project.project_directory)
            .ocio
            .as_deref(),
        Some("colour/config.ocio")
    );
    assert!(
        repository.history().commits_newest_first().unwrap()[0]
            .message
            .starts_with("set_project_ocio")
    );

    let commits_before = repository.history().commits_newest_first().unwrap().len();
    let refusal = apply_settings(
        &mut repository,
        ProjectSettingsAction::SetProjectOcio {
            ocio: Some("../elsewhere.ocio".to_owned()),
        },
    )
    .unwrap_err();
    assert!(matches!(
        refusal,
        ProjectRepositoryRefusal::OcioIsNotAnOcioName { .. }
    ));
    assert_eq!(
        repository.history().commits_newest_first().unwrap().len(),
        commits_before
    );

    undo(&mut repository);
    assert_eq!(project_file_on_disk(&project.project_directory).ocio, None);
}
