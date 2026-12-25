// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The projects a runtime records in its state directory: one record per
//! project, named by its id and written whole or not at all, changed only
//! through one read-edit-write at a time, and the project actions queued on it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::moved_or_removed_once_no_program_holds_it::remove_a_file_once_no_program_holds_it;
use streamlib_runtime_client_contract::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;
use streamlib_runtime_client_contract::owner_only_file_written_whole::write_an_owner_only_file_whole;

use crate::core::graph::is_in_exposed_name_cast_form;
use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

use super::project_condition::ProjectFailure;
use crate::core::runtime::{OpenProjectListingState, ProjectEnvironment, ProjectLocation};
use crate::core::{Error, Result};

/// The schema version of a project record this runtime writes and reads.
pub const PROJECT_RECORD_SCHEMA_VERSION: u32 = 10;

/// Fields a record of this schema may carry from an earlier runtime, which held a project paused
/// or stopped: each is removed before the record is checked against its fields, so the record
/// reads back running.
const RETIRED_PLAYBACK_FIELDS: [&str; 2] = ["paused", "stopped"];

/// The kind a pending stop an earlier runtime queued carries on a record: it is taken off before
/// the record is read, since a comp is stopped only by its project's close.
const RETIRED_PENDING_STOP_KIND: &str = "stop";

/// The failure kind an earlier runtime gave every refused start, before each cause had its own:
/// the failure is forgotten as the record is read, so the project starts and a refusal names its
/// own cause.
const RETIRED_START_REFUSED_KIND: &str = "start_refused";

/// The extension every project record's file name carries.
const PROJECT_RECORD_FILE_EXTENSION: &str = "json";

/// What a recorded project's failure is, as its record keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFailureKind {
    /// Its project's venv was not made.
    ProjectVenvNotMade,
    /// Its code gave no graph, or its load was refused.
    LoadRefused,
    /// Its start was refused: its shutdown had been requested.
    ProjectShuttingDown,
    /// Its start was refused: its caller held graph edits of it open.
    GraphEditsHeldOpen,
    /// Its start was refused: the engine could not give it its GPU context.
    GpuContextNotMade,
    /// Its start was refused, or it was shut down: the process's GPU is lost.
    GpuLost,
    /// Its start was refused: it names a clock this runtime does not run.
    ProjectClockNotRunnable,
    /// Its start was refused: the board it publishes its clock on could not be made.
    ProjectClockBoardNotMade,
    /// Its start was refused: the commit compiling its graph failed.
    GraphCompileFailed,
    /// Its start was refused: the coordinator stepping its clock did not start.
    StepCoordinatorNotStarted,
    /// A node of a type its node code did not describe is held as a placeholder.
    NodeTypeNotDescribed,
    /// A link its graph's validation refused is held as drawn.
    LinkRefused,
    /// It was implicated in too many of the runtime's crashes in a row.
    KeepsCrashingTheRuntime,
}

impl ProjectFailureKind {
    /// The diagnostic kind a failure of this kind is answered as.
    pub fn on_the_wire(self) -> DiagnosticKindOnTheWire {
        match self {
            Self::ProjectVenvNotMade => DiagnosticKindOnTheWire::ProjectVenvNotMade,
            Self::LoadRefused => DiagnosticKindOnTheWire::LoadRefused,
            Self::ProjectShuttingDown => DiagnosticKindOnTheWire::ProjectShuttingDown,
            Self::GraphEditsHeldOpen => DiagnosticKindOnTheWire::GraphEditsHeldOpen,
            Self::GpuContextNotMade => DiagnosticKindOnTheWire::GpuContextNotMade,
            Self::GpuLost => DiagnosticKindOnTheWire::GpuLost,
            Self::ProjectClockNotRunnable => DiagnosticKindOnTheWire::ProjectClockNotRunnable,
            Self::ProjectClockBoardNotMade => DiagnosticKindOnTheWire::ProjectClockBoardNotMade,
            Self::GraphCompileFailed => DiagnosticKindOnTheWire::GraphCompileFailed,
            Self::StepCoordinatorNotStarted => DiagnosticKindOnTheWire::StepCoordinatorNotStarted,
            Self::NodeTypeNotDescribed => DiagnosticKindOnTheWire::NodeTypeNotDescribed,
            Self::LinkRefused => DiagnosticKindOnTheWire::LinkRefused,
            Self::KeepsCrashingTheRuntime => DiagnosticKindOnTheWire::KeepsCrashingTheRuntime,
        }
    }

