// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use git2::{FileMode, ObjectType, Oid, Repository, Signature, Sort};

use crate::history_blobs_of_unchanged_files::HistoryBlobsOfUnchangedFiles;
use crate::project_history_directory::PROJECT_HISTORY_DIRECTORY;
use crate::project_repository_refusal::ProjectRepositoryRefusal;
use crate::project_transaction::ProjectTransactionAuthor;

/// The branch every committed transaction lands on.
pub const PROJECT_HISTORY_BRANCH: &str = "main";

/// The commit-message trailer that carries a transaction's JSON, so history is the transaction log.
pub const PROJECT_TRANSACTION_COMMIT_TRAILER: &str = "Tatolab-Transaction";

/// One commit of a project's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectHistoryCommit {
    /// The commit's id, lowercase hex.
    pub commit: String,
    /// The commit's whole message.
    pub message: String,
    /// The author's name.
    pub author_name: String,
    /// When the commit was made, in whole seconds since the Unix epoch.
    pub committed_at_unix_seconds: i64,
}

/// A commit just written to a project's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectHistoryCommitWritten {
    /// The commit's id, lowercase hex.
    pub commit: String,
    /// When it was made, in whole seconds since the Unix epoch.
    pub committed_at_unix_seconds: i64,
}

/// What a commit records of one file.
pub(crate) enum TrackedFile {
    /// These bytes.
    Bytes(Vec<u8>),
    /// What the file at this path on disk holds, read only where it changed since the last
    /// commit.
    OnDisk(PathBuf),
}

/// A project's history, a local Git repository written through libgit2 with one branch and no
/// remote; the one place the crate touches Git.
pub struct ProjectHistoryRepository {
    history_directory: PathBuf,
    repository: Repository,
    blobs_of_unchanged_files: HistoryBlobsOfUnchangedFiles,
    /// How many commits were read since the history was opened.
    #[cfg(test)]
    pub(crate) commits_read: std::cell::Cell<usize>,
}

/// The commits of a history newer than one known before.
pub(crate) struct CommitsNewerThanAKnownOne {
    /// The commits, newest first.
    pub(crate) newest_first: Vec<ProjectHistoryCommit>,
    /// Whether they follow the known one; where they do not, they are the whole history.
    pub(crate) follow_the_known_one: bool,
}

/// The commits of a history, newest first, each read as it is asked for.
pub(crate) struct CommitsNewestFirst<'history> {
    history: &'history ProjectHistoryRepository,
    next: Option<Oid>,
    /// The commits behind the first merge: the runtime makes none, so only another program's
    /// needs the whole history read at once to be put in order.
    walk_past_a_merge: Option<git2::Revwalk<'history>>,
}

impl CommitsNewestFirst<'_> {
    fn read_next(&mut self) -> Result<Option<ProjectHistoryCommit>, ProjectRepositoryRefusal> {
        let repository = &self.history.repository;
        if let Some(walk) = &mut self.walk_past_a_merge {
            self.next = walk.next().transpose()?;
        }
        let Some(oid) = self.next.take() else {
            return Ok(None);
        };
        let commit = repository.find_commit(oid)?;
        if self.walk_past_a_merge.is_none() {
            if commit.parent_count() > 1 {
                let mut walk = repository.revwalk()?;
                walk.set_sorting(Sort::TOPOLOGICAL)?;
                walk.push(oid)?;
                // The merge itself, which is read here.
                walk.next().transpose()?;
                self.walk_past_a_merge = Some(walk);
            } else {
                self.next = commit.parent_ids().next();
            }
        }
        Ok(Some(self.history.read_commit(&commit)))
    }
}

impl Iterator for CommitsNewestFirst<'_> {
    type Item = Result<ProjectHistoryCommit, ProjectRepositoryRefusal>;

    fn next(&mut self) -> Option<Self::Item> {
        self.read_next().transpose()
    }
}

impl ProjectHistoryRepository {
    /// Make the history of a new project at `project_directory`.
    pub fn create_for_project(project_directory: &Path) -> Result<Self, ProjectRepositoryRefusal> {
        Self::create_in(&project_directory.join(PROJECT_HISTORY_DIRECTORY))
    }

