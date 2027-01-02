// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::project_removal_actions::unload_every_project_an_action_took_back;
use super::*;

/// Windows removes no file a program runs from or has loaded.
const A_RUNNING_NODE_KEEPS_ITS_VENV_FROM_BEING_REMOVED: bool = cfg!(windows);

impl Runner {
    /// Lock the Python requirements the `pyproject.toml` in `project_directory` declares with
    /// the uv this runtime was handed, refused in uv's own words when they cannot be resolved.
    /// A runtime never handed a uv locks nothing, and the project's next load resolves them.
    pub fn lock_the_python_requirements_of_the_project_in(
        &self,
        project_directory: &Path,
    ) -> std::result::Result<(), String> {
        match self
            .engine_resources_shared_by_every_project
            .runtime_unit_uv_executable
            .get()
        {
            Some(runtime_unit_uv) => {
                lock_the_projects_python_requirements_with_the_runtime_unit_uv(
                    project_directory,
                    runtime_unit_uv,
                    &self.packages_this_runtime_unit_carries(),
                )
            }
            None => Ok(()),
        }
    }

    /// Where the Core Nodes project the runtime unit carries is, when this runtime was handed a
    /// lend and its unit carries one.
    pub fn the_core_nodes_project_directory_this_runtime_carries(&self) -> Option<PathBuf> {
        self.packages_this_runtime_unit_carries()
            .core_nodes_project_directory
    }

    /// What the runtime unit carries beside this runtime's lend, nothing when it was handed no
    /// lend.
    pub(super) fn packages_this_runtime_unit_carries(&self) -> PackagesTheRuntimeUnitCarries {
        self.engine_resources_shared_by_every_project
            .node_interpreter_lend_directory
            .get()
            .map(PackagesTheRuntimeUnitCarries::beside_the_lend)
            .unwrap_or_default()
    }

    /// Make the `.venv` of the project in `project_directory` current with the
    /// uv this runtime was handed and the first-party modules beside its lend,
    /// its sync reported to `report_of_the_venv_sync` when one is given. What the runtime unit
    /// carries is declared in the project before its first-party packages are moved to this
    /// runtime's version, so the move locks against this runtime's wheels and never the last
    /// one's. Given `from_scratch`, the project is brought to this runtime from nothing: its
    /// unrecorded import folders are moved to the Trash when `from_scratch` says so, its first-party
    /// packages are moved whatever its history holds, a move that fails failing the making, its
    /// `.venv` is removed and made again, on Windows once its loaded comps have ended, and the
    /// project is recorded updated with this
    /// runtime's version.
    pub(super) fn make_the_projects_venv(
        &self,
        project_directory: &Path,
        from_scratch: Option<ProjectLoadedFromScratch>,
        is_interrupted: &dyn Fn() -> bool,
        report_of_the_venv_sync: Option<ProjectActionVenvSyncReport>,
    ) -> std::result::Result<(), ProjectVenvNotMade> {
        refuse_a_project_directory_no_venv_is_made_in(project_directory)?;
        let packages_this_runtime_unit_carries = self.packages_this_runtime_unit_carries();
        let runtime_unit_uv = self
            .engine_resources_shared_by_every_project
            .runtime_unit_uv_executable
            .get();
        if let Some(from_scratch) = from_scratch {
            fail_a_from_scratch_making_by_a_runtime_given_no_uv(
                project_directory,
                runtime_unit_uv,
            )?;
            if from_scratch.removes_unrecorded_import_folders {
                move_the_unrecorded_import_folders_of_the_project_to_the_trash(project_directory)?;
            }
        }
        declare_what_the_runtime_unit_carries_in_the_project(
            project_directory,
            &packages_this_runtime_unit_carries,
        )?;
        if let Some(runtime_unit_uv) = runtime_unit_uv.filter(|uv| uv.is_file()) {
            let history = self
                .engine_resources_shared_by_every_project
                .project_history_recording_first_party_package_moves
                .lock()
                .clone();
            move_the_projects_first_party_packages_to_the_runtime_version(
                project_directory,
                runtime_unit_uv,
                THIS_RUNTIME_VERSION,
                &packages_this_runtime_unit_carries,
                FirstPartyPackageMove::of_a_load_from_scratch(from_scratch.is_some()),
                history.as_deref(),
                is_interrupted,
            )?;
        }
        match from_scratch {
            None => make_the_declared_projects_venv_current_with_the_runtime_unit_uv(
                project_directory,
                runtime_unit_uv,
                &packages_this_runtime_unit_carries,
                is_interrupted,
                report_of_the_venv_sync,
            ),
            Some(_) => {
                if A_RUNNING_NODE_KEEPS_ITS_VENV_FROM_BEING_REMOVED {
                    self.unload_every_comp_running_from_the_venv_of(project_directory);
                }
                make_the_declared_projects_venv_from_scratch_with_the_runtime_unit_uv(
                    project_directory,
                    runtime_unit_uv,
                    &packages_this_runtime_unit_carries,
                    is_interrupted,
                    report_of_the_venv_sync,
                )?;
                if let Err(not_recorded) =
                    record_the_project_updated_with_this_runtime(project_directory)
                {
                    tracing::warn!(
                        "{} was brought to this runtime, and that was not recorded in its \
                         `{PROJECT_RUNTIME_DIRECTORY}`, so it still reads as updated with an \
                         earlier one: {not_recorded}",
                        project_directory.display()
                    );
                }
                Ok(())
            }
        }
    }