    /// Whether it is a refused start of a project that stays loaded, which the runtime starts
    /// again by itself. A project whose shutdown was requested ends instead, so its refused start
    /// is not one. A clock this runtime does not run is fixed in the project's code, so its
    /// diagnostic says to fix the code, and the start again its edit brings picks the fix up. A
    /// project the lost GPU refused is started again by the next runtime alone, as
    /// [`Self::is_a_refused_start_this_runtime_makes_again`] tells.
    pub fn is_a_refused_start_the_runtime_makes_again(self) -> bool {
        match self {
            Self::GraphEditsHeldOpen
            | Self::GpuContextNotMade
            | Self::GpuLost
            | Self::ProjectClockNotRunnable
            | Self::ProjectClockBoardNotMade
            | Self::GraphCompileFailed
            | Self::StepCoordinatorNotStarted => true,
            Self::ProjectVenvNotMade
            | Self::LoadRefused
            | Self::ProjectShuttingDown
            | Self::NodeTypeNotDescribed
            | Self::LinkRefused
            | Self::KeepsCrashingTheRuntime => false,
        }
    }

    /// Whether it is a refused start this runtime makes again while it runs. The lost GPU refuses
    /// every start of the runtime that lost it, so the next runtime makes that one again.
    pub fn is_a_refused_start_this_runtime_makes_again(self) -> bool {
        self.is_a_refused_start_the_runtime_makes_again() && self != Self::GpuLost
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectRecord {
    /// [`PROJECT_RECORD_SCHEMA_VERSION`] for a record this runtime wrote.
    pub schema_version: u32,
    /// The project id it was first recorded under, which its file is named after.
    pub project_id: String,
    /// Its project and comp asset, and where the project sat at its last load.
    pub location: ProjectLocation,
    /// The project's venv interpreter, as it was spelled at the load.
    pub interpreter: PathBuf,
    /// Whether its project is closed, so a restart leaves it unloaded.
    pub closed: bool,
    /// Why the comp is failed, so the runtime's start holds it from its document until an
    /// `open_project` or `reload_project` retries it — unless its start was refused, which the
    /// runtime makes again by itself; `None` when it is not failed.
    pub failed_because: Option<String>,
    /// What its failure is, while it is failed; `None` on a failure recorded before the runtime
    /// typed them, which reads as [`ProjectFailureKind::LoadRefused`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed_as: Option<ProjectFailureKind>,
    /// How many of the runtime's crashes in a row, the last included, the
    /// project was implicated in.
    pub runtime_crashes_in_a_row_implicating_it: u32,
    /// The close and remove actions queued on the project and not yet
    /// finished, in queue order; each is finalized only by its own action.
    #[serde(default)]
    pub pending_project_actions: Vec<PendingProjectActionOnTheRecord>,
    /// Whether its project time is held, so every load of it, the runtime's next start's
    /// included, runs it held.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_time_held: bool,
}

/// A project action queued on a record, which the runtime's start finishes when
/// a crash left it unfinished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingProjectActionOnTheRecord {
    /// The action's id.
    pub action_id: String,
    /// What the action does to the record once it runs.
    pub kind: PendingProjectActionKind,
}

/// What a pending project action does to its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingProjectActionKind {
    /// Records the project's project closed.
    Close,
    /// Forgets the record.
    Remove,
}

impl ProjectRecord {
    /// A record of the project at `location` under `project_id`, running from
    /// `project_environment`, neither closed nor failed, and implicated in no crash.
    pub fn of_a_running_project(
        project_id: String,
        location: ProjectLocation,
        project_environment: &ProjectEnvironment,
    ) -> Self {
        Self {
            schema_version: PROJECT_RECORD_SCHEMA_VERSION,
            project_id,
            location,
            interpreter: project_environment.interpreter.clone(),
            closed: false,
            failed_because: None,
            failed_as: None,
            runtime_crashes_in_a_row_implicating_it: 0,
            pending_project_actions: Vec::new(),
            project_time_held: false,
        }
    }

