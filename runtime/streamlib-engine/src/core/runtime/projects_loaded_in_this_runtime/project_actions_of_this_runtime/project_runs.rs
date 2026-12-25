// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

impl Runner {
    /// Read the request's project — its project file and each comp asset's graph document
    /// — make its `.venv` unless its interpreter runs, then record, load and start each project
    /// asset under the id its project and comp asset give it.
    ///
    /// A load runs no project code beyond describing its node types, and is never refused for
    /// what a document or the project's environment holds: a document that does not read, or
    /// whose load is refused, records its project failed with the reason. A project whose start
    /// is refused, whose project's `.venv` cannot be made, or whose node code does not describe
    /// a type its graph names is recorded failed and held from its document. A record
    /// of the project whose comp asset no
    /// document holds any more is unloaded and forgotten.
    ///
    /// A load of a comp already recorded replaces it under the same id, keeping its display
    /// name: the running project is unloaded once the new record is written, and never put back.
    /// Refused, with nothing changed, for a directory holding no project, an id another project
    /// holds, a second copy of a project another directory holds, and on a runtime given no
    /// state directory.
    ///
    /// Run for the project action `progress` reports when one runs it: the
    /// project's log entered with the action's id, each step reported, and a
    /// refusal written to the project's log.
    pub(super) fn run_the_project_reporting_to(
        &self,
        request: ProjectCompsToReadAndLoad,
        progress: Option<&ProjectActionProgress<'_>>,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<ProjectRunOutcome> {
        let _in_the_projects_log = self.enter_the_log_of_the_project_a_load_takes_in(
            &request.project_directory,
            progress.map(|progress| progress.action_id.as_str()),
        );
        let run_outcome = self.run_the_project_in_its_log(request, progress, is_interrupted);
        match (&run_outcome, &_in_the_projects_log) {
            (Ok(run_outcome), Some(_)) => self.log_each_project_a_run_failed_in_its_projects_log(
                run_outcome,
                progress.map(|progress| progress.action_id.as_str()),
            ),
            (Err(refusal), _) => {
                if let Some(progress) = progress
                    && !progress.saw_its_cancel()
                {
                    tracing::warn!(
                        "the project action {} failed: {refusal}",
                        progress.action_id
                    );
                }
            }
            (Ok(_), None) => {}
        }
        if let Some(progress) = progress
            && progress.saw_its_cancel()
        {
            tracing::info!(
                "the project action {} was canceled at the step it was on; the projects it had not \
                 reached stay as recorded",
                progress.action_id
            );
        }
        run_outcome
    }

    /// Write why each comp `run_outcome` failed to its project's log, stamped
    /// with the project and the action that ran it.
    pub(super) fn log_each_project_a_run_failed_in_its_projects_log(
        &self,
        run_outcome: &ProjectRunOutcome,
        action_id: Option<&str>,
    ) {
        for loaded_project in &run_outcome.projects {
            let ProjectStateAfterItsRun::Failed { failed_because } = &loaded_project.state else {
                continue;
            };
            ProjectLogRouteEntry::for_a_comp_of_the_project_in(
                &loaded_project.project_location.project_directory,
                self.engine_resources_shared_by_every_project
                    .runtime_id
                    .as_str(),
                &loaded_project.project_id,
                action_id,
            )
            .run_entered(|| {
                tracing::error!(
                    "the project `{}` failed: {failed_because}",
                    loaded_project.project_id
                )
            });
        }
    }

