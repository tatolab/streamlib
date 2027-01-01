// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use git2::{Oid, Repository, Signature};
use streamlib_runtime_client_contract::local_api_wire_contract::PendingChangeOnTheWire;

use super::*;
use crate::project_history_repository::PROJECT_HISTORY_BRANCH;
use crate::project_transaction::{ProjectTransactionAuthorKind, ProjectTransactionRequest};

/// How many transactions the change feed shows.
const TRANSACTIONS_THE_CHANGE_FEED_SHOWS: usize = 64;

fn an_agent_asked(request: &str) -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "rig agent".to_owned(),
        request: Some(ProjectTransactionRequest {
            id: request.to_owned(),
            text: format!("Do {request}"),
        }),
    }
}

fn rename_the_project(repository: &mut ProjectRepository, request: &str, name: &str) {
    repository
        .apply_project_settings_action(
            &an_agent_asked(request),
            None,
            ProjectSettingsAction::SetProjectName {
                name: name.to_owned(),
            },
        )
        .unwrap();
}

fn undo(repository: &mut ProjectRepository) {
    let author = an_agent_asked("undo");
    let reversal = repository.undo_by(&author).unwrap();
    repository
        .apply_project_operations(
            &author,
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();
}

/// What a client reads again after each edit, and what the next undo reverses.
#[derive(Debug, PartialEq)]
struct ReadAfterAnEdit {
    pending_changes: Vec<PendingChangeOnTheWire>,
    newest_transactions: Vec<AppliedProjectTransaction>,
    undo_states: HashMap<Uuid, ProjectTransactionUndoState>,
    next_undo: Option<ProjectTransactionReversal>,
}

impl ReadAfterAnEdit {
    fn of(repository: &ProjectRepository) -> Self {
        let newest_transactions = repository
            .applied_transactions_newest_first(TRANSACTIONS_THE_CHANGE_FEED_SHOWS)
            .unwrap();
        Self {
            pending_changes: repository.the_pending_changes().unwrap(),
            undo_states: repository
                .the_undo_state_of_each_of(&newest_transactions)
                .unwrap(),
            next_undo: repository.undo_by(&an_agent_asked("undo")).ok(),
            newest_transactions,
        }
    }
}

fn a_project(root: &tempfile::TempDir) -> ProjectRepository {
    ProjectRepository::create(
        &root.path().join("arm"),
        "arm",
        &ProjectTransactionAuthor::the_runtime(),
    )
    .unwrap()
}

/// What `repository` reads is what one opened now reads, which holds nothing from before.
fn reads_what_one_opened_now_reads(repository: &ProjectRepository) -> ReadAfterAnEdit {
    let read = ReadAfterAnEdit::of(repository);
    let opened_now = ProjectRepository::open(repository.project_directory()).unwrap();
    assert_eq!(read, ReadAfterAnEdit::of(&opened_now));
    assert_eq!(
        repository.the_undo_state_of_each_transaction().unwrap(),
        opened_now.the_undo_state_of_each_transaction().unwrap()
    );
    read
}

/// How many commits saving one edit and reading again what a client shows of it read, in a
/// project of `edit_count` edits made for an earlier request, each still pending unless
/// `the_earlier_ones_are_accepted`.
fn commits_read_by_an_edit_and_the_reads_after_it(
    edit_count: usize,
    the_earlier_ones_are_accepted: bool,
) -> usize {
    let root = tempfile::tempdir().unwrap();
    let mut repository = a_project(&root);
    for edit in 0..edit_count {
        rename_the_project(&mut repository, "earlier", &format!("arm {edit}"));
    }
    if the_earlier_ones_are_accepted {
        repository
            .accept_change(&an_agent_asked("earlier"), None, "earlier")
            .unwrap();
    }
    ReadAfterAnEdit::of(&repository);

    let commits_read_before = repository.history.commits_read.get();
    rename_the_project(&mut repository, "later", "leg");
    let read = ReadAfterAnEdit::of(&repository);
    let transactions_of_each_change: Vec<usize> = read
        .pending_changes
        .iter()
        .map(|change| change.transactions.len())
        .collect();
    assert_eq!(
        transactions_of_each_change,
        if the_earlier_ones_are_accepted {
            vec![1]
        } else {
            vec![edit_count, 1]
        }
    );
    assert_eq!(
        read.newest_transactions.len(),
        TRANSACTIONS_THE_CHANGE_FEED_SHOWS
    );
    repository.history.commits_read.get() - commits_read_before
}

/// Saving an edit and reading again what a client shows of it reads as many commits in a
/// project of a long history as in one of a short history, its edits accepted or not.
///
/// Mental-revert: a read that walks the whole history, or reads the commit of each edit not
/// accepted, reads the longer one's commits too.
#[test]
fn an_edit_and_the_reads_after_it_read_as_many_commits_however_long_the_history_is() {
    for the_earlier_ones_are_accepted in [true, false] {
        let [in_a_short_history, in_a_long_history] = [70, 280].map(|edit_count| {
            commits_read_by_an_edit_and_the_reads_after_it(
                edit_count,
                the_earlier_ones_are_accepted,
            )
        });
        assert_eq!(in_a_short_history, in_a_long_history);
        assert!(
            in_a_long_history < 2 * TRANSACTIONS_THE_CHANGE_FEED_SHOWS,
            "{in_a_long_history} commits read"
        );
    }
}

/// An edit another program commits between two reads, an undo included, is in the next read.
#[test]
fn a_commit_another_program_makes_is_in_the_next_read() {
    let root = tempfile::tempdir().unwrap();
    let mut repository = a_project(&root);
    rename_the_project(&mut repository, "r1", "leg");
    let read_before = reads_what_one_opened_now_reads(&repository);

    let mut another_program = ProjectRepository::open(repository.project_directory()).unwrap();
    rename_the_project(&mut another_program, "r2", "hand");
    let read_after_an_edit = reads_what_one_opened_now_reads(&repository);
    assert_eq!(read_after_an_edit.pending_changes.len(), 2);

    undo(&mut another_program);
    let read_after_an_undo = reads_what_one_opened_now_reads(&repository);
    assert_eq!(
        read_after_an_undo.pending_changes,
        read_before.pending_changes
    );
    assert_eq!(read_after_an_undo.next_undo, read_before.next_undo);
}

/// History another program rewrites between two reads, as a `git reset` or a pull does, is read
/// as it is now: cut back, replaced by as many other commits, and joined by a merge.
#[test]
fn a_history_another_program_rewrites_is_read_as_it_is_now() {
    let root = tempfile::tempdir().unwrap();
    let mut repository = a_project(&root);
    let history = Repository::open_bare(repository.history.history_directory()).unwrap();
    let branch = format!("refs/heads/{PROJECT_HISTORY_BRANCH}");
    let newest = |repository: &ProjectRepository| {
        Oid::from_str(&repository.history.head_commit().unwrap().unwrap()).unwrap()
    };
    let point_the_branch_at = |commit: Oid| {
        history
            .reference(&branch, commit, true, "moved by another program")
            .unwrap();
    };

    rename_the_project(&mut repository, "shared", "leg");
    let shared = newest(&repository);
    rename_the_project(&mut repository, "ours", "hand");
    let ours = newest(&repository);
    let with_ours = reads_what_one_opened_now_reads(&repository);

    point_the_branch_at(shared);
    let cut_back = reads_what_one_opened_now_reads(&repository);
    assert_eq!(cut_back.newest_transactions.len(), 1);

    rename_the_project(&mut repository, "theirs", "foot");
    let theirs = newest(&repository);
    let with_theirs = reads_what_one_opened_now_reads(&repository);
    point_the_branch_at(ours);
    assert_eq!(reads_what_one_opened_now_reads(&repository), with_ours);
    point_the_branch_at(theirs);
    assert_eq!(reads_what_one_opened_now_reads(&repository), with_theirs);

    let [ours, theirs] = [ours, theirs].map(|commit| history.find_commit(commit).unwrap());
    let signature = Signature::now("another program", "another@example.invalid").unwrap();
    history
        .commit(
            Some(&branch),
            &signature,
            &signature,
            "merge",
            &theirs.tree().unwrap(),
            &[&theirs, &ours],
        )
        .unwrap();
    let merged = reads_what_one_opened_now_reads(&repository);
    assert_eq!(merged.newest_transactions.len(), 3);
    rename_the_project(&mut repository, "after the merge", "knee");
    let after_the_merge = reads_what_one_opened_now_reads(&repository);
    assert_eq!(after_the_merge.pending_changes.len(), 4);
}