    fn create_in(history_directory: &Path) -> Result<Self, ProjectRepositoryRefusal> {
        let mut options = git2::RepositoryInitOptions::new();
        options
            .bare(true)
            .initial_head(PROJECT_HISTORY_BRANCH)
            .mkpath(true);
        let repository = Repository::init_opts(history_directory, &options)?;
        Ok(Self {
            history_directory: history_directory.to_path_buf(),
            repository,
            blobs_of_unchanged_files: HistoryBlobsOfUnchangedFiles::of_the_history_in(
                history_directory,
            ),
            #[cfg(test)]
            commits_read: std::cell::Cell::default(),
        })
    }

    /// Open the history of the project at `project_directory`, making it when the project has none yet.
    pub fn open_for_project(project_directory: &Path) -> Result<Self, ProjectRepositoryRefusal> {
        Self::open_in(&project_directory.join(PROJECT_HISTORY_DIRECTORY))
    }

    /// Open the history kept in `history_directory`, making it there when there is none yet.
    pub fn open_in(history_directory: &Path) -> Result<Self, ProjectRepositoryRefusal> {
        if !history_directory.exists() {
            return Self::create_in(history_directory);
        }
        let repository = Repository::open_bare(history_directory)?;
        Ok(Self {
            history_directory: history_directory.to_path_buf(),
            repository,
            blobs_of_unchanged_files: HistoryBlobsOfUnchangedFiles::of_the_history_in(
                history_directory,
            ),
            #[cfg(test)]
            commits_read: std::cell::Cell::default(),
        })
    }

    /// The history's directory on disk.
    pub fn history_directory(&self) -> &Path {
        &self.history_directory
    }

    /// The commit `main` points at, `None` before the first commit.
    pub fn head_commit(&self) -> Result<Option<String>, ProjectRepositoryRefusal> {
        Ok(self.head_commit_oid()?.map(|oid| oid.to_string()))
    }

    /// When the commit `main` points at was made, in whole seconds since the Unix epoch, `None`
    /// before the first commit.
    pub fn head_committed_at_unix_seconds(&self) -> Result<Option<i64>, ProjectRepositoryRefusal> {
        let Some(head_oid) = self.head_commit_oid()? else {
            return Ok(None);
        };
        Ok(Some(
            self.repository.find_commit(head_oid)?.time().seconds(),
        ))
    }

    /// Commit `tracked_files` — each a project-relative path and its bytes — as the whole tree on `main`.
    pub fn commit_tracked_files(
        &self,
        tracked_files: &BTreeMap<String, Vec<u8>>,
        author: &ProjectTransactionAuthor,
        message: &str,
    ) -> Result<ProjectHistoryCommitWritten, ProjectRepositoryRefusal> {
        let mut blobs = BTreeMap::new();
        for (path, bytes) in tracked_files {
            blobs.insert(path.clone(), self.repository.blob(bytes)?);
        }
        self.commit_blobs(&blobs, author, message)
    }

    /// Commit `project_files`, each by its project-relative path, as the whole tree on `main`.
    pub(crate) fn commit_project_files(
        &self,
        project_files: &BTreeMap<String, TrackedFile>,
        author: &ProjectTransactionAuthor,
        message: &str,
    ) -> Result<ProjectHistoryCommitWritten, ProjectRepositoryRefusal> {
        let mut on_disk = BTreeMap::new();
        let mut blobs = BTreeMap::new();
        for (path, project_file) in project_files {
            match project_file {
                TrackedFile::Bytes(bytes) => {
                    blobs.insert(path.clone(), self.repository.blob(bytes)?);
                }
                TrackedFile::OnDisk(file) => {
                    on_disk.insert(path.as_str(), file.as_path());
                }
            }
        }
        blobs.extend(
            self.blobs_of_unchanged_files
                .blobs_of(&self.repository, &on_disk)?,
        );
        self.commit_blobs(&blobs, author, message)
    }