    /// Record the project failed as `kind`, in the runtime's `words`.
    pub fn fail_as(&mut self, kind: ProjectFailureKind, words: String) {
        self.failed_because = Some(words);
        self.failed_as = Some(kind);
    }

    /// Record the project's start refused as `kind`, in `words`, unless the project ended with its
    /// record already failed, whose failure it keeps.
    pub fn record_its_refused_start(
        &mut self,
        kind: ProjectFailureKind,
        words: String,
        project_ended: bool,
    ) {
        if !(project_ended && self.is_failed()) {
            self.fail_as(kind, words);
        }
    }

    /// The project's failure, of the project as a whole, while it is failed.
    pub fn failure(&self) -> Option<ProjectFailure> {
        self.failed_because.as_ref().map(|words| {
            ProjectFailure::of_the_project(
                self.failed_as.unwrap_or(ProjectFailureKind::LoadRefused),
                words.clone(),
            )
        })
    }

    /// Record the project failed for `failure`.
    pub fn record_the_failure(&mut self, failure: ProjectFailure) {
        self.fail_as(failure.kind, failure.words);
    }

    /// Whether the project is failed.
    pub fn is_failed(&self) -> bool {
        self.failed_because.is_some()
    }

    /// Whether the comp's failure holds it from its document, nothing running: it is failed,
    /// and not by a refused start the runtime makes again.
    pub fn is_held_from_its_document_by_its_failure(&self) -> bool {
        self.is_failed() && !self.starts_again_by_itself()
    }

    /// Whether the runtime starts the project again by itself: it waits to start again, and is not
    /// closed once its pending actions run, nor being removed.
    pub fn starts_again_by_itself(&self) -> bool {
        self.waits_to_start_again()
            && !self.is_closed_once_its_pending_project_actions_run()
            && !self
                .pending_project_actions
                .iter()
                .any(|pending| pending.kind == PendingProjectActionKind::Remove)
    }

    /// Whether the project waits for the runtime to start it again, a queued close or removal
    /// aside, which may yet be canceled: its start was refused, of a kind the runtime makes
    /// again, and its project is open.
    pub fn waits_to_start_again(&self) -> bool {
        self.is_failed()
            && self
                .failed_as
                .is_some_and(ProjectFailureKind::is_a_refused_start_the_runtime_makes_again)
            && !self.closed
    }

    /// Forget the project's failure when it is a refused start the runtime makes again, its
    /// start having landed, leaving any other failure and its crash count as they are.
    pub fn forget_its_refused_start(&mut self) {
        if self
            .failed_as
            .is_some_and(ProjectFailureKind::is_a_refused_start_the_runtime_makes_again)
        {
            self.failed_because = None;
            self.failed_as = None;
        }
    }

    /// Whether the comp is failed because its project's `.venv` was not made.
    pub fn is_failed_as_its_venv_was_not_made(&self) -> bool {
        self.is_failed() && self.failed_as == Some(ProjectFailureKind::ProjectVenvNotMade)
    }

    /// Forget the comp's failure when it is failed because its project's `.venv` was not
    /// made, leaving any other failure as it is.
    pub fn forget_a_failure_of_its_venv(&mut self) {
        if self.is_failed_as_its_venv_was_not_made() {
            self.failed_because = None;
            self.failed_as = None;
        }
    }

    /// Whether the project, failed for crashing the runtime, crashed it again held from its
    /// document with none of its node code read, so a start loads none of it.
    pub fn crashed_the_runtime_even_held_from_its_document(&self) -> bool {
        self.is_failed_for_crashing_the_runtime()
            && self.runtime_crashes_in_a_row_implicating_it
                > crate::core::runtime::RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT
    }

