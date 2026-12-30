// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Instant;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use parking_lot::Mutex;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeTypeOfOneProjectSource;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::project_file::PROJECT_FILE_NAME;
use crate::project_files_changed_outside_the_runtime_watch::{
    ProjectFilesChangedOutsideTheRuntimeWatch, ProjectFilesToldChanged,
};
use crate::project_repository::{
    CoreProjectDirectoryTheRuntimeCarries, ModuleArchivesTheRuntimeFetches,
    ProjectPythonRequirementsLock, ProjectRepository,
};
use crate::project_repository_refusal::ProjectRepositoryRefusal;
use crate::project_transaction::{
    AppliedProjectTransaction, ProjectActionApplyOutcome, ProjectTransaction,
};

/// How many announcements a slow listener may fall behind before it is told it lagged.
const PROJECT_CHANGE_FEED_CAPACITY: usize = 256;

/// A change to one project, as the change feed announces it.
#[derive(Clone, Debug)]
pub struct ProjectChangeFeedAnnouncement {
    /// The project's UUID, from its `tatolab-project.json`.
    pub project: Uuid,
    /// What changed on the project's feed.
    pub change: ProjectChangeOnTheFeed,
}

/// What one announcement on the change feed tells of.
#[derive(Clone, Debug, PartialEq)]
pub enum ProjectChangeOnTheFeed {
    /// The project's writer applied this transaction, which its history now records.
    Applied(Box<AppliedProjectTransaction>),
    /// The runtime refused an action on the project, which no history records.
    Refused,
    /// The runtime finished reading an asset's media facts, which no history records.
    MediaFactsRead,
    /// Files in the project's folder changed, appeared or went away, whoever wrote them, each by
    /// its path relative to the project; a transaction's own writes are among them.
    FilesChanged(Vec<String>),
    /// Files in the project's folder changed that the OS did not name, so a client lists the
    /// project again.
    FilesChangedUnnamed,
    /// The runtime made the project's venv current with what it holds; no history records it.
    VenvMadeCurrent,
    /// Node types the project offers now that its last listing did not.
    NodeTypesAdded(Vec<NodeTypeOfOneProjectSource>),
    /// Node types the project's last listing offered that it offers no more, as that listing
    /// read them.
    NodeTypesRemoved(Vec<NodeTypeOfOneProjectSource>),
    /// Node types the project still offers, each by the same `type`, whose declaration or source
    /// changed since its last listing, as it reads now.
    NodeTypesUpdated(Vec<NodeTypeOfOneProjectSource>),
}

/// An edit one project's writer just applied.
#[derive(Clone, Copy, Debug)]
pub struct EditJustAppliedToAProject<'edit> {
    /// The project's directory.
    pub project_directory: &'edit Path,
    /// What the edit was.
    pub transaction: &'edit ProjectTransaction,
    /// When it took effect.
    pub took_effect_at: Instant,
}

/// Told of each edit of an open project, on the thread that applied it.
pub type ToldOfEachEditApplied = Arc<dyn Fn(EditJustAppliedToAProject<'_>) + Send + Sync>;

/// A hold on the watch of one project's folder, watched while any hold lives and the project is
/// open here.
pub struct ProjectFilesWatchedWhileHeld {
    _wanted: Arc<ProjectFilesWatchWanted>,
}

/// The watch the holds on one project's folder want, running while the project is open.
#[derive(Default)]
struct ProjectFilesWatchWanted {
    folder_watch: Mutex<Option<ProjectFilesChangedOutsideTheRuntimeWatch>>,
}

impl std::fmt::Debug for ProjectFilesWatchedWhileHeld {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProjectFilesWatchedWhileHeld")
    }
}

/// One project the runtime holds open, which only one caller writes at a time.
pub type ProjectRepositoryOneWriterAtATime = Arc<Mutex<ProjectRepository>>;

/// Every project this runtime has opened, one [`ProjectRepository`] per resolved directory, so
/// each project has exactly one writer however many connections address it, and the change
/// feed every applied transaction is announced on.
pub struct ProjectRepositoriesOpenInThisRuntime {
    project_repository_by_resolved_directory:
        Mutex<BTreeMap<PathBuf, ProjectRepositoryOneWriterAtATime>>,
    project_files_watch_wanted_by_project: Mutex<BTreeMap<Uuid, Weak<ProjectFilesWatchWanted>>>,
    project_change_feed: broadcast::Sender<ProjectChangeFeedAnnouncement>,
    python_requirements_lock: Option<ProjectPythonRequirementsLock>,
    core_project_directory_the_runtime_carries: Option<CoreProjectDirectoryTheRuntimeCarries>,
    core_project_history_directory: Option<PathBuf>,
    module_archives_the_runtime_fetches: Option<ModuleArchivesTheRuntimeFetches>,
    told_of_each_edit_applied: Option<ToldOfEachEditApplied>,
}

