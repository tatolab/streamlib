// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The projects a read or an edit names: each loaded project as it is loaded, and each project the
//! runtime lists and has not loaded held from its graph document alone, so its graph is read
//! and edited as a loaded project's is.

use super::recorded_project_reload::the_graph_the_document_of_the_comp_at_holds;
use super::*;
use crate::core::descriptors::NodeDescriptor;
use crate::core::runtime::RuntimeOperations;
use crate::core::runtime::runtime::tear_down_a_project_that_never_entered_the_table;
use parking_lot::MutexGuard;

/// The projects a read or an edit names, each as the runtime operations it answers through:
/// a loaded project as it is loaded, and a project the runtime lists and has not loaded held
/// from its graph document alone. While it holds a comp from its document no project action
/// runs, so no load reads that document, or enters that comp in the table, before an edit
/// made through it is in the document.
pub struct ProjectsToReadOrEdit<'runner> {
    runtime_operations_of_each_project: HashMap<String, Arc<dyn RuntimeOperations>>,
    each_project_of_this_runtime: HashMap<String, Arc<LoadedProjectInThisRuntime>>,
    held_from_their_documents_alone: Vec<CompHeldFromItsDocumentAlone>,
    no_project_action_while_any_is_held: Option<MutexGuard<'runner, ()>>,
}

impl ProjectsToReadOrEdit<'_> {
    /// Projects each already loaded, as `runtime_operations_of_each_project` answers them.
    pub fn of_projects_each_loaded(
        runtime_operations_of_each_project: HashMap<String, Arc<dyn RuntimeOperations>>,
    ) -> Self {
        Self {
            runtime_operations_of_each_project,
            each_project_of_this_runtime: HashMap::new(),
            held_from_their_documents_alone: Vec::new(),
            no_project_action_while_any_is_held: None,
        }
    }

    /// The runtime operations of the project `project_id`; refused for a project these were not
    /// asked for.
    pub fn runtime_operations_of(&self, project_id: &str) -> Result<Arc<dyn RuntimeOperations>> {
        self.runtime_operations_of_each_project
            .get(project_id)
            .cloned()
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "the project `{project_id}` is not among the projects asked for to read or edit"
                ))
            })
    }

    /// The node types the project `project_id` resolves: a loaded project's as it is loaded, and,
    /// for one held from its graph document alone, the native ones and the views its project
    /// brings, as none of its node code is read. Refused for a project these were not asked for.
    pub(in crate::core::runtime) fn node_catalog_of(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.each_project_of_this_runtime
            .get(project_id)
            .map(|project| project.node_types_this_project_resolves().node_catalog())
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "the project `{project_id}` is not among the projects asked for to read or edit"
                ))
            })
    }

    fn hold(&mut self, project_id: &str, project: Arc<LoadedProjectInThisRuntime>) {
        self.runtime_operations_of_each_project.insert(
            project_id.to_owned(),
            Arc::clone(&project) as Arc<dyn RuntimeOperations>,
        );
        self.each_project_of_this_runtime
            .insert(project_id.to_owned(), project);
    }
}

impl Drop for ProjectsToReadOrEdit<'_> {
    fn drop(&mut self) {
        self.runtime_operations_of_each_project.clear();
        self.each_project_of_this_runtime.clear();
        for held in self.held_from_their_documents_alone.drain(..) {
            tear_down_a_project_that_never_entered_the_table(&held.project);
        }
        self.no_project_action_while_any_is_held.take();
    }
}

/// A comp the runtime lists and has not loaded — its project still preparing, closed, or
/// its load given up — held from its graph document, reading none of its node code,
/// so each node is held as a placeholder of its type, drawn from the graph as written. It is
/// never entered in the project table and runs nothing.
struct CompHeldFromItsDocumentAlone {
    project: Arc<LoadedProjectInThisRuntime>,
}

