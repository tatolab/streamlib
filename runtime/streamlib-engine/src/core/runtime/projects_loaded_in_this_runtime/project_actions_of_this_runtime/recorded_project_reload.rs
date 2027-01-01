// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::project_venv_actions::the_project_directory_whose_venv_holds;
use super::*;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

impl Runner {
    /// Finish, in order, every pending project action a crash left on a
    /// record — a close recorded closed, a removal forgotten — before the runtime
    /// counts its previous run's end and serves any call.
    pub fn finish_the_pending_project_actions_a_crash_left(&self) {
        if let Some(project_records) = self.project_records() {
            finish_the_pending_project_actions_a_crash_left_on_the_records(project_records);
        }
    }

    /// Record closed every comp an earlier run left open, in place of re-loading its
    /// project, as a runtime an app runs as its child does at its start: the app opens each
    /// project again as one of its windows shows it. Answers the ids of the comps recorded
    /// closed; a record an earlier runtime wrote, one that cannot be read and one that cannot
    /// be written are logged and left in place.
    pub fn close_every_project_left_open_at_the_start(&self) -> Vec<String> {
        let Some(project_records) = self.project_records() else {
            return Vec::new();
        };
        let mut closed = Vec::new();
        for read in project_records.read_every() {
            let record = match read {
                Ok(ProjectRecordAsRead::Current(record)) if !record.closed => record,
                Ok(_) => continue,
                Err(unreadable) => {
                    tracing::error!("{unreadable}; it is skipped and left in place");
                    continue;
                }
            };
            match project_records.change_the_record(&record.project_id, ProjectRecord::mark_closed)
            {
                Ok(_) => {
                    tracing::info!(
                        "the project `{}` is recorded closed with its project, as the runtime \
                         starts for an app that opens it",
                        record.project_id
                    );
                    closed.push(record.project_id);
                }
                Err(not_written) => tracing::error!(
                    "the project `{}` was not recorded closed, so it stays open: {not_written}",
                    record.project_id
                ),
            }
        }
        closed
    }

