// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde_json::Map;
use streamlib_project_repository::{
    ProjectActionApplyOutcome, ProjectAssetAction, ProjectAssetImportSource, ProjectRepository,
    ProjectRepositoryRefusal, ProjectTransactionAuthor, ProjectTransactionAuthorKind,
    ProjectTransactionReversal, content_sha256_of,
};
#[cfg(unix)]
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

const A_PNG_HEADER_AND_HIGH_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff, 0xfe, 0x80, 0x00,
];

struct AProjectWithNodeCode {
    root: tempfile::TempDir,
    project_directory: PathBuf,
    repository: ProjectRepository,
}

impl AProjectWithNodeCode {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project_directory = root.path().join("studio");
        let repository =
            ProjectRepository::create(&project_directory, "studio", &a_person()).unwrap();
        Self {
            root,
            project_directory,
            repository,
        }
    }

    fn write(&mut self, path: &str, content: &[u8]) -> Result<(), ProjectRepositoryRefusal> {
        self.repository
            .write_project_file(&a_person(), None, path, content, None)
            .map(|outcome| assert!(matches!(outcome, ProjectActionApplyOutcome::AppliedNow(_))))
    }

    fn on_disk(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.project_directory.join(path)).ok()
    }

    fn undo(&mut self) {
        let reversal = self.repository.undo_by(&a_person()).unwrap();
        self.repository
            .apply_project_operations(
                &a_person(),
                None,
                Vec::new(),
                reversal.operations,
                reversal.lineage,
            )
            .unwrap();
    }

    fn redo(&mut self) {
        let reapplied = self.repository.redo_by(&a_person()).unwrap();
        self.repository
            .apply_project_operations(
                &a_person(),
                None,
                Vec::new(),
                reapplied.operations,
                reapplied.lineage,
            )
            .unwrap();
    }
}

fn a_person() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Person,
        name: "Jo".to_owned(),
        request: None,
    }
}

#[test]
fn a_written_file_is_listed_read_back_byte_for_byte_and_recorded_in_history() {
    let mut project = AProjectWithNodeCode::new();

    project
        .write("views/panel/logo.png", A_PNG_HEADER_AND_HIGH_BYTES)
        .unwrap();
    project
        .write("nodes/camera.py", b"class Camera: ...\n")
        .unwrap();

    assert_eq!(
        project
            .repository
            .read_project_file("views/panel/logo.png")
            .unwrap(),
        A_PNG_HEADER_AND_HIGH_BYTES
    );
    let listed: Vec<(String, u64)> = project
        .repository
        .list_project_files(Some("nodes"))
        .unwrap()
        .into_iter()
        .map(|listed| (listed.path, listed.byte_len))
        .collect();
    assert_eq!(listed, [("nodes/camera.py".to_owned(), 18)]);
    let files_at_head = project.repository.history().files_at_head().unwrap();
    assert_eq!(
        files_at_head.get("views/panel/logo.png").map(Vec::as_slice),
        Some(A_PNG_HEADER_AND_HIGH_BYTES)
    );
    assert_eq!(
        project.repository.history().commits_newest_first().unwrap()[0]
            .message
            .lines()
            .next()
            .unwrap(),
        "write_project_file nodes/camera.py"
    );
    assert!(
        !project
            .project_directory
            .join(".tatolab/staged-file-writes")
            .read_dir()
            .is_ok_and(|mut entries| entries.next().is_some()),
        "no staged copy is left behind"
    );
}

#[test]
fn an_undo_puts_back_what_a_file_held_or_takes_a_new_file_out_and_a_redo_writes_it_again() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"first\n").unwrap();
    project.write("nodes/camera.py", b"second\n").unwrap();

    project.undo();
    assert_eq!(project.on_disk("nodes/camera.py").unwrap(), b"first\n");

    project.redo();
    assert_eq!(project.on_disk("nodes/camera.py").unwrap(), b"second\n");

    project.write("nodes/new.py", b"new\n").unwrap();
    project.undo();
    assert_eq!(project.on_disk("nodes/new.py"), None);
    project.redo();
    assert_eq!(project.on_disk("nodes/new.py").unwrap(), b"new\n");
}