    /// Whether the project is failed for crashing the runtime, so a start reads none of its
    /// node code.
    pub fn is_failed_for_crashing_the_runtime(&self) -> bool {
        self.is_failed()
            && self.runtime_crashes_in_a_row_implicating_it
                >= crate::core::runtime::RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT
    }

    /// The state the project is listed in while it is not loaded: failed
    /// before closed, and running otherwise.
    pub fn listing_state(&self) -> OpenProjectListingState {
        if self.is_failed() {
            OpenProjectListingState::Failed
        } else if self.closed {
            OpenProjectListingState::Closed
        } else {
            OpenProjectListingState::Running
        }
    }

    /// Record the project open and running, not failed, its crash count reset;
    /// `false` when it already was.
    pub fn mark_running_resetting_its_crash_count(&mut self) -> bool {
        let changed =
            self.closed || self.is_failed() || self.runtime_crashes_in_a_row_implicating_it != 0;
        self.closed = false;
        self.failed_because = None;
        self.failed_as = None;
        self.runtime_crashes_in_a_row_implicating_it = 0;
        changed
    }

    /// The environment the project's interpreters start in.
    pub fn project_environment(&self) -> ProjectEnvironment {
        ProjectEnvironment {
            project_directory: self.location.project_directory.clone(),
            interpreter: self.interpreter.clone(),
        }
    }

    /// Record the project's project closed.
    pub fn mark_closed(&mut self) {
        self.closed = true;
    }

    /// Whether the project's project is closed once its pending closes have run.
    pub fn is_closed_once_its_pending_project_actions_run(&self) -> bool {
        self.closed
            || self
                .pending_project_actions
                .iter()
                .any(|pending| pending.kind == PendingProjectActionKind::Close)
    }

    /// Queue the pending action `action_id` of `kind` on the record.
    pub fn queue_the_pending_project_action(
        &mut self,
        action_id: &str,
        kind: PendingProjectActionKind,
    ) {
        self.pending_project_actions
            .push(PendingProjectActionOnTheRecord {
                action_id: action_id.to_string(),
                kind,
            });
    }

    /// Take the pending action `action_id` off the record, its action having
    /// finished it.
    pub fn finish_the_pending_project_action(&mut self, action_id: &str) {
        self.pending_project_actions
            .retain(|pending| pending.action_id != action_id);
    }

    /// Take the record's attributes from `current`, the record as it is on
    /// disk: the pending actions and whether its project time is held, which a load does not
    /// change.
    pub fn keep_the_attributes_of(&mut self, current: &ProjectRecord) {
        self.pending_project_actions = current.pending_project_actions.clone();
        self.project_time_held = current.project_time_held;
    }
}

/// A record an earlier runtime wrote under an earlier schema, which this
/// runtime lists failed and never loads: it stays, keyed by its file name,
/// until it is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecordOfAnEarlierRuntime {
    /// The record's file name without its extension, which names it.
    pub project_id: String,
    /// The schema version it was written under.
    pub schema_version: u64,
    /// The project directory it records, when it records one.
    pub project_directory: Option<PathBuf>,
}

impl ProjectRecordOfAnEarlierRuntime {
    /// Why the record is listed failed, and how to run its project again.
    pub fn failed_because(&self) -> String {
        let run_it_again = match &self.project_directory {
            Some(project_directory) => {
                format!(
                    "run it again with `tatolab open` in {}",
                    project_directory.display()
                )
            }
            None => "run it again with `tatolab open` in its project".to_string(),
        };
        format!(
            "an earlier runtime recorded it, under record schema {}, and this runtime does not \
             load it; {run_it_again}, and `tatolab rm {}` forgets this record",
            self.schema_version, self.project_id
        )
    }
}

/// One file of the state directory's `projects/`, read.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectRecordAsRead {
    /// A record this runtime writes.
    Current(ProjectRecord),
    /// A record an earlier runtime wrote, listed failed.
    RecordedByAnEarlierRuntime(ProjectRecordOfAnEarlierRuntime),
}

impl ProjectRecordAsRead {
    /// The id the record is keyed by.
    pub fn project_id(&self) -> &str {
        match self {
            Self::Current(record) => &record.project_id,
            Self::RecordedByAnEarlierRuntime(earlier) => &earlier.project_id,
        }
    }
}