    fn commit_blobs(
        &self,
        blobs: &BTreeMap<String, Oid>,
        author: &ProjectTransactionAuthor,
        message: &str,
    ) -> Result<ProjectHistoryCommitWritten, ProjectRepositoryRefusal> {
        let tree_oid = self.write_tree(blobs)?;
        let tree = self.repository.find_tree(tree_oid)?;
        let signature = Signature::now(&author.name, &author.commit_email())?;
        let parent = match self.head_commit_oid()? {
            Some(parent_oid) => Some(self.repository.find_commit(parent_oid)?),
            None => None,
        };
        let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
        let commit_oid = self.repository.commit(
            Some(&format!("refs/heads/{PROJECT_HISTORY_BRANCH}")),
            &signature,
            &signature,
            message,
            &tree,
            &parents,
        )?;
        Ok(ProjectHistoryCommitWritten {
            commit: commit_oid.to_string(),
            committed_at_unix_seconds: signature.when().seconds(),
        })
    }

    /// Every commit on `main`, newest first.
    pub fn commits_newest_first(
        &self,
    ) -> Result<Vec<ProjectHistoryCommit>, ProjectRepositoryRefusal> {
        self.each_commit_newest_first()?.collect()
    }

    /// Every commit on `main`, newest first, each read as it is asked for.
    pub(crate) fn each_commit_newest_first(
        &self,
    ) -> Result<CommitsNewestFirst<'_>, ProjectRepositoryRefusal> {
        Ok(CommitsNewestFirst {
            history: self,
            next: self.head_commit_oid()?,
            walk_past_a_merge: None,
        })
    }

    /// The commits on `main` newer than `known`, a commit `main` once pointed at; every commit
    /// where `main` no longer leads back to it through one parent after another.
    pub(crate) fn commits_newer_than(
        &self,
        known: Option<&str>,
    ) -> Result<CommitsNewerThanAKnownOne, ProjectRepositoryRefusal> {
        let mut newest_first = Vec::new();
        let mut commits = self.each_commit_newest_first()?;
        loop {
            let is_past_a_merge = commits.walk_past_a_merge.is_some();
            let Some(commit) = commits.next().transpose()? else {
                return Ok(CommitsNewerThanAKnownOne {
                    newest_first,
                    follow_the_known_one: false,
                });
            };
            if !is_past_a_merge && known == Some(commit.commit.as_str()) {
                return Ok(CommitsNewerThanAKnownOne {
                    newest_first,
                    follow_the_known_one: true,
                });
            }
            newest_first.push(commit);
        }
    }

    /// The commit whose id is `commit`.
    pub(crate) fn commit_named(
        &self,
        commit: &str,
    ) -> Result<ProjectHistoryCommit, ProjectRepositoryRefusal> {
        Ok(self.read_commit(&self.repository.find_commit(Oid::from_str(commit)?)?))
    }

    fn read_commit(&self, commit: &git2::Commit<'_>) -> ProjectHistoryCommit {
        #[cfg(test)]
        self.commits_read.set(self.commits_read.get() + 1);
        ProjectHistoryCommit {
            commit: commit.id().to_string(),
            message: commit.message().unwrap_or_default().to_owned(),
            author_name: commit.author().name().unwrap_or_default().to_owned(),
            committed_at_unix_seconds: commit.time().seconds(),
        }
    }

    /// Every file `main`'s newest commit holds, by project-relative path.
    pub fn files_at_head(&self) -> Result<BTreeMap<String, Vec<u8>>, ProjectRepositoryRefusal> {
        match self.head_commit_oid()? {
            None => Ok(BTreeMap::new()),
            Some(head_oid) => self.files_at_commit_oid(head_oid),
        }
    }

    /// The project-relative path of every file `main`'s newest commit holds, read without their
    /// bytes.
    pub(crate) fn file_paths_at_head(&self) -> Result<BTreeSet<String>, ProjectRepositoryRefusal> {
        let mut file_paths = BTreeSet::new();
        if let Some(head_oid) = self.head_commit_oid()? {
            let tree = self.repository.find_commit(head_oid)?.tree()?;
            tree.walk(git2::TreeWalkMode::PreOrder, |directory, entry| {
                if entry.kind() == Some(ObjectType::Blob) {
                    file_paths.insert(format!("{directory}{}", entry.name().unwrap_or_default()));
                }
                git2::TreeWalkResult::Ok
            })?;
        }
        Ok(file_paths)
    }

    /// Every file the commit `commit` holds, by project-relative path.
    pub fn files_at_commit(
        &self,
        commit: &str,
    ) -> Result<BTreeMap<String, Vec<u8>>, ProjectRepositoryRefusal> {
        self.files_at_commit_oid(Oid::from_str(commit)?)
    }

    /// The bytes the commit `commit` holds at the project-relative `path`, `None` where it holds
    /// no file there.
    pub fn file_at_commit(
        &self,
        commit: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>, ProjectRepositoryRefusal> {
        let tree = self
            .repository
            .find_commit(Oid::from_str(commit)?)?
            .tree()?;
        let entry = match tree.get_path(Path::new(path)) {
            Ok(entry) => entry,
            Err(error) if error.code() == git2::ErrorCode::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if entry.kind() != Some(ObjectType::Blob) {
            return Ok(None);
        }
        Ok(Some(
            self.repository.find_blob(entry.id())?.content().to_vec(),
        ))
    }

    fn files_at_commit_oid(
        &self,
        commit_oid: Oid,
    ) -> Result<BTreeMap<String, Vec<u8>>, ProjectRepositoryRefusal> {
        let mut files = BTreeMap::new();
        let tree = self.repository.find_commit(commit_oid)?.tree()?;
        let mut walk_error = None;
        tree.walk(git2::TreeWalkMode::PreOrder, |directory, entry| {
            if entry.kind() != Some(ObjectType::Blob) {
                return git2::TreeWalkResult::Ok;
            }
            match self.repository.find_blob(entry.id()) {
                Ok(blob) => {
                    files.insert(
                        format!("{directory}{}", entry.name().unwrap_or_default()),
                        blob.content().to_vec(),
                    );
                    git2::TreeWalkResult::Ok
                }
                Err(error) => {
                    walk_error = Some(error);
                    git2::TreeWalkResult::Abort
                }
            }
        })?;
        match walk_error {
            Some(error) => Err(error.into()),
            None => Ok(files),
        }
    }

    fn head_commit_oid(&self) -> Result<Option<Oid>, ProjectRepositoryRefusal> {
        match self
            .repository
            .find_reference(&format!("refs/heads/{PROJECT_HISTORY_BRANCH}"))
        {
            Ok(reference) => Ok(reference.target()),
            Err(error) if error.code() == git2::ErrorCode::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write_tree(&self, blobs: &BTreeMap<String, Oid>) -> Result<Oid, ProjectRepositoryRefusal> {
        let mut root = TrackedDirectory::default();
        for (path, blob) in blobs {
            root.insert(path.split('/').collect::<Vec<_>>().as_slice(), *blob)?;
        }
        root.write_into(&self.repository)
    }
}

#[derive(Default)]
struct TrackedDirectory {
    files: BTreeMap<String, Oid>,
    directories: BTreeMap<String, TrackedDirectory>,
}

impl TrackedDirectory {
    fn insert(&mut self, segments: &[&str], blob: Oid) -> Result<(), ProjectRepositoryRefusal> {
        let conflict = |name: &str| ProjectRepositoryRefusal::TrackedFileAndFolderShareAName {
            name: name.to_owned(),
        };
        match segments {
            [] => Ok(()),
            [file_name] => {
                if self.directories.contains_key(*file_name) {
                    return Err(conflict(file_name));
                }
                self.files.insert((*file_name).to_owned(), blob);
                Ok(())
            }
            [directory, rest @ ..] => {
                if self.files.contains_key(*directory) {
                    return Err(conflict(directory));
                }
                self.directories
                    .entry((*directory).to_owned())
                    .or_default()
                    .insert(rest, blob)
            }
        }
    }

    fn write_into(&self, repository: &Repository) -> Result<Oid, ProjectRepositoryRefusal> {
        let mut builder = repository.treebuilder(None)?;
        for (file_name, blob) in &self.files {
            builder.insert(file_name, *blob, FileMode::Blob.into())?;
        }
        for (directory_name, directory) in &self.directories {
            let tree_oid = directory.write_into(repository)?;
            builder.insert(directory_name, tree_oid, FileMode::Tree.into())?;
        }
        Ok(builder.write()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_transaction::ProjectTransactionAuthorKind;

    fn agent() -> ProjectTransactionAuthor {
        ProjectTransactionAuthor {
            kind: ProjectTransactionAuthorKind::Agent,
            name: "builder".to_owned(),
            request: None,
        }
    }

    #[test]
    fn each_commit_holds_exactly_the_tracked_files_and_chains_onto_the_last() {
        let project_directory = tempfile::tempdir().unwrap();
        let history =
            ProjectHistoryRepository::create_for_project(project_directory.path()).unwrap();
        assert_eq!(history.head_commit().unwrap(), None);

        let mut tracked_files = BTreeMap::new();
        tracked_files.insert("tatolab-project.json".to_owned(), b"{}\n".to_vec());
        tracked_files.insert(
            "media/a/intro.mp4.asset.json".to_owned(),
            b"{\"a\":1}\n".to_vec(),
        );
        let first = history
            .commit_tracked_files(&tracked_files, &agent(), "first")
            .unwrap()
            .commit;
        tracked_files.remove("media/a/intro.mp4.asset.json");
        let second = history
            .commit_tracked_files(&tracked_files, &agent(), "second")
            .unwrap()
            .commit;

        assert_eq!(history.head_commit().unwrap(), Some(second.clone()));
        let commits = history.commits_newest_first().unwrap();
        assert_eq!(
            commits
                .iter()
                .map(|commit| commit.commit.clone())
                .collect::<Vec<_>>(),
            vec![second, first]
        );
        assert_eq!(commits[0].author_name, "builder");
        assert_eq!(history.files_at_head().unwrap(), tracked_files);
    }

    /// A merge another program made leaves the commits in the order Git's own topological walk
    /// puts them in, the ones after it and the ones before it included.
    #[test]
    fn commits_around_a_merge_are_in_the_order_of_gits_topological_walk() {
        let project_directory = tempfile::tempdir().unwrap();
        let history =
            ProjectHistoryRepository::create_for_project(project_directory.path()).unwrap();
        let branch = format!("refs/heads/{PROJECT_HISTORY_BRANCH}");
        let commit = |message: &str| {
            let written = history
                .commit_tracked_files(&BTreeMap::new(), &agent(), message)
                .unwrap();
            Oid::from_str(&written.commit).unwrap()
        };
        let shared = ["first", "second"].map(commit)[1];
        let ours = ["ours 1", "ours 2"].map(commit)[1];
        history
            .repository
            .reference(&branch, shared, true, "moved back")
            .unwrap();
        let theirs = ["theirs 1", "theirs 2"].map(commit)[1];
        let [ours, theirs] =
            [ours, theirs].map(|commit| history.repository.find_commit(commit).unwrap());
        let signature = Signature::now("another program", "another@example.invalid").unwrap();
        history
            .repository
            .commit(
                Some(&branch),
                &signature,
                &signature,
                "merge",
                &theirs.tree().unwrap(),
                &[&theirs, &ours],
            )
            .unwrap();
        let newest = ["after 1", "after 2"].map(commit)[1];

        let mut walk = history.repository.revwalk().unwrap();
        walk.set_sorting(Sort::TOPOLOGICAL).unwrap();
        walk.push(newest).unwrap();
        let in_gits_order: Vec<String> = walk.map(|oid| oid.unwrap().to_string()).collect();
        assert_eq!(in_gits_order.len(), 9);
        assert_eq!(
            history
                .commits_newest_first()
                .unwrap()
                .into_iter()
                .map(|commit| commit.commit)
                .collect::<Vec<_>>(),
            in_gits_order
        );
    }

    #[test]
    fn a_file_and_a_folder_of_the_same_name_are_refused_either_way_round() {
        let project_directory = tempfile::tempdir().unwrap();
        let history =
            ProjectHistoryRepository::create_for_project(project_directory.path()).unwrap();
        for second_path in ["media", "media/intro.mp4/inner"] {
            let mut tracked_files = BTreeMap::new();
            tracked_files.insert("media/intro.mp4".to_owned(), b"a".to_vec());
            tracked_files.insert(second_path.to_owned(), b"b".to_vec());
            assert!(matches!(
                history.commit_tracked_files(&tracked_files, &agent(), "conflict"),
                Err(ProjectRepositoryRefusal::TrackedFileAndFolderShareAName { .. })
            ));
        }
        assert_eq!(history.head_commit().unwrap(), None);
    }
}