    /// Queue one re-load per project holding a record not closed, as a runtime does at its
    /// start, and answer the actions. Each loads only those records of its project, a failed
    /// one held from its document; a record failed for crashing the runtime, one an
    /// earlier runtime wrote and one that cannot be read are logged and left in place.
    pub fn queue_the_reload_of_every_project_at_the_start(&self) -> Vec<ProjectActionQueued> {
        let Some(project_records) = self.project_records() else {
            return Vec::new();
        };
        let mut comps_of_each_project: Vec<(PathBuf, Vec<CompOfAProjectAction>)> = Vec::new();
        for read in project_records.read_every() {
            let record = match read {
                Ok(ProjectRecordAsRead::Current(record)) => record,
                Ok(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => {
                    tracing::warn!(
                        "the project `{}` is failed, so it is not re-loaded: {}",
                        earlier.project_id,
                        earlier.failed_because()
                    );
                    continue;
                }
                Err(unreadable) => {
                    tracing::error!("{unreadable}; it is skipped and left in place");
                    continue;
                }
            };
            if record.closed {
                tracing::info!(
                    "the project `{}` is closed with its project, so it is not re-loaded",
                    record.project_id
                );
                continue;
            }
            let project_directory = resolve_every_link_in(&record.location.project_directory)
                .unwrap_or_else(|_| record.location.project_directory.clone());
            let comp = CompOfAProjectAction {
                display_name: the_display_name_of_the_comp_at(&record.location, &record.project_id),
                project_id: record.project_id,
                project_location: Some(record.location),
                state: None,
            };
            match comps_of_each_project
                .iter_mut()
                .find(|(project, _)| *project == project_directory)
            {
                Some((_, comps)) => comps.push(comp),
                None => comps_of_each_project.push((project_directory, vec![comp])),
            }
        }
        comps_of_each_project
            .into_iter()
            .map(|(project_directory, comps)| {
                let action_id = self.next_project_action_id();
                let project_ids: Vec<String> =
                    comps.iter().map(|comp| comp.project_id.clone()).collect();
                let action = ProjectLifecycleAction {
                    action_id: action_id.clone(),
                    project_directory,
                    kind: ProjectLifecycleActionKind::ReloadAtStart,
                    state: ProjectLifecycleActionState::Queued,
                    step: None,
                    venv_sync: None,
                    comps,
                    failed_because: None,
                };
                self.project_actions
                    .project_action_queue_of_each_project
                    .queue_the_project_action(
                        action,
                        Box::new(move |runner: &Runner| {
                            runner.reload_the_records_for_its_project_action(
                                &action_id,
                                &project_ids,
                            );
                        }),
                        &self.tokio_handle(),
                    )
            })
            .collect()
    }

    /// Run the re-load at the start the project action `action_id` queued of
    /// the records `project_ids`, and finish the action done with each
    /// project's state; a project left unloaded but not recorded failed — an
    /// engine refusal or an interrupt, re-loaded at the next start — keeps
    /// no state.
    pub(super) fn reload_the_records_for_its_project_action(
        &self,
        action_id: &str,
        project_ids: &[String],
    ) {
        let progress = self.progress_of_the_project_action(action_id);
        progress.is_on(ProjectLifecycleActionStep::Starting);
        let Some(project_records) = self.project_records() else {
            progress.finish(Ok(Vec::new()));
            return;
        };
        let listed = project_ids
            .iter()
            .filter_map(|project_id| project_records.read(project_id).transpose())
            .collect();
        let reloads = self.reload_each_recorded_project_listed(project_records, listed, &|| {
            progress.is_interrupted()
        });
        let states = reloads
            .iter()
            .filter_map(|reload| match reload {
                ProjectReloadAtTheStart::Reloaded { project_id } => {
                    Some((project_id.clone(), OpenProjectListingState::Running))
                }
                ProjectReloadAtTheStart::HeldFromItsDocument { project_id } => {
                    Some((project_id.clone(), OpenProjectListingState::Failed))
                }
                ProjectReloadAtTheStart::NotReloaded { project_id, .. } => self
                    .current_project_record_of_the_id(project_id)
                    .ok()
                    .flatten()
                    .is_some_and(|record| record.is_failed())
                    .then(|| (project_id.clone(), OpenProjectListingState::Failed)),
                ProjectReloadAtTheStart::SkippedAsFailed { project_id, .. } => {
                    Some((project_id.clone(), OpenProjectListingState::Failed))
                }
                ProjectReloadAtTheStart::RecordUnreadable(_) => None,
            })
            .collect();
        progress.finish(Ok(states));
    }

    /// Re-load each record of `listed` from its comp asset's graph document as it is on
    /// disk. The local API serves while this runs, so each record is read again under the
    /// one-action lock and loaded from that read: a project closed or removed since the
    /// listing stays unloaded, and one loaded since is left as it is. A document that gives
    /// no graph records its comp failed. Once `is_interrupted`, the comp being re-loaded
    /// and every one after it stay unloaded and are re-loaded at the runtime's next start. A
    /// venv is never made under the lock: a record that was closed at the first read and is not
    /// at the second is read again once its venv is made.
    pub(super) fn reload_each_recorded_project_listed(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        listed: Vec<std::result::Result<ProjectRecordAsRead, ProjectRecordReadFailure>>,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Vec<ProjectReloadAtTheStart> {
        let mut reloads = Vec::new();
        let mut listed = std::collections::VecDeque::from(listed);
        while let Some(listed_record) = listed.pop_front() {
            if is_interrupted() {
                break;
            }
            let project_id = match listed_record {
                Ok(listed_record) => listed_record.project_id().to_string(),
                Err(unreadable) => {
                    tracing::error!("{unreadable}; it is skipped and left in place");
                    reloads.push(ProjectReloadAtTheStart::RecordUnreadable(unreadable));
                    continue;
                }
            };
            let venv_made_outside_the_lock = match project_records.read(&project_id) {
                Ok(Some(ProjectRecordAsRead::Current(record)))
                    if !record.closed && record.is_failed_for_crashing_the_runtime() =>
                {
                    Some(Ok(()))
                }
                Ok(Some(ProjectRecordAsRead::Current(record))) if !record.closed => {
                    Some(self.make_the_venv_of_a_recorded_project(&record, is_interrupted))
                }
                _ => None,
            };
            let one_project_action_at_a_time =
                self.project_actions.one_project_action_at_a_time.lock();
            let record = match project_records.read(&project_id) {
                Ok(Some(ProjectRecordAsRead::Current(record))) => record,
                Ok(Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier))) => {
                    let failed_because = earlier.failed_because();
                    tracing::warn!(
                        "the project `{project_id}` is failed, so it is not re-loaded: \
                         {failed_because}"
                    );
                    reloads.push(ProjectReloadAtTheStart::SkippedAsFailed {
                        project_id,
                        failed_because,
                    });
                    continue;
                }
                Ok(None) => {
                    tracing::info!(
                        "the project `{project_id}` was removed before its re-load, so it is not \
                         re-loaded"
                    );
                    continue;
                }
                Err(unreadable) => {
                    tracing::error!("{unreadable}; it is skipped and left in place");
                    reloads.push(ProjectReloadAtTheStart::RecordUnreadable(unreadable));
                    continue;
                }
            };
            if record.crashed_the_runtime_even_held_from_its_document()
                && let Some(failed_because) = record.failed_because.clone()
            {
                tracing::error!(
                    "the project `{project_id}` crashed the runtime even held from its document, \
                     so it is not loaded at the start: {failed_because}; `tatolab reload` \
                     retries it"
                );
                reloads.push(ProjectReloadAtTheStart::SkippedAsFailed {
                    project_id,
                    failed_because,
                });
                continue;
            }
            if record.closed {
                tracing::info!(
                    "the project `{project_id}` is closed with its project, so it is not re-loaded"
                );
                continue;
            }
            if self
                .loaded_project_of_the_id_when_loaded(&project_id)
                .is_some()
            {
                tracing::info!(
                    "the project `{project_id}` was loaded before its re-load reached it, so it \
                     is left as it is"
                );
                continue;
            }
            let Some(venv_made_outside_the_lock) = venv_made_outside_the_lock else {
                drop(one_project_action_at_a_time);
                listed.push_front(Ok(ProjectRecordAsRead::Current(record)));
                continue;
            };
            let record = if venv_made_outside_the_lock.is_ok()
                && record.is_failed_as_its_venv_was_not_made()
            {
                forget_the_venv_failure_of_a_record_whose_venv_is_now_made(project_records, record)
            } else {
                record
            };
            let held_by_its_failure = record.is_held_from_its_document_by_its_failure();
            let why_its_venv_was_not_made = match &venv_made_outside_the_lock {
                Err(venv_not_made) if !is_interrupted() => Some(format!(
                    "its `.venv` was not made as it re-loaded at the runtime's start: \
                     {venv_not_made}"
                )),
                _ => None,
            };
            let start_after_the_load = ProjectStartAfterItsLoad::held_when(
                held_by_its_failure || why_its_venv_was_not_made.is_some(),
            );
            let venv_made_outside_the_lock = match venv_made_outside_the_lock {
                Err(_) if why_its_venv_was_not_made.is_some() => Ok(()),
                made_or_interrupted => made_or_interrupted,
            };
            let reloaded = venv_made_outside_the_lock.and_then(|()| {
                let graph = the_graph_the_recorded_comp_holds(&record).map_err(Error::Runtime)?;
                let display_name =
                    the_display_name_of_the_comp_at(&record.location, &record.project_id);
                self.load_a_recorded_project_from_its_record(
                    &record,
                    &display_name,
                    &graph,
                    CaptureDeviceAccessPrompting::RefuseWhatWasNeverAskedFor,
                    start_after_the_load,
                    is_interrupted,
                )
            });
            match reloaded {
                Ok((comp, Some(start_refusal))) => {
                    let (ended, kind) = (comp.has_ended(), start_refusal.kind);
                    let then = if ended {
                        "ending it"
                    } else if kind.is_a_refused_start_this_runtime_makes_again() {
                        "holding it loaded and starting it again by itself"
                    } else if kind.is_a_refused_start_the_runtime_makes_again() {
                        "holding it loaded until the runtime is restarted"
                    } else {
                        "holding it from its document"
                    };
                    let failed_because = format!(
                        "its start at the runtime's start was refused, {then}: {start_refusal}"
                    );
                    tracing::error!("the project `{project_id}` is failed: {failed_because}");
                    // A start an interruption refused, ending the project, leaves its record
                    // as it was, and an ended project already failed keeps its failure.
                    if !(ended && is_interrupted())
                        && let Err(not_written) =
                            project_records.change_the_record(&project_id, |recorded| {
                                recorded.record_its_refused_start(
                                    start_refusal.kind,
                                    failed_because,
                                    ended,
                                );
                            })
                    {
                        tracing::error!(
                            "the project `{project_id}` was not recorded failed: {not_written}"
                        );
                    }
                    reloads.push(if ended {
                        ProjectReloadAtTheStart::NotReloaded {
                            project_id,
                            refusal: start_refusal.into(),
                        }
                    } else {
                        ProjectReloadAtTheStart::HeldFromItsDocument { project_id }
                    });
                }
                Ok((comp, None)) => {
                    let why_it_cannot_run = why_its_venv_was_not_made
                        .clone()
                        .map(|why| {
                            ProjectFailure::of_the_project(
                                ProjectFailureKind::ProjectVenvNotMade,
                                why,
                            )
                        })
                        .or_else(|| comp.why_its_graph_as_held_keeps_this_comp_from_running());
                    if let Some(why_it_cannot_run) = why_it_cannot_run
                        && !held_by_its_failure
                    {
                        tracing::error!(
                            "the project `{project_id}` re-loaded held from its document, and is \
                             failed: {why_it_cannot_run}"
                        );
                        if let Err(not_written) =
                            project_records.change_the_record(&project_id, |recorded| {
                                recorded.record_the_failure(why_it_cannot_run);
                            })
                        {
                            tracing::error!(
                                "the project `{project_id}` was not recorded failed: {not_written}"
                            );
                        }
                        reloads.push(ProjectReloadAtTheStart::HeldFromItsDocument { project_id });
                        continue;
                    }
                    if record.starts_again_by_itself() {
                        if let Err(not_written) = project_records
                            .change_the_record(&project_id, ProjectRecord::forget_its_refused_start)
                        {
                            tracing::error!(
                                "the project `{project_id}` started, its refused start not forgotten \
                                 on its record: {not_written}"
                            );
                        }
                    } else if let Some(failed_because) = &record.failed_because {
                        tracing::warn!(
                            "the project `{project_id}` is failed, so it is re-loaded held from \
                             its document: {failed_because}; `tatolab reload` retries it"
                        );
                        reloads.push(ProjectReloadAtTheStart::HeldFromItsDocument { project_id });
                        continue;
                    }
                    tracing::info!(
                        "the project `{project_id}` re-loaded from {} with {} nodes",
                        record.location,
                        comp.node_count()
                    );
                    reloads.push(ProjectReloadAtTheStart::Reloaded { project_id });
                }
                Err(reload_refusal @ Error::EngineResourceRefusedAtAProjectsStart(_)) => {
                    tracing::error!(
                        "the project `{project_id}` was not re-loaded, and is re-loaded at the \
                         runtime's next start: {reload_refusal}"
                    );
                    reloads.push(ProjectReloadAtTheStart::NotReloaded {
                        project_id,
                        refusal: reload_refusal,
                    });
                }
                Err(reload_refusal) if is_interrupted() => {
                    tracing::info!(
                        "the project `{project_id}` was not re-loaded, because {}: \
                         {reload_refusal}",
                        what_interrupted_a_load()
                    );
                    reloads.push(ProjectReloadAtTheStart::NotReloaded {
                        project_id,
                        refusal: reload_refusal,
                    });
                }
                Err(reload_refusal) => {
                    let failed_because =
                        format!("it did not re-load at the runtime's start: {reload_refusal}");
                    match project_records.change_the_record(&project_id, |recorded| {
                        if !recorded.is_failed() {
                            recorded.fail_as(ProjectFailureKind::LoadRefused, failed_because);
                        }
                    }) {
                        Ok(_) => tracing::error!(
                            "the project `{project_id}` did not re-load, and is failed: \
                             {reload_refusal}; `tatolab reload` retries it"
                        ),
                        Err(not_written) => tracing::error!(
                            "the project `{project_id}` did not re-load: {reload_refusal}; and it \
                             was not recorded failed: {not_written}"
                        ),
                    }
                    reloads.push(ProjectReloadAtTheStart::NotReloaded {
                        project_id,
                        refusal: reload_refusal,
                    });
                }
            }
        }
        reloads
    }