    /// Run `request` inside the project's log its caller entered, reporting each step to `progress`.
    pub(super) fn run_the_project_in_its_log(
        &self,
        request: ProjectCompsToReadAndLoad,
        progress: Option<&ProjectActionProgress<'_>>,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<ProjectRunOutcome> {
        let report_the_step = |step: ProjectLifecycleActionStep| {
            if let Some(progress) = progress {
                progress.is_on(step);
            }
        };
        let ProjectCompsToReadAndLoad {
            project_directory,
            only_the_comp_assets,
            keeps_each_loaded_project_whose_node_code_is_unchanged,
            from_scratch,
        } = request;
        let Some(project_records) = self.project_records() else {
            return Err(Error::Configuration(format!(
                "the project in {} was not run: this runtime records no project, because its \
                 host gave it no state directory to record them in; run it in `tatolabd`",
                project_directory.display()
            )));
        };
        report_the_step(ProjectLifecycleActionStep::ReadingTheGraphDocuments);
        let project = ProjectAsALoadReadsIt::read(&project_directory)?;
        let every_comp_asset = every_comp_asset_read_refusing_shared_node_uuids(&project)?;
        let comp_assets: Vec<CompAssetRead> = every_comp_asset
            .into_iter()
            .filter(|comp_asset| {
                only_the_comp_assets
                    .as_ref()
                    .is_none_or(|only| only.contains(&comp_asset.project_location.comp_asset))
            })
            .collect();
        {
            let _one_project_action_at_a_time =
                self.project_actions.one_project_action_at_a_time.lock();
            for comp_asset in &comp_assets {
                self.refuse_a_run_of_a_project_whose_id_another_holds(
                    project_records,
                    &project,
                    comp_asset,
                )?;
            }
        }
        if let Some(progress) = progress {
            progress.works_on(
                comp_assets
                    .iter()
                    .map(|comp_asset| {
                        let recorded = self.the_record_of_the_project_at(
                            project_records,
                            &comp_asset.project_location,
                        );
                        CompOfAProjectAction {
                            project_id: recorded.as_ref().map_or_else(
                                || {
                                    self.the_project_id_a_run_records(
                                        project_records,
                                        &project,
                                        comp_asset,
                                    )
                                },
                                |record| record.project_id.clone(),
                            ),
                            display_name: comp_asset.display_name.clone(),
                            project_location: Some(comp_asset.project_location.clone()),
                            state: None,
                        }
                    })
                    .collect(),
            );
        }

        report_the_step(ProjectLifecycleActionStep::MakingTheVenv);
        let project_environment = ProjectEnvironment {
            project_directory: project.project_directory.clone(),
            interpreter: the_projects_venv_interpreter(&project_directory),
        };
        let mut why_the_projects_venv_was_not_made = None;
        match self.make_the_projects_venv(
            &project.project_directory,
            from_scratch,
            is_interrupted,
            progress.map(ProjectActionProgress::report_of_the_next_venv_sync),
        ) {
            Ok(()) => {
                if let Some(lend_directory) = self
                    .engine_resources_shared_by_every_project
                    .node_interpreter_lend_directory
                    .get()
                {
                    warn_of_what_binds_the_project_to_one_floor(
                        &project_environment,
                        lend_directory,
                        is_interrupted,
                    );
                }
            }
            Err(venv_not_made) => {
                let failed_because = match venv_not_made {
                    ProjectVenvNotMade::Refused(refusal) => return Err(refusal),
                    ProjectVenvNotMade::Failed { failed_because } => failed_because,
                };
                why_the_projects_venv_was_not_made = Some(failed_because);
            }
        }

        report_the_step(ProjectLifecycleActionStep::Starting);
        let node_code_of_the_project =
            ProjectNodeCodeAsRead::of_the_project_at(&project.project_directory);
        let _one_project_action_at_a_time =
            self.project_actions.one_project_action_at_a_time.lock();
        // Read again, so each comp loads its document as edits made while its project
        // prepared left it.
        let project_as_it_starts = ProjectAsALoadReadsIt::read(&project_directory)?;
        let comp_assets_the_project_holds_as_it_starts = project_as_it_starts.comp_assets();
        let comp_assets: Vec<CompAssetRead> =
            every_comp_asset_read_refusing_shared_node_uuids(&project_as_it_starts)?
                .into_iter()
                .filter(|comp_asset_as_it_starts| {
                    comp_assets.iter().any(|comp_asset| {
                        comp_asset.project_location == comp_asset_as_it_starts.project_location
                    })
                })
                .collect();
        let mut projects_loaded_or_failed = Vec::with_capacity(comp_assets.len());
        for comp_asset in comp_assets {
            if progress.is_some_and(ProjectActionProgress::is_cancelled) {
                return Ok(ProjectRunOutcome {
                    project_directory,
                    projects: projects_loaded_or_failed,
                });
            }
            let project_id =
                self.the_project_id_a_run_records(project_records, &project, &comp_asset);
            if keeps_each_loaded_project_whose_node_code_is_unchanged
                && let Some(kept) = self.keep_the_loaded_comp_reconciled_to_its_graph_document(
                    &project_id,
                    &comp_asset,
                    &node_code_of_the_project,
                )
            {
                projects_loaded_or_failed.push(kept);
                continue;
            }
            let loaded_or_failed = self.record_and_load_one_project_a_run_read(
                project_records,
                ProjectARunRead {
                    project_id,
                    comp_asset,
                    project_environment: &project_environment,
                    why_the_projects_venv_was_not_made: why_the_projects_venv_was_not_made
                        .as_deref(),
                    is_interrupted,
                },
            )?;
            self.remember_the_node_code_the_project_was_described_from(
                &loaded_or_failed,
                &node_code_of_the_project,
            );
            projects_loaded_or_failed.push(loaded_or_failed);
        }
        self.forget_every_record_of_the_project_whose_comp_asset_is_gone(
            project_records,
            &project,
            &comp_assets_the_project_holds_as_it_starts,
        );
        Ok(ProjectRunOutcome {
            project_directory,
            projects: projects_loaded_or_failed,
        })
    }