#[test]
fn an_undo_puts_back_what_the_file_held_on_disk_when_it_was_written_over() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"first\n").unwrap();
    std::fs::write(
        project.project_directory.join("nodes/camera.py"),
        b"edited by hand\n",
    )
    .unwrap();
    std::fs::write(
        project.project_directory.join("nodes/made_by_hand.py"),
        b"by hand\n",
    )
    .unwrap();

    project.write("nodes/camera.py", b"second\n").unwrap();
    project.undo();
    assert_eq!(
        project.on_disk("nodes/camera.py").unwrap(),
        b"edited by hand\n"
    );

    project
        .write("nodes/made_by_hand.py", b"written\n")
        .unwrap();
    project.undo();
    assert_eq!(
        project.on_disk("nodes/made_by_hand.py").unwrap(),
        b"by hand\n"
    );
}

#[test]
fn an_undo_or_a_redo_is_refused_once_the_file_changed_after_it_was_recorded() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"first\n").unwrap();
    project
        .repository
        .write_project_file(
            &an_agent(),
            None,
            "nodes/camera.py",
            b"by the agent\n",
            None,
        )
        .unwrap();
    let undo = project.repository.undo_by(&a_person());
    assert_the_reversal_is_refused(&mut project, undo);

    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"first\n").unwrap();
    project.write("nodes/camera.py", b"second\n").unwrap();
    project.undo();
    std::fs::write(
        project.project_directory.join("nodes/camera.py"),
        b"edited by hand\n",
    )
    .unwrap();
    let redo = project.repository.redo_by(&a_person());
    assert_the_reversal_is_refused(&mut project, redo);
    assert_eq!(
        project.on_disk("nodes/camera.py").unwrap(),
        b"edited by hand\n"
    );
}

fn assert_the_reversal_is_refused(
    project: &mut AProjectWithNodeCode,
    reversal: Result<ProjectTransactionReversal, ProjectRepositoryRefusal>,
) {
    let reversal = reversal.unwrap();
    assert!(matches!(
        project.repository.apply_project_operations(
            &a_person(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        ),
        Err(ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRecorded { .. })
    ));
}

fn an_agent() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "an agent".to_owned(),
        request: None,
    }
}

#[test]
fn the_same_content_is_refused_as_already_held() {
    let mut project = AProjectWithNodeCode::new();
    project.write("comps.py", b"same\n").unwrap();

    let refused = project.write("comps.py", b"same\n").unwrap_err();

    assert!(matches!(
        &refused,
        ProjectRepositoryRefusal::ProjectFileAlreadyHoldsThisContent(path) if path == "comps.py"
    ));
    assert_eq!(
        refused.to_string(),
        "`comps.py` already holds this content, so the write has nothing to change"
    );
}

impl AProjectWithNodeCode {
    fn write_expecting(
        &mut self,
        path: &str,
        content: &[u8],
        sha256_of_the_content_last_read: &str,
    ) -> Result<(), ProjectRepositoryRefusal> {
        self.repository
            .write_project_file(
                &a_person(),
                None,
                path,
                content,
                Some(sha256_of_the_content_last_read),
            )
            .map(|outcome| assert!(matches!(outcome, ProjectActionApplyOutcome::AppliedNow(_))))
    }

    fn commits_in_history(&self) -> usize {
        self.repository
            .history()
            .commits_newest_first()
            .unwrap()
            .len()
    }
}

#[test]
fn a_write_carrying_the_hash_of_what_the_file_holds_applies() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();
    let read = project
        .repository
        .read_project_file("nodes/camera.py")
        .unwrap();

    project
        .write_expecting("nodes/camera.py", b"saved\n", &content_sha256_of(&read))
        .unwrap();

    assert_eq!(project.on_disk("nodes/camera.py").unwrap(), b"saved\n");
}

#[test]
fn a_write_carrying_the_hash_in_uppercase_applies() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();

    project
        .write_expecting(
            "nodes/camera.py",
            b"saved\n",
            &content_sha256_of(b"as read\n").to_ascii_uppercase(),
        )
        .unwrap();

    assert_eq!(project.on_disk("nodes/camera.py").unwrap(), b"saved\n");
}