impl Default for ProjectRepositoriesOpenInThisRuntime {
    fn default() -> Self {
        Self {
            project_repository_by_resolved_directory: Mutex::default(),
            project_files_watch_wanted_by_project: Mutex::default(),
            project_change_feed: broadcast::channel(PROJECT_CHANGE_FEED_CAPACITY).0,
            python_requirements_lock: None,
            core_project_directory_the_runtime_carries: None,
            core_project_history_directory: None,
            module_archives_the_runtime_fetches: None,
            told_of_each_edit_applied: None,
        }
    }
}

impl ProjectRepositoriesOpenInThisRuntime {
    /// No project open yet, each one opened handed `python_requirements_lock` to lock its
    /// Python requirements with.
    pub fn locking_python_requirements_with(
        python_requirements_lock: ProjectPythonRequirementsLock,
    ) -> Self {
        Self {
            python_requirements_lock: Some(python_requirements_lock),
            ..Self::default()
        }
    }

    /// These projects, `told_of_each_edit_applied` told of each edit applied to one before it is
    /// announced.
    pub fn telling_of_each_edit_applied(
        mut self,
        told_of_each_edit_applied: ToldOfEachEditApplied,
    ) -> Self {
        self.told_of_each_edit_applied = Some(told_of_each_edit_applied);
        self
    }

    /// These projects, each one opened from now on reading through its link to the core
    /// project while it points at the directory `core_project_directory_the_runtime_carries`
    /// answers.
    pub fn reading_the_core_project_the_runtime_carries_at(
        mut self,
        core_project_directory_the_runtime_carries: CoreProjectDirectoryTheRuntimeCarries,
    ) -> Self {
        self.core_project_directory_the_runtime_carries =
            Some(core_project_directory_the_runtime_carries);
        self
    }

    /// These projects, the core project the runtime carries opened with its history kept in
    /// `core_project_history_directory`, since the runtime unit holding it may be read-only;
    /// every other project, and the core project when it is `None`, keeps its history in its
    /// own `.tatolab/`.
    pub fn keeping_the_core_projects_history_in(
        mut self,
        core_project_history_directory: Option<PathBuf>,
    ) -> Self {
        self.core_project_history_directory = core_project_history_directory;
        self
    }

    /// These projects, each one opened from now on fetching the module archive an import names
    /// by its `https://` URL with `module_archives_the_runtime_fetches`.
    pub fn fetching_module_archives_with(
        mut self,
        module_archives_the_runtime_fetches: ModuleArchivesTheRuntimeFetches,
    ) -> Self {
        self.module_archives_the_runtime_fetches = Some(module_archives_the_runtime_fetches);
        self
    }

    /// Where the project at `resolved_project_directory` keeps its history when not in its own
    /// `.tatolab/`: the carried core project's, outside the runtime unit.
    fn history_directory_outside_the_project_at(
        &self,
        resolved_project_directory: &Path,
    ) -> Option<&Path> {
        let core_project_history_directory = self.core_project_history_directory.as_deref()?;
        let core_project_directory = (self.core_project_directory_the_runtime_carries.as_ref()?)()?;
        let resolved_core_project_directory = resolve_every_link_in(core_project_directory).ok()?;
        (resolved_core_project_directory == resolved_project_directory)
            .then_some(core_project_history_directory)
    }

    /// The open project whose `tatolab-project.json` names `project`, if this runtime has opened it.
    pub fn the_open_project_repository_of(
        &self,
        project: Uuid,
    ) -> Option<ProjectRepositoryOneWriterAtATime> {
        let open_project_repositories: Vec<ProjectRepositoryOneWriterAtATime> = self
            .project_repository_by_resolved_directory
            .lock()
            .values()
            .cloned()
            .collect();
        open_project_repositories
            .into_iter()
            .find(|open| open.lock().project_file().project == project)
    }