    /// Add one to the crash count of the project `project_id`, already failed for crashing the
    /// runtime, which a clean end never resets: past
    /// [`RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT`] it crashed the runtime even held from
    /// its document, and is not loaded at a start at all.
    pub(super) fn count_a_crash_against_a_project_already_failed_for_crashing(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        project_id: &str,
    ) {
        if let Err(not_written) = project_records.change_the_record(project_id, |recorded| {
            recorded.runtime_crashes_in_a_row_implicating_it += 1;
        }) {
            tracing::error!(
                "the project `{project_id}`'s count of the runtime's crashes was not recorded: \
                 {not_written}"
            );
        }
    }

    /// Count how the runtime's previous run ended against every current
    /// record not failed for crashing the runtime, before any re-load: a clean end resets each crash
    /// count; a crash adds one to each project it was pinned on — failing it at
    /// [`RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT`] — and resets every
    /// other's. Returns the ids of the projects it failed.
    pub fn count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &self,
        how_the_previous_run_ended: &HowThePreviousRuntimeRunEnded,
    ) -> Vec<String> {
        let no_crash = CrashOfThePreviousRuntimeRun::default();
        let crash = match how_the_previous_run_ended {
            HowThePreviousRuntimeRunEnded::Cleanly => &no_crash,
            HowThePreviousRuntimeRunEnded::Crashed(crash) => {
                log_the_previous_runtime_runs_crash(crash);
                crash
            }
        };
        let Some(project_records) = self.project_records() else {
            return Vec::new();
        };
        let _one_project_action_at_a_time =
            self.project_actions.one_project_action_at_a_time.lock();
        let mut projects_failed = Vec::new();
        for read in project_records.read_every() {
            let Ok(ProjectRecordAsRead::Current(mut record)) = read else {
                continue;
            };
            if record.is_failed_for_crashing_the_runtime() {
                if crash
                    .causes_by_implicated_project
                    .contains_key(&record.project_id)
                {
                    self.count_a_crash_against_a_project_already_failed_for_crashing(
                        project_records,
                        &record.project_id,
                    );
                }
                continue;
            }
            let crashes_in_a_row_before = record.runtime_crashes_in_a_row_implicating_it;
            match crash.causes_by_implicated_project.get(&record.project_id) {
                Some(cause) => {
                    record.runtime_crashes_in_a_row_implicating_it += 1;
                    let crashes_in_a_row = record.runtime_crashes_in_a_row_implicating_it;
                    if crashes_in_a_row >= RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT {
                        record.fail_as(
                            ProjectFailureKind::KeepsCrashingTheRuntime,
                            format!(
                                "it was implicated in the runtime's last {crashes_in_a_row} \
                                 crashes in a row, the last: {cause}"
                            ),
                        );
                    }
                }
                None if crashes_in_a_row_before == 0 => continue,
                None => record.runtime_crashes_in_a_row_implicating_it = 0,
            }
            let crashes_in_a_row = record.runtime_crashes_in_a_row_implicating_it;
            let failure = record.failure();
            if let Err(not_written) =
                project_records.change_the_record(&record.project_id, |recorded| {
                    recorded.runtime_crashes_in_a_row_implicating_it = crashes_in_a_row;
                    if let Some(failure) = failure {
                        recorded.record_the_failure(failure);
                    }
                })
            {
                tracing::error!(
                    "the project `{}`'s count of the runtime's crashes was not recorded: \
                     {not_written}",
                    record.project_id
                );
                continue;
            }
            if record.is_failed_for_crashing_the_runtime()
                && let Some(failed_because) = &record.failed_because
            {
                tracing::error!(
                    "the project `{}` is failed: {failed_because}; it is held at a start with \
                     none of its node code read until `tatolab reload` tries it",
                    record.project_id
                );
                projects_failed.push(record.project_id);
            }
        }
        projects_failed
    }

    /// Load `graph` as the comp `project_record` records — writing the record once it is
    /// loaded when `record_it_once_loaded`, and abandoning it once
    /// `is_interrupted` reports true — then start it or hold it from its document as
    /// `start_after_the_load` says. A refused load or start records the project failed with
    /// the reason, and a refused start holds it loaded for the runtime to start again by itself;
    /// a record that cannot be written unloads the project and is refused.
    pub(super) fn load_a_recorded_project_recording_it_failed_when_refused(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        project_record: &mut ProjectRecord,
        display_name: &str,
        graph: &GraphSnapshot,
        record_it_once_loaded: bool,
        start_after_the_load: ProjectStartAfterItsLoad,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<ProjectStateAfterItsRun> {
        let loaded = self.load_a_recorded_comp_held_from_its_document_when_refused(
            OneCompAProjectActionLoads::recorded_by(project_record, display_name, graph)
                .abandoned_once(is_interrupted),
        );
        let (comp, load_refusal) = match loaded {
            Ok(LoadedOrHeldFromItsDocument::Loaded(comp)) => (comp, None),
            Ok(LoadedOrHeldFromItsDocument::HeldFromItsDocument { comp, load_refusal }) => {
                (comp, Some(load_refusal))
            }
            Err(load_refusal) => {
                return record_a_refused_load_failed(
                    project_records,
                    project_record,
                    ProjectFailureKind::LoadRefused,
                    load_refusal,
                );
            }
        };
        if record_it_once_loaded
            && let Err(not_written) = project_records
                .write_the_record_a_load_made(project_record.clone())
                .map(|written| *project_record = written)
        {
            unload_a_project_an_action_took_back(&comp, "its record was not written");
            return Err(not_written);
        }
        if let Some(load_refusal) = load_refusal {
            comp.hold_from_its_document_without_a_start();
            return record_a_refused_load_failed(
                project_records,
                project_record,
                ProjectFailureKind::LoadRefused,
                load_refusal,
            );
        }
        if let Some(why_it_cannot_run) = comp.why_its_graph_as_held_keeps_this_comp_from_running() {
            comp.hold_from_its_document_without_a_start();
            return record_a_comp_held_from_its_document_failed(
                project_records,
                project_record,
                why_it_cannot_run,
            );
        }
        if start_after_the_load == ProjectStartAfterItsLoad::HeldFromItsDocument {
            return Ok(self.hold_a_loaded_comp_from_its_document(&comp));
        }
        if let Err(start_refusal) = comp.start() {
            let refused_as = start_refusal.kind;
            let recorded_failed = record_a_refused_load_failed(
                project_records,
                project_record,
                refused_as,
                start_refusal.refusal,
            );
            self.hold_a_project_whose_start_was_refused_and_start_it_again(&comp, refused_as);
            return recorded_failed;
        }
        Ok(ProjectStateAfterItsRun::Running {
            project_tag: comp.project_tag(),
            node_count: comp.node_count(),
        })
    }

    /// Hold `project`, loaded and never started since it failed before its start, from its
    /// document: its graph there to read and edit and nothing running.
    fn hold_a_loaded_comp_from_its_document(
        &self,
        comp: &Arc<LoadedProjectInThisRuntime>,
    ) -> ProjectStateAfterItsRun {
        comp.hold_from_its_document_without_a_start();
        ProjectStateAfterItsRun::HeldFromItsDocument {
            project_tag: comp.project_tag(),
            node_count: comp.node_count(),
        }
    }

    /// Make the `.venv` that `record`'s interpreter is in, unless it runs,
    /// refused for why when it cannot be made or `is_interrupted` cut it short.
    /// An interpreter in no project's `.venv` is left as it is.
    pub(super) fn make_the_venv_of_a_recorded_project(
        &self,
        record: &ProjectRecord,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Some(project_directory) = the_project_directory_whose_venv_holds(&record.interpreter)
        else {
            return Ok(());
        };
        Ok(self.make_the_projects_venv(&project_directory, None, is_interrupted, None)?)
    }

    /// Load a recorded project from `record` and the graph `graph` its document holds, started
    /// or held from its document as `start_after_the_load` says, its capture devices asking the user
    /// as `capture_device_access_prompting` says, the load abandoned once `is_interrupted`
    /// reports true. A refused start holds the project loaded for the runtime to start again by
    /// itself, or ends it, answered beside it.
    pub(super) fn load_a_recorded_project_from_its_record(
        &self,
        record: &ProjectRecord,
        display_name: &str,
        graph: &GraphSnapshot,
        capture_device_access_prompting: CaptureDeviceAccessPrompting,
        start_after_the_load: ProjectStartAfterItsLoad,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<(Arc<LoadedProjectInThisRuntime>, Option<ProjectStartRefusal>)> {
        let project_to_load = OneCompAProjectActionLoads::recorded_by(record, display_name, graph)
            .with_capture_device_access_prompting(capture_device_access_prompting)
            .reading_none_of_its_node_code(
                record
                    .failed_because
                    .clone()
                    .filter(|_| record.is_failed_for_crashing_the_runtime()),
            )
            .abandoned_once(is_interrupted);
        let comp = self.load_a_recorded_project(project_to_load)?;
        let start_refusal = self.start_a_loaded_recorded_comp_unless_it_is_held_from_its_document(
            &comp,
            start_after_the_load,
        );
        comp.log_route().write_every_record_it_emitted_and_sync();
        Ok((comp, start_refusal))
    }

    /// Start `project` as `start_after_the_load` says, or hold it from its document when that says so
    /// or its document names a node type not described; a refused start holds it loaded for the
    /// runtime to start again by itself, and is answered.
    pub(super) fn start_a_loaded_recorded_comp_unless_it_is_held_from_its_document(
        &self,
        comp: &Arc<LoadedProjectInThisRuntime>,
        start_after_the_load: ProjectStartAfterItsLoad,
    ) -> Option<ProjectStartRefusal> {
        let held_from_its_document = comp
            .why_its_graph_as_held_keeps_this_comp_from_running()
            .is_some();
        if held_from_its_document
            || start_after_the_load == ProjectStartAfterItsLoad::HeldFromItsDocument
        {
            comp.hold_from_its_document_without_a_start();
            return None;
        }
        let start_refusal = comp.start().err()?;
        self.hold_a_project_whose_start_was_refused_and_start_it_again(comp, start_refusal.kind);
        Some(start_refusal)
    }

    /// Load `project_to_load` without starting it; when its load is refused, hold it from its
    /// document instead, reading none of its node code, so every node it names is held as a
    /// placeholder and its graph is there to read and edit. A load abandoned for an interrupt,
    /// one already reading no node code, and one the fallback refuses too answer the first
    /// refusal.
    pub(super) fn load_a_recorded_comp_held_from_its_document_when_refused(
        &self,
        project_to_load: OneCompAProjectActionLoads<'_>,
    ) -> Result<LoadedOrHeldFromItsDocument> {
        let held_from_its_document = project_to_load.clone();
        let load_refusal = match self.load_a_recorded_project(project_to_load) {
            Ok(comp) => return Ok(LoadedOrHeldFromItsDocument::Loaded(comp)),
            Err(load_refusal) => load_refusal,
        };
        if held_from_its_document
            .why_none_of_its_node_code_is_read
            .is_some()
            || (held_from_its_document.is_interrupted)()
            || is_the_machines_shutdown_requested()
        {
            return Err(load_refusal);
        }
        let why_none_of_it_is_read = load_refusal.to_string();
        match self.load_a_recorded_project(
            held_from_its_document.reading_none_of_its_node_code(Some(why_none_of_it_is_read)),
        ) {
            Ok(comp) => Ok(LoadedOrHeldFromItsDocument::HeldFromItsDocument { comp, load_refusal }),
            Err(refused_even_so) => {
                tracing::warn!(
                    "the comp whose load was refused was not held from its document either: \
                     {refused_even_so}"
                );
                Err(load_refusal)
            }
        }
    }

    /// Load `project_to_load` without starting it.
    pub(super) fn load_a_recorded_project(
        &self,
        project_to_load: OneCompAProjectActionLoads<'_>,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        let OneCompAProjectActionLoads {
            project_id,
            display_name,
            project_location,
            graph,
            project_environment,
            capture_device_access_prompting,
            why_none_of_its_node_code_is_read,
            project_time_held,
            is_interrupted,
        } = project_to_load;
        let load_options = OptionsForLoadingOneProject::at_project_location(
            project_id.to_string(),
            project_location.clone(),
        )
        .in_project_environment(project_environment)
        .with_display_name(display_name)
        .with_capture_device_access_prompting(capture_device_access_prompting)
        .with_its_project_time_held(project_time_held);
        let load_options = match why_none_of_its_node_code_is_read {
            Some(why_none_of_it_is_read) => {
                load_options.reading_none_of_its_node_code(why_none_of_it_is_read)
            }
            None => load_options,
        };
        let comp = match self.load_project_held_as_unless_interrupted(
            graph,
            load_options,
            LoadedProjectHolding::RecordedByTheRuntime,
            is_interrupted,
        )? {
            ProjectLoadObservingInterrupts::Loaded(comp) => comp,
            ProjectLoadObservingInterrupts::AbandonedForAnInterrupt => {
                let why_it_was_abandoned = if is_the_machines_shutdown_requested() {
                    "the machine is shutting every project down"
                } else {
                    "its project action was canceled"
                };
                return Err(Error::Runtime(format!(
                    "the project `{project_id}` was not loaded: {why_it_was_abandoned}"
                )));
            }
        };
        Ok(comp)
    }
}