/// A project record that could not be read, by the path it sits at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecordReadFailure {
    /// The record's file, or the projects directory when no record file is reached.
    pub path: PathBuf,
    /// Why it could not be read.
    pub reason: String,
}

impl std::fmt::Display for ProjectRecordReadFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the project record {} cannot be read: {}",
            self.path.display(),
            self.reason
        )
    }
}

impl From<ProjectRecordReadFailure> for Error {
    fn from(unreadable: ProjectRecordReadFailure) -> Self {
        Error::Runtime(unreadable.to_string())
    }
}

/// The project records in a state directory's `projects/`, one `<project id>.json`
/// per project.
#[derive(Debug, Clone)]
pub struct ProjectRecordsInTheStateDirectory {
    projects_directory: PathBuf,
    one_record_change_at_a_time: Arc<Mutex<()>>,
}

impl ProjectRecordsInTheStateDirectory {
    /// The records in `projects_directory`, created owner-only when it is
    /// absent; a path there that is not a directory is refused by name.
    pub fn open(projects_directory: &Path) -> Result<Self> {
        create_an_owner_only_directory_and_its_missing_parents(projects_directory).map_err(
            |cannot_create| {
                Error::Configuration(format!(
                    "the projects directory {} cannot be opened: {cannot_create}",
                    projects_directory.display()
                ))
            },
        )?;
        Ok(Self {
            projects_directory: projects_directory.to_path_buf(),
            one_record_change_at_a_time: Arc::new(Mutex::new(())),
        })
    }

    /// The directory the records sit in.
    pub fn projects_directory(&self) -> &Path {
        &self.projects_directory
    }

    /// The file the record of `project_id` sits at, `<project id>.json`; `None`
    /// when `project_id` is not in the cast form every id takes, so it names
    /// no record.
    pub fn record_path_of(&self, project_id: &str) -> Option<PathBuf> {
        is_in_exposed_name_cast_form(project_id).then(|| {
            self.projects_directory
                .join(format!("{project_id}.{PROJECT_RECORD_FILE_EXTENSION}"))
        })
    }