#[test]
fn a_write_carrying_a_stale_hash_is_refused_and_leaves_the_file_untouched() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();
    let sha256_read = content_sha256_of(b"as read\n");
    project.write("nodes/camera.py", b"by the agent\n").unwrap();
    let commits_before = project.commits_in_history();

    let refused = project
        .write_expecting("nodes/camera.py", b"the studio save\n", &sha256_read)
        .unwrap_err();

    assert!(matches!(
        &refused,
        ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRead {
            path,
            sha256_read: refused_sha256_read,
            sha256_on_disk_now,
        } if path == "nodes/camera.py"
            && *refused_sha256_read == sha256_read
            && *sha256_on_disk_now == content_sha256_of(b"by the agent\n")
    ));
    assert_eq!(
        refused.to_string(),
        "`nodes/camera.py` changed since it was read, so this write would overwrite that change; \
         nothing was written. Read the file again to see what it holds now"
    );
    assert_eq!(
        project.on_disk("nodes/camera.py").unwrap(),
        b"by the agent\n"
    );
    assert_eq!(project.commits_in_history(), commits_before);
}

#[test]
fn a_write_carrying_a_hash_of_content_already_overwritten_outside_the_runtime_is_refused() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();
    std::fs::write(
        project.project_directory.join("nodes/camera.py"),
        b"by an editor\n",
    )
    .unwrap();

    assert!(matches!(
        project.write_expecting(
            "nodes/camera.py",
            b"by an editor\n",
            &content_sha256_of(b"as read\n")
        ),
        Err(ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRead { .. })
    ));
    assert_eq!(
        project.on_disk("nodes/camera.py").unwrap(),
        b"by an editor\n"
    );
}

#[test]
fn a_write_carrying_a_hash_of_a_file_taken_out_since_is_refused_and_writes_nothing() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();
    std::fs::remove_file(project.project_directory.join("nodes/camera.py")).unwrap();

    let refused = project
        .write_expecting(
            "nodes/camera.py",
            b"the studio save\n",
            &content_sha256_of(b"as read\n"),
        )
        .unwrap_err();

    assert!(matches!(
        &refused,
        ProjectRepositoryRefusal::ProjectFileRemovedSinceItWasRead(path) if path == "nodes/camera.py"
    ));
    assert!(project.on_disk("nodes/camera.py").is_none());
}

#[test]
fn a_write_carrying_something_that_is_not_a_sha256_digest_is_refused() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();

    assert!(matches!(
        project.write_expecting("nodes/camera.py", b"saved\n", "not-a-digest"),
        Err(ProjectRepositoryRefusal::ExpectedSha256IsNotADigest(sent)) if sent == "not-a-digest"
    ));
    assert_eq!(project.on_disk("nodes/camera.py").unwrap(), b"as read\n");
}

#[test]
fn a_write_with_no_hash_goes_over_whatever_the_file_holds() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/camera.py", b"as read\n").unwrap();
    project.write("nodes/camera.py", b"by the agent\n").unwrap();

    project
        .write("nodes/camera.py", b"the studio save\n")
        .unwrap();

    assert_eq!(
        project.on_disk("nodes/camera.py").unwrap(),
        b"the studio save\n"
    );
}

#[test]
fn an_undo_is_refused_once_the_file_it_would_take_out_is_gone() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/new.py", b"new\n").unwrap();
    std::fs::remove_file(project.project_directory.join("nodes/new.py")).unwrap();

    let reversal = project.repository.undo_by(&a_person()).unwrap();
    assert!(matches!(
        project.repository.apply_project_operations(
            &a_person(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        ),
        Err(ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRecorded { .. })
    ));
}