/// A comp a load took in: loaded as its document says, or held from its document reading
/// none of its node code because its load was refused.
pub(super) enum LoadedOrHeldFromItsDocument {
    Loaded(Arc<LoadedProjectInThisRuntime>),
    HeldFromItsDocument {
        comp: Arc<LoadedProjectInThisRuntime>,
        /// Why the load as its document says was refused.
        load_refusal: Error,
    },
}

/// The graph the document of `record`'s comp asset holds as it is on disk now, or why
/// there is none: the project is gone from where it was recorded, or no document holds the
/// comp asset, or the document holds no graph.
pub(super) fn the_graph_the_recorded_comp_holds(
    record: &ProjectRecord,
) -> std::result::Result<GraphSnapshot, String> {
    the_graph_the_document_of_the_comp_at_holds(&record.location)
}

/// The graph the document of the comp asset at `location` holds as it is on disk now, or
/// why there is none: the project is gone from where it was, or no document holds the comp
/// asset, or the document holds no graph.
pub(super) fn the_graph_the_document_of_the_comp_at_holds(
    location: &ProjectLocation,
) -> std::result::Result<GraphSnapshot, String> {
    let (project_file, comp_document) = the_graph_document_of_the_comp_at(location)?;
    let project_directory = &location.project_directory;
    let asset_uuids_the_project_holds =
        every_asset_uuid_the_project_holds(project_directory, project_file.project)
            .map_err(|refusal| format!("its project's assets do not read: {refusal}"))?;
    the_graph_a_comp_document_holds(
        project_directory,
        &comp_document,
        &asset_uuids_the_project_holds,
    )
}