    /// Change the record of `project_id` with `edit`, read and written under
    /// one lock so no other change is lost: `edit` is handed the record — `None`
    /// when there is none, or an earlier runtime wrote it — and what it leaves
    /// is written whole, or the record forgotten when it leaves `None`. A
    /// record that cannot be read is refused naming its path.
    pub fn update<EditAnswer>(
        &self,
        project_id: &str,
        edit: impl FnOnce(&mut Option<ProjectRecord>) -> EditAnswer,
    ) -> Result<EditAnswer> {
        let _one_record_change_at_a_time = self.one_record_change_at_a_time.lock();
        let read = self.read(project_id)?;
        let a_record_was_there = read.is_some();
        let mut record = match read {
            Some(ProjectRecordAsRead::Current(record)) => Some(record),
            Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(_)) | None => None,
        };
        let before = record.clone();
        let answer = edit(&mut record);
        match record {
            Some(record) if Some(&record) != before.as_ref() => self.write_whole(&record)?,
            Some(_) => {}
            None if a_record_was_there && before.is_some() => {
                self.remove_the_record_file(project_id)?;
            }
            None => {}
        }
        Ok(answer)
    }

    /// Change the record of `project_id` with `edit` when there is one, and
    /// answer it as written; `None` when there is none.
    pub fn change_the_record(
        &self,
        project_id: &str,
        edit: impl FnOnce(&mut ProjectRecord),
    ) -> Result<Option<ProjectRecord>> {
        self.update(project_id, |record| {
            record.as_mut().map(|record| {
                edit(record);
                record.clone()
            })
        })
    }

    /// Write `record` whole as a load recorded it, its attributes — display
    /// name, rulings and pending actions — kept from the record on disk, and
    /// answer it as written.
    pub fn write_the_record_a_load_made(&self, mut record: ProjectRecord) -> Result<ProjectRecord> {
        let project_id = record.project_id.clone();
        self.update(&project_id, |current| {
            if let Some(current) = current.as_ref() {
                record.keep_the_attributes_of(current);
            }
            *current = Some(record.clone());
            record
        })
    }

    /// Write `record` whole or not at all, owner-only, replacing what is on
    /// disk under the record lock.
    pub fn write(&self, record: &ProjectRecord) -> Result<()> {
        let _one_record_change_at_a_time = self.one_record_change_at_a_time.lock();
        self.write_whole(record)
    }

    fn write_whole(&self, record: &ProjectRecord) -> Result<()> {
        let refuse = |what_failed: String| {
            Error::Runtime(format!(
                "the record of the project `{}` was not written to {}: {what_failed}",
                record.project_id,
                self.projects_directory.display()
            ))
        };
        let record_path = self.record_path_of(&record.project_id).ok_or_else(|| {
            refuse(format!(
                "`{}` is not a project id, so it names no record file",
                record.project_id
            ))
        })?;
        let mut record_json = serde_json::to_vec_pretty(record)
            .map_err(|cannot_serialize| refuse(cannot_serialize.to_string()))?;
        record_json.push(b'\n');

        write_an_owner_only_file_whole(&record_path, &record_json)
            .map_err(|write_failure| refuse(write_failure.to_string()))?;
        Ok(())
    }

    /// The record of `project_id`, `None` when there is none; a record that
    /// cannot be read is refused naming its path.
    pub fn read(
        &self,
        project_id: &str,
    ) -> std::result::Result<Option<ProjectRecordAsRead>, ProjectRecordReadFailure> {
        let Some(record_path) = self.record_path_of(project_id) else {
            return Ok(None);
        };
        match std::fs::read(&record_path) {
            Ok(record_bytes) => read_a_project_record(&record_path, &record_bytes).map(Some),
            Err(not_read) if not_read.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(not_read) => Err(ProjectRecordReadFailure {
                path: record_path,
                reason: not_read.to_string(),
            }),
        }
    }

    /// Every record in the directory, ordered by file name; each that cannot
    /// be read — malformed, or of a later schema version — is reported by its
    /// path and the rest are still read.
    pub fn read_every(
        &self,
    ) -> Vec<std::result::Result<ProjectRecordAsRead, ProjectRecordReadFailure>> {
        let directory_entries = match std::fs::read_dir(&self.projects_directory) {
            Ok(directory_entries) => directory_entries,
            Err(not_listed) => {
                return vec![Err(ProjectRecordReadFailure {
                    path: self.projects_directory.clone(),
                    reason: format!("the directory cannot be listed: {not_listed}"),
                })];
            }
        };
        let mut record_paths: Vec<PathBuf> = directory_entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| is_a_project_record_file_name(path))
            .collect();
        record_paths.sort();
        record_paths
            .into_iter()
            .map(|record_path| match std::fs::read(&record_path) {
                Ok(record_bytes) => read_a_project_record(&record_path, &record_bytes),
                Err(not_read) => Err(ProjectRecordReadFailure {
                    path: record_path,
                    reason: not_read.to_string(),
                }),
            })
            .collect()
    }

    /// Remove the record of `project_id` — one an earlier runtime wrote
    /// included — under the record lock; `false` when there was none.
    pub fn remove(&self, project_id: &str) -> Result<bool> {
        let _one_record_change_at_a_time = self.one_record_change_at_a_time.lock();
        self.remove_the_record_file(project_id)
    }

    fn remove_the_record_file(&self, project_id: &str) -> Result<bool> {
        let Some(record_path) = self.record_path_of(project_id) else {
            return Ok(false);
        };
        match remove_a_file_once_no_program_holds_it(&record_path) {
            Ok(()) => {
                self.sync_the_projects_directory();
                Ok(true)
            }
            Err(not_removed) if not_removed.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(not_removed) => Err(Error::Runtime(format!(
                "the project record {} was not removed: {not_removed}",
                record_path.display()
            ))),
        }
    }

    /// Sync the records' directory, best effort, so a rename or a removal in
    /// it reaches the disk.
    fn sync_the_projects_directory(&self) {
        if let Ok(directory) = std::fs::File::open(&self.projects_directory) {
            let _ = directory.sync_all();
        }
    }
}