    /// Unload each loaded comp of the project in `project_directory`, whose nodes run from its
    /// `.venv`, keeping its record for the load that follows. A comp that lives with the host
    /// process is left for that load to refuse.
    pub(super) fn unload_every_comp_running_from_the_venv_of(&self, project_directory: &Path) {
        let _one_project_action_at_a_time =
            self.project_actions.one_project_action_at_a_time.lock();
        let running_from_the_venv: Vec<_> = self
            .every_loaded_project()
            .into_iter()
            .filter(|loaded| the_same_directory(loaded.project_directory(), project_directory))
            .filter(|loaded| loaded.holding() != LoadedProjectHolding::LivesWithTheHostProcess)
            .collect();
        unload_every_project_an_action_took_back(
            &running_from_the_venv,
            "its .venv is made again from nothing",
        );
    }

    /// Queue the making current of the `.venv` of the project in `project_directory` on its
    /// project action queue, answering the action's id at once: the venv is made, or synced
    /// again when what it was synced with changed, as a load makes it, and no project is read,
    /// loaded, started or unloaded. Refused, with nothing queued, for a directory not named by
    /// its absolute path.
    pub fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<ProjectActionQueued> {
        let project_directory = the_absolute_project_directory_resolved(project_directory)?;
        let queue_of_each_project = &self.project_actions.project_action_queue_of_each_project;
        let action_id = queue_of_each_project.next_action_id(
            self.engine_resources_shared_by_every_project
                .runtime_id
                .as_str(),
        );
        let action = ProjectLifecycleAction {
            action_id: action_id.clone(),
            project_directory: project_directory.clone(),
            kind: ProjectLifecycleActionKind::MakeTheVenvCurrent,
            state: ProjectLifecycleActionState::Queued,
            step: None,
            venv_sync: None,
            comps: Vec::new(),
            failed_because: None,
        };
        Ok(queue_of_each_project.queue_the_project_action(
            action,
            Box::new(move |runner: &Runner| {
                runner.make_the_projects_venv_current_for_its_project_action(
                    &action_id,
                    &project_directory,
                );
            }),
            &self.tokio_handle(),
        ))
    }

    /// Run the making current of the venv the project action `action_id` queued of the project
    /// in `project_directory`, and finish the action, failed for why the venv was not made.
    pub(super) fn make_the_projects_venv_current_for_its_project_action(
        &self,
        action_id: &str,
        project_directory: &Path,
    ) {
        let progress = self.progress_of_the_project_action(action_id);
        progress.is_on(ProjectLifecycleActionStep::MakingTheVenv);
        let made = self.make_the_projects_venv(
            project_directory,
            None,
            &|| progress.is_interrupted(),
            Some(progress.report_of_the_next_venv_sync()),
        );
        progress.finish(match made {
            Ok(()) => Ok(Vec::new()),
            Err(ProjectVenvNotMade::Refused(refusal)) => Err(refusal.to_string()),
            Err(ProjectVenvNotMade::Failed { failed_because }) => Err(failed_because),
        });
    }
}

/// Move each folder under the `imports/` of the project in `project_directory` that its
/// project file records no import in to this machine's Trash, so its owner can put it back,
/// each named in the log. A directory holding no project is left for the load to refuse.
fn move_the_unrecorded_import_folders_of_the_project_to_the_trash(
    project_directory: &Path,
) -> std::result::Result<(), ProjectVenvNotMade> {
    let Ok(project_file) = TatolabProjectFile::read_from_project_directory(project_directory)
    else {
        return Ok(());
    };
    for folder in every_unrecorded_import_folder_in(project_directory, &project_file) {
        let unrecorded_import_folder = project_directory
            .join(PROJECT_IMPORTS_DIRECTORY)
            .join(&folder);
        move_a_folder_to_the_trash(&unrecorded_import_folder).map_err(|not_moved| {
            ProjectVenvNotMade::Failed {
                failed_because: format!(
                    "{}, which the project file records no import in, was not moved to the \
                     Trash: {not_moved}",
                    unrecorded_import_folder.display()
                ),
            }
        })?;
        tracing::info!(
            "moved {} to the Trash: the project file records no import there",
            unrecorded_import_folder.display()
        );
    }
    Ok(())
}

/// The project directory whose `.venv` holds `interpreter` as its own; `None`
/// when it is not one.
pub(super) fn the_project_directory_whose_venv_holds(interpreter: &Path) -> Option<PathBuf> {
    let project_directory = interpreter.parent()?.parent()?.parent()?;
    (interpreter == the_projects_venv_interpreter(project_directory))
        .then(|| project_directory.to_path_buf())
}