    /// Keep the loaded comp `project_id`, its live graph reconciled to the graph document
    /// `comp_asset` was read from, when the project's node code is `node_code_of_the_project`,
    /// as it was when the project was loaded but for files of shader nodes alone, whose placed
    /// nodes are replaced, and its record is neither failed nor of another location; `None` when
    /// it must be loaded afresh, a clock other than the one it was loaded on and a document its
    /// live graph does not reconcile to among them.
    pub(super) fn keep_the_loaded_comp_reconciled_to_its_graph_document(
        &self,
        project_id: &str,
        comp_asset: &CompAssetRead,
        node_code_of_the_project: &ProjectNodeCodeAsRead,
    ) -> Option<ProjectLoadedOrFailedByARun> {
        let described_from = self
            .project_actions
            .node_code_each_loaded_project_was_described_from
            .lock()
            .get(project_id)
            .cloned()?;
        let shader_node_modules_changed = node_code_of_the_project
            .the_shader_node_modules_alone_changed_since(&described_from)?;
        let graph = comp_asset.graph_or_why_none.as_ref().ok()?;
        let loaded = self.loaded_project_of_the_id_when_loaded(project_id)?;
        let record = self.current_project_record_of_the_id(project_id).ok()??;
        if record.is_failed() || record.location != comp_asset.project_location {
            return None;
        }
        let clock_it_was_loaded_on = loaded
            .compiler
            .scope(|this_comps_graph, _tx| this_comps_graph.project_clock_spec());
        if graph.clock != clock_it_was_loaded_on {
            tracing::info!(
                "the project `{project_id}` is loaded again, as its project file names another \
                 clock than the one it runs on"
            );
            return None;
        }
        let graph_document =
            the_graph_document_json_of_the_comp_at(&comp_asset.project_location).ok()?;
        if let Err(refusal) = loaded
            .reconcile_the_live_graph_replacing_each_node_of_the_modules_from_synchronous_code(
                graph_document,
                shader_node_modules_changed.clone(),
            )
        {
            tracing::info!(
                "the project `{project_id}` is loaded again from its graph document, which its \
                 live graph does not reconcile to: {refusal}"
            );
            return None;
        }
        if loaded.display_name() != comp_asset.display_name {
            loaded.rename(comp_asset.display_name.clone());
        }
        tracing::info!(
            "the project `{project_id}` is kept loaded and reconciled to its graph document, its \
             project's node code as it was but for the shader nodes of {shader_node_modules_changed:?}"
        );
        let kept = ProjectLoadedOrFailedByARun::of_the_record(
            record,
            comp_asset.display_name.clone(),
            ProjectStateAfterItsRun::Running {
                project_tag: loaded.project_tag(),
                node_count: loaded.node_count(),
            },
            true,
        );
        self.remember_the_node_code_the_project_was_described_from(&kept, node_code_of_the_project);
        Some(kept)
    }