/// Whether `path` names a record: `<project id>.json`. A project id may begin
/// with `.`, and a whole-file write's temporary ends in `.tmp`, so the
/// extension alone tells them apart.
fn is_a_project_record_file_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == PROJECT_RECORD_FILE_EXTENSION)
}

/// Take off `record_fields` what an earlier runtime recorded of a project paused, stopped or
/// refused a start of no kind of its own, so the record reads back running: the retired playback
/// fields, each pending stop, and a failure of the retired kind with its words.
fn forget_what_an_earlier_runtime_recorded_that_this_one_does_not(
    record_fields: &mut serde_json::Map<String, serde_json::Value>,
) {
    for retired_field in RETIRED_PLAYBACK_FIELDS {
        record_fields.remove(retired_field);
    }
    if let Some(serde_json::Value::Array(pending_project_actions)) =
        record_fields.get_mut("pending_project_actions")
    {
        pending_project_actions.retain(|pending| {
            pending.get("kind").and_then(serde_json::Value::as_str)
                != Some(RETIRED_PENDING_STOP_KIND)
        });
    }
    if record_fields
        .get("failed_as")
        .and_then(serde_json::Value::as_str)
        == Some(RETIRED_START_REFUSED_KIND)
    {
        record_fields.remove("failed_as");
        record_fields.insert("failed_because".to_string(), serde_json::Value::Null);
    }
}

/// Read one record from `record_bytes`: a record of an earlier schema version
/// is read as one an earlier runtime wrote, keyed by its file name, and one of
/// a later version is refused by that version before its fields are read.
fn read_a_project_record(
    record_path: &Path,
    record_bytes: &[u8],
) -> std::result::Result<ProjectRecordAsRead, ProjectRecordReadFailure> {
    let failure = |reason: String| ProjectRecordReadFailure {
        path: record_path.to_path_buf(),
        reason,
    };
    let mut record_document: serde_json::Value = serde_json::from_slice(record_bytes)
        .map_err(|not_json| failure(format!("it is not JSON: {not_json}")))?;
    let record_file_stem = record_path
        .file_stem()
        .map(|file_stem| file_stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let current_version = u64::from(PROJECT_RECORD_SCHEMA_VERSION);
    match record_document
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
    {
        Some(version) if version == current_version => {}
        Some(earlier_version) if earlier_version < current_version => {
            return Ok(ProjectRecordAsRead::RecordedByAnEarlierRuntime(
                ProjectRecordOfAnEarlierRuntime {
                    project_id: record_file_stem,
                    schema_version: earlier_version,
                    project_directory: record_document
                        .pointer("/location/project_directory")
                        .or_else(|| record_document.get("project_directory"))
                        .and_then(serde_json::Value::as_str)
                        .map(PathBuf::from),
                },
            ));
        }
        Some(later_version) => {
            return Err(failure(format!(
                "it is a record of schema version {later_version}, and this runtime reads \
                 version {PROJECT_RECORD_SCHEMA_VERSION}"
            )));
        }
        None => {
            return Err(failure(
                "it carries no `schema_version`, so it is not a project record".to_string(),
            ));
        }
    }
    if let Some(record_fields) = record_document.as_object_mut() {
        forget_what_an_earlier_runtime_recorded_that_this_one_does_not(record_fields);
    }
    let mut record = ProjectRecord::deserialize(&record_document)
        .map_err(|not_a_record| failure(format!("it is not a project record: {not_a_record}")))?;
    record.schema_version = PROJECT_RECORD_SCHEMA_VERSION;
    let recorded_project_id = &record.project_id;
    if *recorded_project_id != record_file_stem {
        return Err(failure(format!(
            "it records the project `{recorded_project_id}`, whose record is \
             `{recorded_project_id}.{PROJECT_RECORD_FILE_EXTENSION}` and not this file, so no \
             project action on `{record_file_stem}` reaches it; rename it or remove it"
        )));
    }
    Ok(ProjectRecordAsRead::Current(record))
}

#[cfg(test)]
mod tests;