    /// Announce `applied`, which `project_repository` just applied, on the change feed, and
    /// when the project is an import open as its own project, commit the edit on each project
    /// enclosing it, under that project's own writer.
    pub fn announce_applied_transaction(
        &self,
        project_repository: &ProjectRepository,
        applied: AppliedProjectTransaction,
    ) {
        if let Some((told, took_effect_at)) = self
            .told_of_each_edit_applied
            .as_ref()
            .zip(project_repository.its_latest_edit_took_effect_at())
        {
            told(EditJustAppliedToAProject {
                project_directory: project_repository.project_directory(),
                transaction: &applied.transaction,
                took_effect_at,
            });
        }
        self.commit_the_edit_on_each_enclosing_project(project_repository, &applied);
        self.announce_on_the_change_feed(ProjectChangeFeedAnnouncement {
            project: project_repository.project_file().project,
            change: ProjectChangeOnTheFeed::Applied(Box::new(applied)),
        });
    }

    /// Announce that the runtime refused an action on the project `project`.
    pub fn announce_a_refused_action(&self, project: Uuid) {
        self.announce_on_the_change_feed(ProjectChangeFeedAnnouncement {
            project,
            change: ProjectChangeOnTheFeed::Refused,
        });
    }

    /// Announce that the runtime finished reading the media facts of an asset of `project`.
    pub fn announce_media_facts_read(&self, project: Uuid) {
        self.announce_on_the_change_feed(ProjectChangeFeedAnnouncement {
            project,
            change: ProjectChangeOnTheFeed::MediaFactsRead,
        });
    }

    /// Announce that the runtime made the venv of `project` current with what it holds.
    pub fn announce_the_venv_made_current(&self, project: Uuid) {
        self.announce_on_the_change_feed(ProjectChangeFeedAnnouncement {
            project,
            change: ProjectChangeOnTheFeed::VenvMadeCurrent,
        });
    }

    /// Announce the node types `project` offers that were `added`, `removed` or `updated` since
    /// its last listing, one announcement for each of the three that names any.
    pub fn announce_the_node_types_changed(
        &self,
        project: Uuid,
        added: Vec<NodeTypeOfOneProjectSource>,
        removed: Vec<NodeTypeOfOneProjectSource>,
        updated: Vec<NodeTypeOfOneProjectSource>,
    ) {
        for change in [
            (!added.is_empty()).then(|| ProjectChangeOnTheFeed::NodeTypesAdded(added)),
            (!removed.is_empty()).then(|| ProjectChangeOnTheFeed::NodeTypesRemoved(removed)),
            (!updated.is_empty()).then(|| ProjectChangeOnTheFeed::NodeTypesUpdated(updated)),
        ]
        .into_iter()
        .flatten()
        {
            self.announce_on_the_change_feed(ProjectChangeFeedAnnouncement { project, change });
        }
    }

    fn announce_on_the_change_feed(&self, announcement: ProjectChangeFeedAnnouncement) {
        if self.project_change_feed.send(announcement).is_err() {
            tracing::trace!("no change-feed listener is subscribed");
        }
    }

    /// Commit `applied` on each project enclosing `project_repository`, nearest first, each
    /// through its one writer, so no transaction of its own lands between its read and commit.
    fn commit_the_edit_on_each_enclosing_project(
        &self,
        project_repository: &ProjectRepository,
        applied: &AppliedProjectTransaction,
    ) {
        let mut enclosing = project_repository.the_project_enclosing_this_one();
        while let Some((enclosing_directory, folder)) = enclosing {
            let committed = self
                .the_project_repository_at(&enclosing_directory)
                .and_then(|enclosing_repository| {
                    let enclosing_repository = enclosing_repository.lock();
                    enclosing_repository
                        .commit_an_edit_of_the_import(&folder, &applied.transaction)?;
                    Ok(enclosing_repository.the_project_enclosing_this_one())
                });
            match committed {
                Ok(next) => enclosing = next,
                Err(refusal) => {
                    tracing::warn!(
                        project = %project_repository.project_directory().display(),
                        enclosing = %enclosing_directory.display(),
                        %refusal,
                        "an edit of an import did not commit on the project enclosing it"
                    );
                    return;
                }
            }
        }
    }

    /// Announce `outcome`'s transaction as [`Self::announce_applied_transaction`] does when this
    /// call applied it; one an earlier call applied under its key was announced by that call.
    pub fn announce_the_transaction_if_applied_now(
        &self,
        project_repository: &ProjectRepository,
        outcome: &ProjectActionApplyOutcome,
    ) {
        if let ProjectActionApplyOutcome::AppliedNow(applied) = outcome {
            self.announce_applied_transaction(project_repository, applied.clone());
        }
    }