    /// Remember that the project a load took in was described from `node_code_of_the_project`,
    /// or forget it for a project the load recorded failed.
    pub(super) fn remember_the_node_code_the_project_was_described_from(
        &self,
        loaded_or_failed: &ProjectLoadedOrFailedByARun,
        node_code_of_the_project: &ProjectNodeCodeAsRead,
    ) {
        let mut node_code_each_loaded_project_was_described_from = self
            .project_actions
            .node_code_each_loaded_project_was_described_from
            .lock();
        match loaded_or_failed.state {
            ProjectStateAfterItsRun::Failed { .. } => {
                node_code_each_loaded_project_was_described_from
                    .remove(&loaded_or_failed.project_id);
            }
            ProjectStateAfterItsRun::Running { .. }
            | ProjectStateAfterItsRun::HeldFromItsDocument { .. } => {
                node_code_each_loaded_project_was_described_from.insert(
                    loaded_or_failed.project_id.clone(),
                    node_code_of_the_project.clone(),
                );
            }
        }
    }

    /// Show the loaded comp of `project`'s comp asset `comp_asset` under
    /// `display_name`, which its graph document now writes; a comp not loaded reads it from
    /// its document at its next load or listing. Answers the comp's id, `None` when none is
    /// loaded.
    pub fn show_the_comp_of_a_comp_asset_under(
        &self,
        project: Uuid,
        comp_asset: Uuid,
        display_name: &str,
    ) -> Option<String> {
        let loaded = self.every_loaded_project().into_iter().find(|loaded| {
            let location = loaded.project_location();
            location.project == project && location.comp_asset == comp_asset
        })?;
        loaded.rename(display_name.to_string());
        Some(loaded.project_id().to_string())
    }

    /// Queue a load of the open project in `project_directory`, whose comps changed, on the
    /// project's project action queue: the project kept loaded is brought in line with the comps
    /// its root places now. `None`, with nothing queued, when the project is not open.
    pub fn load_the_comp_of_a_created_comp_asset(
        &self,
        project_directory: &Path,
        _comp_asset: Uuid,
    ) -> Option<ProjectActionQueued> {
        let project_directory = resolve_every_link_in(project_directory)
            .unwrap_or_else(|_| project_directory.to_path_buf());
        if !self.the_project_is_open_once_its_queued_actions_run(&project_directory) {
            return None;
        }
        Some(self.queue_the_load_of_the_comp_assets_of_the_project(
            project_directory,
            None,
            ProjectLifecycleActionKind::Load,
            None,
        ))
    }

    /// Bring the open project in `project_directory`, loaded as one unit, in line with the comps
    /// it places at its root, as its graph documents are on disk now: when a comp came to be
    /// placed by another, or placed by none, its loaded root is reconciled to the root its
    /// documents make, at once. Queues nothing, so answers `None`.
    pub fn bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<ProjectActionQueued> {
        let project_directory = resolve_every_link_in(project_directory)
            .unwrap_or_else(|_| project_directory.to_path_buf());
        let loaded = self.every_loaded_project().into_iter().find(|loaded| {
            let location = loaded.project_location();
            location.comp_asset == location.project
                && resolve_every_link_in(&location.project_directory)
                    .unwrap_or_else(|_| location.project_directory.clone())
                    == project_directory
        })?;
        let root_on_disk = match the_graph_document_json_of_the_comp_at(loaded.project_location()) {
            Ok(root_on_disk) => root_on_disk,
            Err(not_read) => {
                tracing::warn!(
                    project_directory = %project_directory.display(),
                    %not_read,
                    "the open project was not brought in line with the comps it places"
                );
                return None;
            }
        };
        let the_comps_placed_by = |root: &serde_json::Value| -> BTreeSet<String> {
            root["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|node| node["id"].as_str().map(str::to_owned))
                .collect()
        };
        let placed_now = the_comps_placed_by(&loaded.to_json().ok()?);
        if placed_now == the_comps_placed_by(&root_on_disk) {
            return None;
        }
        if let Err(refusal) = loaded
            .reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
                root_on_disk,
                LinksAReconcileMakes::EachAsASavedGraphsLink,
            )
        {
            tracing::warn!(
                project_directory = %project_directory.display(),
                %refusal,
                "the open project was not brought in line with the comps it places"
            );
        }
        None
    }

    /// The id a run records `comp_asset` of `project` under: its record's, else the one its
    /// project's name, its name and its two UUIDs give it.
    pub(super) fn the_project_id_a_run_records(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        project: &ProjectAsALoadReadsIt,
        comp_asset: &CompAssetRead,
    ) -> String {
        self.the_record_of_the_project_at(project_records, &comp_asset.project_location)
            .map_or_else(
                || {
                    comp_asset
                        .project_location
                        .project_id_named(&project.project_file.name, &comp_asset.comp_name)
                },
                |record| record.project_id,
            )
    }

