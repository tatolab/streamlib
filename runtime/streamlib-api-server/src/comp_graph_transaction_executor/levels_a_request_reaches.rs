// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The level of placed comps a graph edit reaches, and the placement it reaches it through.

use super::*;

impl CompGraphTransactionExecutor<'_> {
    /// `placement`, a loaded comp an edit of the project's comps can reach through a
    /// placement, with a batch of graph edits opened on it, its graph staged as it stands.
    pub(super) fn a_placement_with_its_batch_open(
        &self,
        placement: LoadedCompHoldingACompFragment,
        project_repository: Option<&ProjectRepository>,
    ) -> Result<ProjectATransactionEdits, GraphTransactionRefusal> {
        let staged_graph = self.the_graph_document_of_a_loaded_comp_as_it_stands(
            project_repository,
            &placement.project_location,
            placement.project_runtime_operations.as_ref(),
        )?;
        ProjectATransactionEdits::new(
            placement.project_runtime_operations,
            placement.project_location,
            staged_graph,
        )
        .map_err(GraphTransactionRefusal::of_the_whole_transaction)
    }

    /// Whether the level `request`, an action on the loaded project `project_id`, edits holds, as
    /// the transaction has staged it, the node at each end of the link the request names, each
    /// named by its UUID and neither by the `as` of a node this transaction adds.
    pub(super) fn the_level_holds_both_ends_of_the_link_the_request_names(
        &self,
        request: &CompGraphAction,
        project_id: &str,
        staged: &WhatTheTransactionHasStaged<'_>,
    ) -> bool {
        let (CompGraphAction::Connect { source, target, .. }
        | CompGraphAction::Disconnect { source, target, .. }) = request
        else {
            return false;
        };
        let Ok(reached) = self.the_level_a_request_reaches(
            project_id,
            request.level(),
            &staged.projects,
            &staged.staged_graph_of_each_comp_not_running,
            staged.project_repository,
        ) else {
            return false;
        };
        let Ok(level_as_drawn) = reached.the_document_as_drawn() else {
            return false;
        };
        the_level_holds_both_ends_by_uuid(&level_as_drawn, source, target, &staged.node_by_label)
    }

    /// The level of the loaded comp `project_id` that `level`, a path of placed comps,
    /// reaches, as the transaction has staged each document on the way.
    pub(super) fn the_level_a_request_reaches(
        &self,
        project_id: &str,
        level: &[Uuid],
        the_comps: &BTreeMap<String, ProjectATransactionEdits>,
        staged_graph_of_each_comp_not_running: &BTreeMap<Uuid, CompGraphDocument>,
        project_repository: Option<&ProjectRepository>,
    ) -> Result<CompGraphLevelOfAPlacedComp, GraphRequestRefusal> {
        let the_comp = the_comps
            .get(project_id)
            .ok_or_else(|| format!("project `{project_id}` is not loaded"))?;
        the_level_reached(
            the_comp.staged_graph.clone(),
            the_comp.project_location.comp_asset,
            level,
            &|placed_comp| {
                let Some(project_repository) = project_repository else {
                    // A comp the open project's root places runs at a top level of its own, so a
                    // live edit there reads the comp's document as this transaction staged it,
                    // or as it sits in the project.
                    if let Some(staged) = staged_graph_of_each_comp_not_running.get(&placed_comp) {
                        return Ok(staged.clone());
                    }
                    let live_graph = self
                        .async_runtime
                        .block_on(the_comp.project_runtime_operations.to_json_async())
                        .ok();
                    return the_document_of_a_comp_of_the_open_project(
                        &the_comp.project_location,
                        &the_comp.staged_graph,
                        live_graph.as_ref(),
                        placed_comp,
                    )
                    .ok_or_else(|| {
                        format!("an edit inside a placed comp is refused live: {DOCUMENTS_FIRST}")
                            .into()
                    });
                };
                the_staged_graph_of_the_comp(
                    placed_comp,
                    the_comps,
                    staged_graph_of_each_comp_not_running,
                    project_repository,
                )
            },
        )
    }
}

/// The document of the comp `comp` the open project at `location`, whose root document is
/// `root_document`, places at its root, as it runs now: the comp the project's live graph renders inside the node placing it, each live
/// edit so far in it, or else as it sits in the project; `None` for a project that is not open,
/// or a comp it does not place.
pub(super) fn the_document_of_a_comp_of_the_open_project(
    location: &ProjectLocation,
    root_document: &CompGraphDocument,
    live_graph: Option<&Value>,
    comp: Uuid,
) -> Option<CompGraphDocument> {
    if location.comp_asset != location.project || root_document.node(comp).is_err() {
        return None;
    }
    let comp_id = comp.to_string();
    if let Some(as_it_runs) = live_graph
        .and_then(|live_graph| live_graph["nodes"].as_array())
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|node| node["id"].as_str() == Some(comp_id.as_str()))
        })
        .and_then(|placing| placing.get("fragment"))
        .and_then(|fragment| CompGraphDocument::from_value(fragment.clone()).ok())
    {
        return Some(as_it_runs);
    }
    streamlib_project_repository::the_top_level_comp_documents(
        &location.project_directory,
        location.project,
    )
    .ok()?
    .into_iter()
    .find(|comp_document| comp_document.comp_asset(location.project) == comp)
    .and_then(|comp_document| {
        let bytes = comp_document.bytes.ok()?;
        CompGraphDocument::from_value(serde_json::from_slice(&bytes).ok()?).ok()
    })
}

/// The level `level` of placed comps reaches from `document`, the graph document of the
/// comp asset `project`, each placed comp's document as `document_of_the_comp` reads it;
/// refused as that read refuses, or as the path refuses.
pub(super) fn the_level_reached(
    document: CompGraphDocument,
    the_comp: Uuid,
    level: &[Uuid],
    document_of_the_comp: &dyn Fn(Uuid) -> Result<CompGraphDocument, GraphRequestRefusal>,
) -> Result<CompGraphLevelOfAPlacedComp, GraphRequestRefusal> {
    let kept = std::cell::RefCell::new(None);
    document
        .the_level_a_path_of_placed_comps_reaches(the_comp, level, &mut |placed_comp| {
            document_of_the_comp(placed_comp).map_err(|refusal| refusal.words_kept_in(&kept))
        })
        .map_err(|why| GraphRequestRefusal::kept_in_or(&kept, why))
}