    /// A receiver of every change announced from now on, across every project.
    pub fn subscribe_to_the_change_feed(
        &self,
    ) -> broadcast::Receiver<ProjectChangeFeedAnnouncement> {
        self.project_change_feed.subscribe()
    }

    /// Close the project at `project_directory` if this runtime holds it open, so the next call
    /// naming the folder opens what is there then.
    pub fn close_the_project_repository_at(&self, project_directory: &Path) {
        let resolved_project_directory = resolve_every_link_in(project_directory)
            .unwrap_or_else(|_| project_directory.to_path_buf());
        let closed = self
            .project_repository_by_resolved_directory
            .lock()
            .remove(&resolved_project_directory);
        if let Some(closed) = closed {
            let project = closed.lock().project_file().project;
            if let Some(wanted) = self.the_live_files_watch_wanted_for(project) {
                *wanted.folder_watch.lock() = None;
            }
        }
    }

    /// Watch the folder of the project `project` while the returned hold or another lives,
    /// announcing each change to its files on the change feed while the project is open here; a
    /// folder the OS will not watch is logged and left unwatched.
    pub fn watch_the_files_of(&self, project: Uuid) -> ProjectFilesWatchedWhileHeld {
        let wanted = {
            let mut project_files_watch_wanted_by_project =
                self.project_files_watch_wanted_by_project.lock();
            match project_files_watch_wanted_by_project
                .get(&project)
                .and_then(Weak::upgrade)
            {
                Some(wanted) => wanted,
                None => {
                    let wanted = Arc::new(ProjectFilesWatchWanted::default());
                    project_files_watch_wanted_by_project.retain(|_, held| held.strong_count() > 0);
                    project_files_watch_wanted_by_project.insert(project, Arc::downgrade(&wanted));
                    wanted
                }
            }
        };
        if let Some(open) = self.the_open_project_repository_of(project) {
            let resolved_project_directory = open.lock().project_directory().to_path_buf();
            self.start_the_wanted_watch(&wanted, project, &resolved_project_directory);
        }
        ProjectFilesWatchedWhileHeld { _wanted: wanted }
    }

    fn the_live_files_watch_wanted_for(
        &self,
        project: Uuid,
    ) -> Option<Arc<ProjectFilesWatchWanted>> {
        self.project_files_watch_wanted_by_project
            .lock()
            .get(&project)
            .and_then(Weak::upgrade)
    }

    fn start_the_wanted_watch(
        &self,
        wanted: &ProjectFilesWatchWanted,
        project: Uuid,
        resolved_project_directory: &Path,
    ) {
        let mut folder_watch = wanted.folder_watch.lock();
        if folder_watch.is_some() {
            return;
        }
        let project_change_feed = self.project_change_feed.clone();
        let watched = ProjectFilesChangedOutsideTheRuntimeWatch::of_the_project_in(
            resolved_project_directory,
            move |told_changed| {
                let change = match told_changed {
                    ProjectFilesToldChanged::These(files_changed) => {
                        ProjectChangeOnTheFeed::FilesChanged(files_changed)
                    }
                    ProjectFilesToldChanged::SomeTheOsDidNotName => {
                        ProjectChangeOnTheFeed::FilesChangedUnnamed
                    }
                };
                let _ = project_change_feed.send(ProjectChangeFeedAnnouncement { project, change });
            },
        );
        match watched {
            Ok(watch) => *folder_watch = Some(watch),
            Err(not_watched) => tracing::warn!(
                project = %resolved_project_directory.display(),
                %not_watched,
                "the project's folder is not watched, so a change made outside the runtime is not announced"
            ),
        }
    }