    /// Refuse a run of `comp_asset` of `project` whose id another comp holds, loaded or
    /// recorded, or that another copy of its project holds.
    pub(super) fn refuse_a_run_of_a_project_whose_id_another_holds(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        project: &ProjectAsALoadReadsIt,
        comp_asset: &CompAssetRead,
    ) -> Result<()> {
        let project_id = self.the_project_id_a_run_records(project_records, project, comp_asset);
        self.the_recorded_project_a_run_of_its_location_replaces(
            &project_id,
            &comp_asset.project_location,
        )
        .map(|_| ())
    }

    /// Record the comp asset a run read — failed with the reason when its document gave no
    /// graph — keeping the display name of the record it replaces, and load its graph, started,
    /// or held from its document when the project's `.venv` was not made. A replace is recorded first, then the running comp unloaded; a new comp is
    /// recorded once loaded, before its start, so a load a machine shutdown abandons leaves
    /// nothing recorded. A load or start that is refused records the project failed with the
    /// reason. A record that cannot be written leaves the running project as it was.
    pub(super) fn record_and_load_one_project_a_run_read(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        read: ProjectARunRead<'_>,
    ) -> Result<ProjectLoadedOrFailedByARun> {
        let ProjectARunRead {
            project_id,
            comp_asset:
                CompAssetRead {
                    project_location,
                    comp_name: _,
                    display_name,
                    graph_or_why_none,
                },
            project_environment,
            why_the_projects_venv_was_not_made,
            is_interrupted,
        } = read;
        let start_after_the_load =
            ProjectStartAfterItsLoad::held_when(why_the_projects_venv_was_not_made.is_some());
        let (previous_record, previously_loaded) = self
            .the_recorded_project_a_run_of_its_location_replaces(&project_id, &project_location)?;
        let mut project_record =
            ProjectRecord::of_a_running_project(project_id, project_location, project_environment);
        let (graph, failed_because_its_document_gave_no_graph) = match graph_or_why_none {
            Ok(graph) => (Some(graph), None),
            Err(failed_because) => {
                project_record.fail_as(ProjectFailureKind::LoadRefused, failed_because.clone());
                (None, Some(failed_because))
            }
        };
        let replaced_a_recorded_comp = previous_record.is_some();
        let a_new_project_recorded_once_loaded =
            !replaced_a_recorded_comp && failed_because_its_document_gave_no_graph.is_none();
        if !a_new_project_recorded_once_loaded {
            project_record = project_records.write_the_record_a_load_made(project_record)?;
            if let Some(previously_loaded) = previously_loaded {
                unload_a_project_an_action_took_back(&previously_loaded, "its record is replaced");
            }
        }
        let state = match (graph, failed_because_its_document_gave_no_graph) {
            (Some(graph), _) => self.load_a_recorded_project_recording_it_failed_when_refused(
                project_records,
                &mut project_record,
                &display_name,
                &graph,
                a_new_project_recorded_once_loaded,
                start_after_the_load,
                is_interrupted,
            )?,
            (None, failed_because) => ProjectStateAfterItsRun::Failed {
                failed_because: failed_because.unwrap_or_default(),
            },
        };
        let state = match (why_the_projects_venv_was_not_made, state) {
            (
                Some(why_the_venv_was_not_made),
                ProjectStateAfterItsRun::HeldFromItsDocument { .. },
            )
            | (Some(why_the_venv_was_not_made), ProjectStateAfterItsRun::Failed { .. }) => {
                record_a_comp_held_from_its_document_failed(
                    project_records,
                    &mut project_record,
                    ProjectFailure::of_the_project(
                        ProjectFailureKind::ProjectVenvNotMade,
                        why_the_venv_was_not_made.to_string(),
                    ),
                )?
            }
            (_, state) => state,
        };
        Ok(ProjectLoadedOrFailedByARun::of_the_record(
            project_record,
            display_name,
            state,
            replaced_a_recorded_comp,
        ))
    }