#[cfg(unix)]
#[test]
fn a_path_outside_the_project_or_through_a_link_is_refused_for_every_verb() {
    let mut project = AProjectWithNodeCode::new();
    let outside = project.root.path().join("outside");
    create_directory_and_its_missing_parents_at_the_process_umask(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
    std::os::unix::fs::symlink(&outside, project.project_directory.join("linked")).unwrap();

    for refused in [
        "../outside/secret.txt",
        "/etc/passwd",
        "linked/secret.txt",
        ".tatolab/history.git/HEAD",
        ".TATOLAB/history.git/HEAD",
    ] {
        assert!(
            matches!(
                project.repository.read_project_file(refused),
                Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
            ),
            "read {refused}"
        );
        assert!(
            matches!(
                project.write(refused, b"x"),
                Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
            ),
            "write {refused}"
        );
    }
    assert!(matches!(
        project.repository.list_project_files(Some("linked")),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));
    assert_eq!(
        std::fs::read(outside.join("secret.txt")).unwrap(),
        b"secret"
    );
    assert!(matches!(
        project.repository.read_project_file("nodes/missing.py"),
        Err(ProjectRepositoryRefusal::NoSuchProjectFile(_))
    ));
}

#[test]
fn a_file_another_verb_changes_or_history_does_not_record_is_never_written() {
    let mut project = AProjectWithNodeCode::new();
    let take = project.root.path().join("take.mp4");
    std::fs::write(&take, b"take").unwrap();
    project
        .repository
        .apply_asset_changes(
            &a_person(),
            None,
            vec![ProjectAssetAction::ImportAsset {
                source: ProjectAssetImportSource::FileOnThisMachine(take),
                asset_path: Some("media/intro.mp4".to_owned()),
                file_name: None,
                kind: None,
                import_settings: Map::new(),
            }],
        )
        .unwrap();
    let commits_before = project.repository.history().commits_newest_first().unwrap();

    for refused in [
        "comps/main.comp.json",
        "media/intro.mp4.asset.json",
        "media/intro.mp4",
        "tatolab-project.json",
        "Tatolab-Project.json",
        "Media/Intro.mp4",
        "Comps/Main.Comp.json",
        "imports/other/project.py",
        "Imports/other/comps.py",
        ".venv/lib/site.py",
        "nodes/__pycache__/camera.pyc",
        "views/panel/node_modules/left-pad/index.js",
    ] {
        assert!(
            matches!(
                project.write(refused, b"x"),
                Err(ProjectRepositoryRefusal::ProjectFileWrittenByAnotherAction { .. })
            ),
            "{refused}"
        );
    }
    assert_eq!(
        project.repository.history().commits_newest_first().unwrap(),
        commits_before
    );
    assert_eq!(project.on_disk("media/intro.mp4").unwrap(), b"take");
}

#[cfg(unix)]
#[test]
fn a_read_and_a_listing_pass_through_the_link_to_the_core_project_and_no_link_below_it() {
    let mut project = AProjectWithNodeCode::new();
    let core_project_directory = project.root.path().join("unit/tatolab-core-nodes");
    let carried_by_the_runtime = core_project_directory.clone();
    project
        .repository
        .read_the_core_project_the_runtime_carries_at(std::sync::Arc::new(move || {
            Some(carried_by_the_runtime.clone())
        }));
    create_directory_and_its_missing_parents_at_the_process_umask(
        core_project_directory.join("views/program"),
    )
    .unwrap();
    let outside = project.root.path().join("outside.txt");
    std::fs::write(&outside, b"not the project's").unwrap();
    std::fs::write(
        core_project_directory.join("tatolab-project.json"),
        streamlib_project_repository::TatolabProjectFile::of_a_new_project("Core Nodes")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    std::fs::write(
        core_project_directory.join("views/program/index.html"),
        b"<p>program</p>",
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, core_project_directory.join("views/leak.txt")).unwrap();
    streamlib_project_repository::link_the_core_project_into(
        &project.project_directory,
        &core_project_directory,
    )
    .unwrap();

    assert_eq!(
        project
            .repository
            .read_project_file("imports/core-nodes/views/program/index.html")
            .unwrap(),
        b"<p>program</p>"
    );
    assert!(matches!(
        project
            .repository
            .read_project_file("imports/core-nodes/views/leak.txt"),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));
    let listed_paths = |under: &str| {
        project
            .repository
            .list_project_files(Some(under))
            .map(|listed| listed.into_iter().map(|file| file.path).collect::<Vec<_>>())
    };
    assert_eq!(
        listed_paths("imports/core-nodes/views/program").unwrap(),
        ["imports/core-nodes/views/program/index.html"]
    );
    assert_eq!(
        listed_paths("imports/core-nodes/views").unwrap(),
        ["imports/core-nodes/views/program/index.html"],
        "a link below the core project's link is not listed"
    );
    std::os::unix::fs::symlink(
        project.root.path(),
        core_project_directory.join("views/elsewhere"),
    )
    .unwrap();
    assert!(matches!(
        listed_paths("imports/core-nodes/views/elsewhere"),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));
}

#[cfg(unix)]
#[test]
fn a_read_or_a_listing_passes_through_no_link_that_points_anywhere_but_the_runtimes_core_project() {
    let mut project = AProjectWithNodeCode::new();
    let another_project = project.root.path().join("another-project");
    create_directory_and_its_missing_parents_at_the_process_umask(&another_project).unwrap();
    std::fs::write(
        another_project.join("tatolab-project.json"),
        streamlib_project_repository::TatolabProjectFile::of_a_new_project("another")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    std::fs::write(another_project.join("secret.txt"), b"not the project's").unwrap();
    let link = streamlib_project_repository::the_core_project_link_in(&project.project_directory);
    create_directory_and_its_missing_parents_at_the_process_umask(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&another_project, &link).unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(another_project.join("private"))
        .unwrap();
    std::fs::write(
        another_project.join("private/secret.txt"),
        b"not the project's",
    )
    .unwrap();
    let read_the_secret = |project: &AProjectWithNodeCode| {
        project
            .repository
            .read_project_file("imports/core-nodes/secret.txt")
    };
    let list_the_secrets = |project: &AProjectWithNodeCode| {
        project
            .repository
            .list_project_files(Some("imports/core-nodes/private"))
    };
    assert!(matches!(
        list_the_secrets(&project),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));

    assert!(
        matches!(
            read_the_secret(&project),
            Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
        ),
        "a project handed no core project directory reads through no link"
    );

    let carried_by_the_runtime = project.root.path().join("unit/tatolab-core-nodes");
    project
        .repository
        .read_the_core_project_the_runtime_carries_at(std::sync::Arc::new(move || {
            Some(carried_by_the_runtime.clone())
        }));
    assert!(matches!(
        read_the_secret(&project),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));
    assert!(matches!(
        list_the_secrets(&project),
        Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
    ));
}

#[test]
fn a_new_file_is_refused_a_name_windows_cannot_hold() {
    let mut project = AProjectWithNodeCode::new();
    let refusal = project.write("nodes/aux.py", b"new").unwrap_err();
    assert!(
        matches!(
            refusal,
            ProjectRepositoryRefusal::ProjectFilePathRefused { .. }
        ),
        "{refusal}"
    );
    assert_eq!(project.on_disk("nodes/aux.py"), None);
}

#[cfg(unix)]
#[test]
fn a_file_already_at_a_name_windows_cannot_hold_is_written_and_undone() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/arm.py", b"earlier").unwrap();
    std::fs::write(project.project_directory.join("nodes/aux.py"), b"earlier").unwrap();

    project.write("nodes/aux.py", b"later").unwrap();
    assert_eq!(project.on_disk("nodes/aux.py").unwrap(), b"later");

    project.undo();
    assert_eq!(project.on_disk("nodes/aux.py").unwrap(), b"earlier");
}

#[cfg(windows)]
#[test]
fn a_name_windows_reads_as_another_file_is_neither_read_nor_written() {
    let mut project = AProjectWithNodeCode::new();
    project.write("nodes/arm.py", b"held").unwrap();
    let project_file = project.on_disk("tatolab-project.json").unwrap();
    for named_otherwise in [
        "tatolab-project.json.",
        "nodes/arm.py ",
        "nodes./arm.py",
        "nodes/arm.py::$DATA",
        "TATOLA~1.JSO",
    ] {
        assert!(
            project.write(named_otherwise, b"changed").is_err(),
            "{named_otherwise}"
        );
        assert!(
            project
                .repository
                .read_project_file(named_otherwise)
                .is_err(),
            "{named_otherwise}"
        );
    }
    assert_eq!(project.on_disk("nodes/arm.py").unwrap(), b"held");
    assert_eq!(
        project.on_disk("tatolab-project.json").unwrap(),
        project_file
    );
}