    /// The project at the absolute `project_directory`, opened the first time it is asked for.
    pub fn the_project_repository_at(
        &self,
        project_directory: &Path,
    ) -> Result<ProjectRepositoryOneWriterAtATime, ProjectRepositoryRefusal> {
        if !project_directory.is_absolute() {
            return Err(ProjectRepositoryRefusal::ProjectDirectoryNotAbsolute(
                project_directory.to_path_buf(),
            ));
        }
        let resolved_project_directory =
            resolve_every_link_in(project_directory).map_err(|_| {
                ProjectRepositoryRefusal::NotAProject {
                    project_directory: project_directory.to_path_buf(),
                    project_file_name: PROJECT_FILE_NAME,
                }
            })?;
        let mut project_repository_by_resolved_directory =
            self.project_repository_by_resolved_directory.lock();
        if let Some(open) =
            project_repository_by_resolved_directory.get(&resolved_project_directory)
        {
            return Ok(Arc::clone(open));
        }
        let mut opened =
            match self.history_directory_outside_the_project_at(&resolved_project_directory) {
                Some(history_directory) => ProjectRepository::open_with_its_history_in(
                    &resolved_project_directory,
                    history_directory,
                )?,
                None => ProjectRepository::open(&resolved_project_directory)?,
            };
        if let Some(python_requirements_lock) = &self.python_requirements_lock {
            opened.lock_the_python_requirements_with(Arc::clone(python_requirements_lock));
        }
        if let Some(core_project_directory_the_runtime_carries) =
            &self.core_project_directory_the_runtime_carries
        {
            opened.read_the_core_project_the_runtime_carries_at(Arc::clone(
                core_project_directory_the_runtime_carries,
            ));
        }
        if let Some(module_archives_the_runtime_fetches) = &self.module_archives_the_runtime_fetches
        {
            opened.fetch_module_archives_with(Arc::clone(module_archives_the_runtime_fetches));
        }
        let project = opened.project_file().project;
        let opened = Arc::new(Mutex::new(opened));
        project_repository_by_resolved_directory
            .insert(resolved_project_directory.clone(), Arc::clone(&opened));
        drop(project_repository_by_resolved_directory);
        if let Some(wanted) = self.the_live_files_watch_wanted_for(project) {
            self.start_the_wanted_watch(&wanted, project, &resolved_project_directory);
        }
        Ok(opened)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PROJECT_RUNTIME_DIRECTORY;
    use crate::project_files_changed_outside_the_runtime_watch::PROJECT_FILE_CHANGES_GATHERED_FOR;
    use crate::project_transaction::ProjectTransactionAuthor;

    #[test]
    fn the_carried_core_project_opens_with_its_history_outside_it_and_any_other_in_its_own_folder()
    {
        let parent = tempfile::tempdir().unwrap();
        let core_project_directory = parent.path().join("unit/core-projects/tatolab-core-nodes");
        let other_project_directory = parent.path().join("arm");
        for project_directory in [&core_project_directory, &other_project_directory] {
            ProjectRepository::create(
                project_directory,
                "made",
                &ProjectTransactionAuthor::the_runtime(),
            )
            .unwrap();
        }
        // The unit carries the core project with no `.tatolab/`, as its staging checks.
        std::fs::remove_dir_all(core_project_directory.join(PROJECT_RUNTIME_DIRECTORY)).unwrap();
        std::fs::remove_dir_all(other_project_directory.join(PROJECT_RUNTIME_DIRECTORY)).unwrap();
        let core_project_history_directory = parent.path().join("state/core-project/history.git");
        let carried = core_project_directory.clone();
        let open = ProjectRepositoriesOpenInThisRuntime::default()
            .reading_the_core_project_the_runtime_carries_at(Arc::new(move || {
                Some(carried.clone())
            }))
            .keeping_the_core_projects_history_in(Some(core_project_history_directory.clone()));

        open.the_project_repository_at(&core_project_directory)
            .unwrap();
        open.the_project_repository_at(&other_project_directory)
            .unwrap();

        assert!(
            !core_project_directory
                .join(PROJECT_RUNTIME_DIRECTORY)
                .exists()
        );
        assert!(core_project_history_directory.join("HEAD").is_file());
        assert!(
            other_project_directory
                .join(crate::project_history_directory::PROJECT_HISTORY_DIRECTORY)
                .join("HEAD")
                .is_file()
        );
    }

    #[test]
    fn two_spellings_of_one_project_reach_the_one_writer() {
        let parent = tempfile::tempdir().unwrap();
        let project_directory = parent.path().join("arm");
        ProjectRepository::create(
            &project_directory,
            "arm",
            &ProjectTransactionAuthor::the_runtime(),
        )
        .unwrap();
        let open = ProjectRepositoriesOpenInThisRuntime::default();
        let first = open.the_project_repository_at(&project_directory).unwrap();
        let second = open
            .the_project_repository_at(&parent.path().join("arm/../arm"))
            .unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn an_announced_transaction_reaches_a_subscriber_and_is_read_back_from_history() {
        let parent = tempfile::tempdir().unwrap();
        let project_directory = parent.path().join("arm");
        ProjectRepository::create(
            &project_directory,
            "arm",
            &ProjectTransactionAuthor::the_runtime(),
        )
        .unwrap();
        std::fs::write(parent.path().join("intro.mp4"), b"video").unwrap();
        let open = ProjectRepositoriesOpenInThisRuntime::default();
        let mut change_feed = open.subscribe_to_the_change_feed();
        let project_repository = open.the_project_repository_at(&project_directory).unwrap();
        let mut project_repository = project_repository.lock();
        let applied = project_repository
            .apply_asset_changes(
                &ProjectTransactionAuthor::the_runtime(),
                None,
                vec![crate::ProjectAssetAction::ImportAsset {
                    source: crate::ProjectAssetImportSource::FileOnThisMachine(
                        parent.path().join("intro.mp4"),
                    ),
                    asset_path: Some("media/intro.mp4".to_owned()),
                    file_name: None,
                    kind: None,
                    import_settings: serde_json::Map::new(),
                }],
            )
            .unwrap()
            .into_applied_transaction();
        open.announce_applied_transaction(&project_repository, applied.clone());
        let announced = change_feed.try_recv().unwrap();
        assert_eq!(
            announced.change,
            ProjectChangeOnTheFeed::Applied(Box::new(applied.clone()))
        );
        assert_eq!(announced.project, project_repository.project_file().project);
        assert_eq!(
            project_repository
                .applied_transactions_newest_first(8)
                .unwrap(),
            vec![applied]
        );
        let project = project_repository.project_file().project;
        drop(project_repository);
        assert!(open.the_open_project_repository_of(project).is_some());
        assert!(
            open.the_open_project_repository_of(Uuid::new_v4())
                .is_none()
        );
    }

    /// A node file an editor saves in a project's folder is announced as `FilesChanged` while a
    /// hold on its watch lives and the project is open, a hold taken before the project opens
    /// among them; the folder is watched no longer once the project closes.
    ///
    /// Mental-revert: without the watch nothing is announced; a hold taken before the open that
    /// the open does not honor announces nothing either.
    #[test]
    fn a_file_saved_in_a_watched_projects_folder_is_announced_while_it_is_open() {
        let parent = tempfile::tempdir().unwrap();
        let project_directory = parent.path().join("arm");
        let created = ProjectRepository::create(
            &project_directory,
            "arm",
            &ProjectTransactionAuthor::the_runtime(),
        )
        .unwrap();
        let project = created.project_file().project;
        drop(created);
        let open = ProjectRepositoriesOpenInThisRuntime::default();
        let _held_before_the_open = open.watch_the_files_of(project);
        let _held_after_the_open = {
            open.the_project_repository_at(&project_directory).unwrap();
            open.watch_the_files_of(project)
        };
        let mut change_feed = open.subscribe_to_the_change_feed();
        let next_announced =
            |change_feed: &mut broadcast::Receiver<ProjectChangeFeedAnnouncement>,
             within: std::time::Duration| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .unwrap()
                    .block_on(async { tokio::time::timeout(within, change_feed.recv()).await })
            };

        std::fs::write(project_directory.join("blur.py"), b"x = 1").unwrap();
        let announced = next_announced(&mut change_feed, std::time::Duration::from_secs(5))
            .expect("the save is announced")
            .unwrap();
        assert_eq!(announced.project, project);
        assert_eq!(
            announced.change,
            ProjectChangeOnTheFeed::FilesChanged(vec!["blur.py".to_owned()])
        );

        open.close_the_project_repository_at(&project_directory);
        std::fs::write(project_directory.join("blur.py"), b"x = 2").unwrap();
        assert!(
            next_announced(&mut change_feed, PROJECT_FILE_CHANGES_GATHERED_FOR * 5).is_err(),
            "a closed project's folder is not watched"
        );
    }

    #[test]
    fn a_directory_with_no_project_file_is_refused_and_not_held() {
        let parent = tempfile::tempdir().unwrap();
        let open = ProjectRepositoriesOpenInThisRuntime::default();
        let refusal = open.the_project_repository_at(parent.path()).err().unwrap();
        assert!(matches!(
            refusal,
            ProjectRepositoryRefusal::NotAProject { .. }
        ));
        assert!(
            open.project_repository_by_resolved_directory
                .lock()
                .is_empty()
        );
        let refusal = open
            .the_project_repository_at(Path::new("relative/arm"))
            .err()
            .unwrap();
        assert!(matches!(
            refusal,
            ProjectRepositoryRefusal::ProjectDirectoryNotAbsolute(_)
        ));
    }
}