    /// The record of `project_location` a run of it replaces, and its comp
    /// when it is loaded. Refused naming both for an id another location
    /// holds, and for a project loaded under the id that no record holds.
    pub(super) fn the_recorded_project_a_run_of_its_location_replaces(
        &self,
        project_id: &str,
        project_location: &ProjectLocation,
    ) -> Result<(
        Option<ProjectRecord>,
        Option<Arc<LoadedProjectInThisRuntime>>,
    )> {
        let loaded = self.loaded_project_of_the_id_when_loaded(project_id);
        let record = self.project_record_of_the_id(project_id)?;
        refuse_an_id_another_location_holds(
            project_id,
            project_location,
            loaded.as_deref(),
            record.as_ref(),
        )?;
        let record = match record {
            Some(ProjectRecordAsRead::Current(record)) => Some(record),
            Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(_)) | None => None,
        };
        match (record, loaded) {
            (_, Some(loaded))
                if loaded.holding() == LoadedProjectHolding::LivesWithTheHostProcess =>
            {
                Err(a_project_id_already_loaded_refusal(
                    &loaded,
                    STOP_IT_FIRST_TO_LOAD_THIS_ONE,
                ))
            }
            (None, Some(loaded)) => Err(a_project_id_already_loaded_refusal(
                &loaded,
                STOP_IT_FIRST_TO_LOAD_THIS_ONE,
            )),
            (record, loaded) => Ok((record, loaded)),
        }
    }

    /// Enter, on this thread, the log of the project in `project_directory`
    /// for a load of it, so its venv making and document reading land there under no
    /// project; `None` for a directory that is not a project — one that does not
    /// resolve or holds no `tatolab-project.json` — whose load logs to the runtime's own log.
    pub(super) fn enter_the_log_of_the_project_a_load_takes_in(
        &self,
        project_directory: &Path,
        action_id: Option<&str>,
    ) -> Option<TheProjectsLogEnteredForOneLoad> {
        let project_directory = resolve_every_link_in(project_directory).ok()?;
        if why_a_directory_is_no_project(&project_directory).is_some() {
            return None;
        }
        let entry = ProjectLogRouteEntry::for_the_project_in(
            &project_directory,
            self.engine_resources_shared_by_every_project
                .runtime_id
                .as_str(),
            action_id,
        );
        Some(TheProjectsLogEnteredForOneLoad {
            _entered_on_this_thread: entry.enter_on_this_thread(),
            entry,
        })
    }
}

/// Each comp asset `project` holds, read; refused when two of their graph documents share a
/// node UUID.
fn every_comp_asset_read_refusing_shared_node_uuids(
    project: &ProjectAsALoadReadsIt,
) -> Result<Vec<CompAssetRead>> {
    let every_comp_asset: Vec<CompAssetRead> = project
        .comp_documents
        .iter()
        .map(|comp_document| project.comp_asset_read_from(comp_document))
        .collect();
    refuse_comps_whose_graph_documents_share_a_node_uuid(
        &project.project_directory,
        project.comp_documents.iter().zip(
            every_comp_asset
                .iter()
                .map(|comp_asset| &comp_asset.graph_or_why_none),
        ),
    )?;
    Ok(every_comp_asset)
}

/// Refuse a project two of whose comp graph documents hold a node of one UUID, naming both
/// documents, since a node's UUID keys the values it keeps in the project's store.
pub(super) fn refuse_comps_whose_graph_documents_share_a_node_uuid<'read>(
    project_directory: &Path,
    each_comp_document_and_its_graph: impl IntoIterator<
        Item = (
            &'read ProjectCompDocument,
            &'read std::result::Result<GraphSnapshot, String>,
        ),
    >,
) -> Result<()> {
    let mut document_and_node_path_of_each_node_uuid: HashMap<Uuid, (String, String)> =
        HashMap::new();
    for (comp_document, graph_or_why_none) in each_comp_document_and_its_graph {
        let Ok(graph) = graph_or_why_none else {
            continue;
        };
        let document_path = comp_document.path.to_string();
        for (node_path, node) in graph.nodes_at_every_level() {
            let Some(node_uuid) = node.id else {
                continue;
            };
            match document_and_node_path_of_each_node_uuid.get(&node_uuid) {
                Some((first_document_path, first_node_path))
                    if *first_document_path != document_path =>
                {
                    return Err(Error::Configuration(format!(
                        "the project in {} was not loaded: its graph documents \
                         `{first_document_path}` and `{document_path}` both hold the node \
                         {node_uuid} (`{first_node_path}` and `{node_path}`), and a node's UUID \
                         keys the values it keeps, so each project's nodes need UUIDs of their \
                         own; a copied graph document keeps the UUIDs of the one it was copied \
                         from",
                        project_directory.display(),
                    )));
                }
                Some(_) => {}
                None => {
                    document_and_node_path_of_each_node_uuid
                        .insert(node_uuid, (document_path.clone(), node_path));
                }
            }
        }
    }
    Ok(())
}