impl Runner {
    /// The projects `project_ids` names, to read or edit: each loaded project as it is loaded, and
    /// each comp this runtime lists and has not loaded held from its graph document alone.
    /// Refused for a project this runtime does not hold; for one an earlier runtime recorded,
    /// which names no document; and for one whose document holds no graph.
    pub fn the_projects_to_read_or_edit(
        &self,
        project_ids: &[String],
    ) -> Result<ProjectsToReadOrEdit<'_>> {
        let each_loaded: Option<Vec<Arc<LoadedProjectInThisRuntime>>> = project_ids
            .iter()
            .map(|project_id| self.loaded_project_of_the_id_when_loaded(project_id))
            .collect();
        if let Some(each_loaded) = each_loaded {
            let mut projects = ProjectsToReadOrEdit::of_projects_each_loaded(HashMap::new());
            for (project_id, loaded) in project_ids.iter().zip(each_loaded) {
                projects.hold(project_id, loaded);
            }
            return Ok(projects);
        }
        // One of them is not loaded: resolve every one of them while no project action runs, so
        // none is loaded or unloaded between its lookup and the edits made through it.
        let mut projects = ProjectsToReadOrEdit::of_projects_each_loaded(HashMap::new());
        projects.no_project_action_while_any_is_held =
            Some(self.project_actions.one_project_action_at_a_time.lock());
        for project_id in project_ids {
            if projects
                .runtime_operations_of_each_project
                .contains_key(project_id)
            {
                continue;
            }
            let project = match self.loaded_project_of_the_id_when_loaded(project_id) {
                Some(loaded) => loaded,
                None => {
                    let held = self.the_comp_held_from_its_document_alone(project_id)?;
                    let project = Arc::clone(&held.project);
                    projects.held_from_their_documents_alone.push(held);
                    project
                }
            };
            projects.hold(project_id, project);
        }
        Ok(projects)
    }

    /// The comp `project_id`, which this runtime lists and has not loaded, held from its graph
    /// document on its own, built while no project action runs.
    fn the_comp_held_from_its_document_alone(
        &self,
        project_id: &str,
    ) -> Result<CompHeldFromItsDocumentAlone> {
        let listing = self
            .list_open_projects()
            .into_iter()
            .find(|listing| listing.project_id == project_id)
            .ok_or_else(|| self.a_project_this_runtime_does_not_hold(project_id))?;
        let Some(project_location) = listing.project_location else {
            return Err(Error::NotFound(format!(
                "the project `{project_id}` was recorded by an earlier runtime, and names no graph \
                 document to hold it from"
            )));
        };
        let graph = the_graph_the_document_of_the_comp_at_holds(&project_location).map_err(
            |why_it_holds_none| {
                Error::Runtime(format!(
                    "the project `{project_id}` is not loaded, and is not held from its graph \
                     document: {why_it_holds_none}"
                ))
            },
        )?;
        let load_options =
            OptionsForLoadingOneProject::at_project_location(project_id, project_location)
                .with_display_name(listing.display_name)
                .reading_none_of_its_node_code(
                    why_a_project_not_loaded_reads_none_of_its_node_code(
                        listing.state,
                        listing.failed_because.as_deref(),
                    ),
                );
        let project = self.build_the_comp_a_load_names(
            load_options,
            LoadedProjectHolding::RecordedByTheRuntime,
        )?;
        self.load_the_graph_into_the_comp(&project, &graph)?;
        project.hold_from_its_document_without_a_start();
        Ok(CompHeldFromItsDocumentAlone { project })
    }
}

/// Why a project the runtime lists in `state`, and has not loaded, reads none of its node code
/// as it is held from its document; `failed_because` is why it failed, when it did.
fn why_a_project_not_loaded_reads_none_of_its_node_code(
    state: OpenProjectListingState,
    failed_because: Option<&str>,
) -> String {
    match (state, failed_because) {
        (OpenProjectListingState::Preparing, _) => {
            "its project is being prepared, so none of its node code is read yet".to_owned()
        }
        (OpenProjectListingState::Closed, _) => {
            "its project is closed, so none of its node code is read".to_owned()
        }
        (_, Some(failed_because)) => {
            format!("it is not loaded, so none of its node code is read: {failed_because}")
        }
        (_, None) => "it is not loaded, so none of its node code is read".to_owned(),
    }
}
