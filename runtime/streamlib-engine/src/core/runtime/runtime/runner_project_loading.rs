// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Loading projects into the engine, finding a loaded one, and the refusals a load can meet.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::core::graph::graph_snapshot::GraphSnapshot;
use crate::core::graph::names_listed_for_a_refusal;
use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::{
    LoadedProjectInThisRuntime, LoadedProjectNaming,
};
use crate::core::runtime::projects_loaded_in_this_runtime::project_actions_of_this_runtime::LoadedProjectHolding;
use crate::core::{Error, Result};

use super::{
    LOAD_UNDER_ANOTHER_PROJECT_ID_IN_CODE, OptionsForLoadingOneProject,
    ProjectLoadObservingInterrupts, Runner, a_project_id_already_loaded_refusal,
    tear_down_a_project_that_never_entered_the_table, the_cast_project_id_a_load_names,
    walk_a_project_being_loaded_to_the_machines_shutdown_level, what_interrupted_a_load,
};

impl Runner {
    /// Load `graph` as a project: built in a scope of its own and published to
    /// the project table only once every node and link is in.
    ///
    /// The comp's id — `load_options`' key, else the graph's name, cast
    /// URL-safe — is refused when it casts to nothing, when there is none, and
    /// when a comp of that id is loaded; a graph holding no node loads as an
    /// empty project. A load refused anywhere after that is torn down through the
    /// project's own stop and inserts nothing.
    pub fn load_comp_from_graph_snapshot(
        &self,
        graph: &GraphSnapshot,
        load_options: OptionsForLoadingOneProject,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        let project = self.build_the_comp_a_load_names(
            load_options,
            LoadedProjectHolding::LivesWithTheHostProcess,
        )?;
        self.load_the_graph_into_the_comp(&project, graph)?;
        self.insert_a_complete_project(project)
    }

    /// Load `graph` as a comp on a thread of its own while this one watches
    /// for a machine shutdown request. Once one is seen the project being
    /// loaded — which is in no table the machine's walk reaches — is walked to
    /// the machine's level and its describes interrupted. A load a machine
    /// shutdown cut short is abandoned without a refusal.
    pub fn load_comp_from_graph_snapshot_unless_a_machine_shutdown_is_requested(
        &self,
        graph: &GraphSnapshot,
        load_options: OptionsForLoadingOneProject,
    ) -> Result<ProjectLoadObservingInterrupts> {
        self.load_project_held_as_unless_interrupted(
            graph,
            load_options,
            LoadedProjectHolding::LivesWithTheHostProcess,
            &crate::core::runtime::is_the_machines_shutdown_requested,
        )
    }