/// How a run refused for an id a project another caller loaded holds is told to
/// go on.
pub(super) const STOP_IT_FIRST_TO_LOAD_THIS_ONE: &str = "stop it first to load this one";

/// Refuse a load of `project_location` under `project_id` when the id is held by
/// another project — loaded, or recorded — or by the same project of another copy of its
/// project, naming both. A record an earlier runtime wrote from the same project
/// directory holds nothing: the load writes its own record over it.
pub(super) fn refuse_an_id_another_location_holds(
    project_id: &str,
    project_location: &ProjectLocation,
    loaded: Option<&LoadedProjectInThisRuntime>,
    record: Option<&ProjectRecordAsRead>,
) -> Result<()> {
    let refuse = |held_by: String| {
        Err(Error::GraphError(format!(
            "the project id `{project_id}` of {project_location} is held by {held_by}; two \
             projects cannot share one id, so `rm` the project that holds it, or give a second \
             copy of a project its own project UUID"
        )))
    };
    let held_by_another = |held: &ProjectLocation| {
        !held.is_the_same_project_as(project_location)
            || another_copy_of_the_project_holds(held, &project_location.project_directory)
    };
    if let Some(loaded) = loaded {
        let loaded_location = loaded.project_location();
        if held_by_another(loaded_location) {
            return refuse(format!("the loaded project from {loaded_location}"));
        }
    }
    match record {
        Some(ProjectRecordAsRead::Current(record)) if held_by_another(&record.location) => {
            refuse(format!(
                "a{} recorded project from {}",
                the_state_a_refusal_names_a_record_by(record),
                record.location
            ))
        }
        Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier))
            if earlier
                .project_directory
                .as_deref()
                .is_some_and(|recorded_directory| {
                    the_same_directory(recorded_directory, &project_location.project_directory)
                }) =>
        {
            Ok(())
        }
        Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => refuse(format!(
            "a record an earlier runtime wrote{}",
            earlier
                .project_directory
                .as_ref()
                .map(|project_directory| format!(" from {}", project_directory.display()))
                .unwrap_or_default()
        )),
        _ => Ok(()),
    }
}

/// One comp asset a run read, the id it records it under, and what interrupts its load.
pub(super) struct ProjectARunRead<'run> {
    project_id: String,
    comp_asset: CompAssetRead,
    project_environment: &'run ProjectEnvironment,
    /// Why the project's `.venv` was not made, which holds the comp from its document,
    /// failed.
    why_the_projects_venv_was_not_made: Option<&'run str>,
    is_interrupted: &'run dyn Fn() -> bool,
}

/// A project's log entered on the thread of one load of the project; on drop,
/// every record the load wrote is written to the log and synced, so a reader
/// right after the load finds them.
pub(super) struct TheProjectsLogEnteredForOneLoad {
    entry: Arc<ProjectLogRouteEntry>,
    _entered_on_this_thread: ProjectLogRouteEntryEnteredOnThisThread,
}

impl Drop for TheProjectsLogEnteredForOneLoad {
    fn drop(&mut self) {
        self.entry.write_every_record_it_emitted_and_sync();
    }
}

/// The state a refusal names a record by, a leading space before it:
/// ` closed`, ` failed`, or nothing for one the runtime re-loads running.
pub(super) fn the_state_a_refusal_names_a_record_by(record: &ProjectRecord) -> &'static str {
    match record.listing_state() {
        OpenProjectListingState::Failed => " failed",
        OpenProjectListingState::Closed => " closed",
        OpenProjectListingState::Running
        | OpenProjectListingState::Preparing
        | OpenProjectListingState::Closing => "",
    }
}