/// Record `project_record` failed as `kind` for `refusal`, its load or start refused, and
/// answer it failed — unless a machine shutdown abandoned it, when the refusal
/// is returned and the record left as it was.
pub(super) fn record_a_refused_load_failed(
    project_records: &ProjectRecordsInTheStateDirectory,
    project_record: &mut ProjectRecord,
    kind: ProjectFailureKind,
    refusal: Error,
) -> Result<ProjectStateAfterItsRun> {
    if is_the_machines_shutdown_requested() {
        return Err(refusal);
    }
    record_a_comp_held_from_its_document_failed(
        project_records,
        project_record,
        ProjectFailure::of_the_project(kind, refusal.to_string()),
    )
}

/// Finish, in order, every pending project action a crash left on a record
/// of `project_records`: a removal forgets the record, and a close records it
/// closed.
pub(super) fn finish_the_pending_project_actions_a_crash_left_on_the_records(
    project_records: &ProjectRecordsInTheStateDirectory,
) {
    for read in project_records.read_every() {
        let Ok(ProjectRecordAsRead::Current(record)) = read else {
            continue;
        };
        if record.pending_project_actions.is_empty() {
            continue;
        }
        let project_id = record.project_id;
        let finished = project_records.update(&project_id, |recorded| {
            let Some(record) = recorded.as_mut() else {
                return;
            };
            let pending_project_actions = std::mem::take(&mut record.pending_project_actions);
            for pending in &pending_project_actions {
                tracing::info!(
                    "the project action {} left the project `{project_id}` pending its {:?}; \
                     it is finished now",
                    pending.action_id,
                    pending.kind
                );
            }
            if pending_project_actions
                .iter()
                .any(|pending| pending.kind == PendingProjectActionKind::Remove)
            {
                *recorded = None;
                return;
            }
            for pending in pending_project_actions {
                match pending.kind {
                    PendingProjectActionKind::Close => record.mark_closed(),
                    PendingProjectActionKind::Remove => {}
                }
            }
        });
        if let Err(not_finished) = finished {
            tracing::error!(
                "the pending project actions of the project `{project_id}` were not finished: \
                 {not_finished}"
            );
        }
    }
}