    /// [`Self::load_comp_from_graph_snapshot_unless_a_machine_shutdown_is_requested`],
    /// the project held as `holding` from the moment it enters the table, the
    /// load abandoned once `is_interrupted` reports true.
    pub(in crate::core::runtime) fn load_project_held_as_unless_interrupted(
        &self,
        graph: &GraphSnapshot,
        load_options: OptionsForLoadingOneProject,
        holding: LoadedProjectHolding,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Result<ProjectLoadObservingInterrupts> {
        use std::sync::mpsc::RecvTimeoutError;

        use crate::core::runtime::RUNTIME_SHUTDOWN_REQUEST_OBSERVATION_POLL_INTERVAL;

        let project = match self.build_the_comp_a_load_names(load_options, holding) {
            Ok(project) => project,
            // Read after the build, so an interrupt landing during it abandons
            // the load rather than refusing it.
            Err(build_refusal) if is_interrupted() => {
                tracing::info!(
                    "{} before the project loaded, so it was never loaded; building it reported: \
                     {build_refusal}",
                    what_interrupted_a_load()
                );
                return Ok(ProjectLoadObservingInterrupts::AbandonedForAnInterrupt);
            }
            Err(build_refusal) => return Err(build_refusal),
        };
        let load_outcome = std::thread::scope(|scope| {
            // Never sent on: the loading thread's end drops it, a panic included.
            let (load_ended_sender, load_ended_receiver) = std::sync::mpsc::channel::<()>();
            let project_being_loaded = &project;
            let loading = scope.spawn(move || {
                let load_outcome = self.load_the_graph_into_the_comp(project_being_loaded, graph);
                drop(load_ended_sender);
                load_outcome
            });
            loop {
                // Repeated, because the load forgets an interrupt that lands
                // before it begins.
                if is_interrupted() {
                    walk_a_project_being_loaded_to_the_machines_shutdown_level(&project);
                }
                if let Err(RecvTimeoutError::Disconnected) = load_ended_receiver
                    .recv_timeout(RUNTIME_SHUTDOWN_REQUEST_OBSERVATION_POLL_INTERVAL)
                {
                    break;
                }
            }
            loading
                .join()
                .unwrap_or_else(|load_panic| std::panic::resume_unwind(load_panic))
        });

        if !is_interrupted() {
            load_outcome?;
            return self
                .insert_a_complete_project(project)
                .map(ProjectLoadObservingInterrupts::Loaded);
        }
        match load_outcome {
            Ok(()) => {
                tracing::info!(
                    "{} while the project `{}` loaded, so it was never loaded or started",
                    what_interrupted_a_load(),
                    project.project_id()
                );
                tear_down_a_project_that_never_entered_the_table(&project);
            }
            Err(interrupted_load) => tracing::info!(
                "{} while the project loaded, so it was never started; the interrupted load \
                 reported: {interrupted_load}",
                what_interrupted_a_load()
            ),
        }
        Ok(ProjectLoadObservingInterrupts::AbandonedForAnInterrupt)
    }

    /// Load an empty project a Rust host builds in code, published to the
    /// project table at once. `load_options` must name it.
    pub fn load_an_empty_project(
        &self,
        load_options: OptionsForLoadingOneProject,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.load_an_empty_project_with_its_teardown_watchdog_budget(
            load_options,
            crate::core::runtime::ENGINE_TEARDOWN_WATCHDOG_BUDGET,
        )
    }

    /// Load an empty project whose teardown watchdog fires after
    /// `teardown_watchdog_budget` rather than the engine's budget.
    #[cfg(test)]
    pub(crate) fn load_an_empty_project_whose_teardown_watchdog_fires_after(
        &self,
        load_options: OptionsForLoadingOneProject,
        teardown_watchdog_budget: Duration,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.load_an_empty_project_with_its_teardown_watchdog_budget(
            load_options,
            teardown_watchdog_budget,
        )
    }

    pub(super) fn load_an_empty_project_with_its_teardown_watchdog_budget(
        &self,
        load_options: OptionsForLoadingOneProject,
        teardown_watchdog_budget: Duration,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.refuse_a_load_while_the_machine_shuts_down(&load_options.project_id)?;
        let project_id = the_cast_project_id_a_load_names(&load_options.project_id)?;
        let project = self.build_a_project(
            project_id,
            load_options,
            teardown_watchdog_budget,
            LoadedProjectHolding::LivesWithTheHostProcess,
        )?;
        self.insert_a_complete_project(project)
    }

    /// The loaded project whose id is exactly `project_id`, refused naming the
    /// ids of the projects that are loaded.
    pub fn loaded_project_of_the_id(
        &self,
        project_id: &str,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.loaded_project_of_the_id_when_loaded(project_id)
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "no project with the id `{project_id}` is loaded in this runtime. Loaded: {}",
                    self.loaded_project_ids_listed_for_a_refusal()
                ))
            })
    }

    /// The loaded project whose id is exactly `project_id`, if one is loaded.
    pub(in crate::core::runtime) fn loaded_project_of_the_id_when_loaded(
        &self,
        project_id: &str,
    ) -> Option<Arc<LoadedProjectInThisRuntime>> {
        self.engine_resources_shared_by_every_project
            .loaded_project_of_the_id_when_loaded(project_id)
    }

    /// Every loaded project, read under one lock of the project table.
    pub fn every_loaded_project(&self) -> Vec<Arc<LoadedProjectInThisRuntime>> {
        self.engine_resources_shared_by_every_project
            .every_loaded_project()
    }

    /// The ids of the loaded projects, in order.
    pub fn ids_of_the_loaded_projects(&self) -> Vec<String> {
        self.engine_resources_shared_by_every_project
            .projects_loaded_in_this_runtime
            .lock()
            .keys()
            .cloned()
            .collect()
    }

    pub(in crate::core::runtime) fn build_the_comp_a_load_names(
        &self,
        load_options: OptionsForLoadingOneProject,
        holding: LoadedProjectHolding,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.refuse_a_load_while_the_machine_shuts_down(&load_options.project_id)?;
        let project_id = the_cast_project_id_a_load_names(&load_options.project_id)?;
        self.build_a_project(
            project_id,
            load_options,
            crate::core::runtime::ENGINE_TEARDOWN_WATCHDOG_BUDGET,
            holding,
        )
    }

    pub(super) fn build_a_project(
        &self,
        project_id: String,
        load_options: OptionsForLoadingOneProject,
        teardown_watchdog_budget: Duration,
        holding: LoadedProjectHolding,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        self.refuse_a_load_once_the_engine_is_shut_down(&project_id)?;
        self.refuse_a_project_id_already_loaded(&project_id)?;
        let project_directory = load_options.resolved_project_directory(&project_id)?;
        let why_none_of_its_node_code_is_read = load_options.why_none_of_its_node_code_is_read;
        let project_time_held = load_options.project_time_held;
        let project = LoadedProjectInThisRuntime::new(
            Arc::clone(&self.engine_resources_shared_by_every_project),
            LoadedProjectNaming {
                display_name: load_options
                    .display_name
                    .unwrap_or_else(|| project_id.clone()),
                project_id,
                project_location: load_options.project_location,
            },
            project_directory,
            load_options.project_environment,
            load_options.capture_device_access_prompting,
            teardown_watchdog_budget,
            holding,
            project_time_held,
        )?;
        if let Some(why_none_of_its_node_code_is_read) = why_none_of_its_node_code_is_read {
            project
                .node_types_this_project_resolves()
                .hold_every_node_type_as_a_placeholder_reading_no_node_code(
                    why_none_of_its_node_code_is_read,
                );
        }
        Ok(project)
    }

    /// Load `graph` into `project`, which is not in the table; a refused load
    /// tears the project down through its own stop.
    pub(in crate::core::runtime) fn load_the_graph_into_the_comp(
        &self,
        project: &Arc<LoadedProjectInThisRuntime>,
        graph: &GraphSnapshot,
    ) -> Result<()> {
        let lend_directory = self
            .engine_resources_shared_by_every_project
            .node_interpreter_lend_directory
            .get();
        if let Err(load_refusal) = project.load_graph_snapshot_into_this_comp(graph, lend_directory)
        {
            tear_down_a_project_that_never_entered_the_table(project);
            return Err(load_refusal);
        }
        Ok(())
    }

    pub(super) fn insert_a_complete_project(
        &self,
        project: Arc<LoadedProjectInThisRuntime>,
    ) -> Result<Arc<LoadedProjectInThisRuntime>> {
        let mut projects = self
            .engine_resources_shared_by_every_project
            .projects_loaded_in_this_runtime
            .lock();
        if let Err(refusal) = self.refuse_a_load_once_the_engine_is_shut_down(project.project_id())
        {
            drop(projects);
            tear_down_a_project_that_never_entered_the_table(&project);
            return Err(refusal);
        }
        if let Some(first) = projects.get(project.project_id()) {
            let refusal =
                a_project_id_already_loaded_refusal(first, LOAD_UNDER_ANOTHER_PROJECT_ID_IN_CODE);
            drop(projects);
            tear_down_a_project_that_never_entered_the_table(&project);
            return Err(refusal);
        }
        projects.insert(project.project_id().to_string(), Arc::clone(&project));
        Ok(project)
    }

    pub(super) fn refuse_a_project_id_already_loaded(&self, project_id: &str) -> Result<()> {
        match self
            .engine_resources_shared_by_every_project
            .projects_loaded_in_this_runtime
            .lock()
            .get(project_id)
        {
            Some(first) => Err(a_project_id_already_loaded_refusal(
                first,
                LOAD_UNDER_ANOTHER_PROJECT_ID_IN_CODE,
            )),
            None => Ok(()),
        }
    }

    pub(super) fn refuse_a_load_once_the_engine_is_shut_down(
        &self,
        project_id: &str,
    ) -> Result<()> {
        if !self
            .engine_resources_shared_by_every_project
            .shut_down
            .load(Ordering::SeqCst)
        {
            return Ok(());
        }
        Err(Error::Runtime(format!(
            "the project `{project_id}` was not loaded: this runtime's engine has shut down; \
             build a new one to load it"
        )))
    }

    pub(super) fn refuse_a_load_while_the_machine_shuts_down(
        &self,
        requested_project_id: &str,
    ) -> Result<()> {
        if !crate::core::runtime::is_the_machines_shutdown_requested() {
            return Ok(());
        }
        Err(Error::Runtime(format!(
            "the project `{requested_project_id}` was not loaded: the machine is shutting every \
             project down"
        )))
    }

    pub(in crate::core::runtime) fn loaded_project_ids_listed_for_a_refusal(&self) -> String {
        names_listed_for_a_refusal(self.ids_of_the_loaded_projects(), "none")
    }
}