/// Refuse a display name that is empty or only whitespace: a project is always
/// shown under something.
/// Log what the runtime's previous run crashed on, a crash no project owns as
/// the runtime bug it is.
pub(super) fn log_the_previous_runtime_runs_crash(crash: &CrashOfThePreviousRuntimeRun) {
    for (project_id, cause) in &crash.causes_by_implicated_project {
        tracing::error!(
            "the runtime's previous run crashed, implicating the project `{project_id}`: {cause}"
        );
    }
    for cause in &crash.causes_on_threads_no_project_owns {
        tracing::error!(
            "the runtime's previous run crashed on a thread no project owns: {cause}; this is a \
             runtime bug to file"
        );
    }
    if crash.left_no_trace() {
        tracing::warn!(
            "the runtime's previous run ended without a clean stop and recorded no crash — a \
             SIGKILL, or an out-of-memory kill; repeated, it is a runtime bug to file"
        );
    }
}

/// `record`, recorded failed because its project's `.venv` was not made, with that failure
/// forgotten now that the venv is made, so it loads as it was before it failed. A record the
/// forgetting could not write stays failed, held from its document as before.
fn forget_the_venv_failure_of_a_record_whose_venv_is_now_made(
    project_records: &ProjectRecordsInTheStateDirectory,
    record: ProjectRecord,
) -> ProjectRecord {
    match project_records.change_the_record(
        &record.project_id,
        ProjectRecord::forget_a_failure_of_its_venv,
    ) {
        Ok(Some(forgotten)) => {
            tracing::info!(
                "the project `{}` was failed because its `.venv` was not made, and the venv is \
                 made now, so it re-loads as it was before it failed",
                record.project_id
            );
            forgotten
        }
        Ok(None) => record,
        Err(not_written) => {
            tracing::error!(
                "the project `{}` has its `.venv` made now, but its venv failure was not \
                 forgotten, so it stays failed: {not_written}",
                record.project_id
            );
            record
        }
    }
}
