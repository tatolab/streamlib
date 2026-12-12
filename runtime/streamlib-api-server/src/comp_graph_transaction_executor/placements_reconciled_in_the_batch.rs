// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each loaded comp placing a comp a committed transaction changes, brought to the comps
//! it places inside the transaction's batch, so a placement that refuses the edit refuses the
//! whole transaction and leaves every comp and document as it was.

use super::live_application_and_reversal::{ProjectATransactionEdits, the_open_batch_of};
use super::*;
use streamlib_project_repository::{CompDocumentsAnEditStaged, the_comps_a_live_graph_places};

/// Each loaded comp a transaction brought, in its batch, to the comps it places, by its
/// project id, beside what it is put back to when the transaction is refused: a project the
/// transaction names to its graph document as it stood, and any other to its live graph as
/// drawn, each to the comps it placed before.
#[derive(Default)]
pub(super) struct PlacementsReconciledInTheirBatches {
    graph_put_back_to_of_each_project_id: BTreeMap<String, Option<Value>>,
}

impl CompGraphTransactionExecutor<'_> {
    /// The graph document of the comp asset `comp_asset`, whose loaded comp
    /// `project_runtime_operations` runs, as it stands: the one `project_repository` holds, or, with no
    /// repository, the one the comp's live graph renders.
    pub(super) fn the_comp_graph_document_as_it_stands(
        &self,
        project_repository: Option<&ProjectRepository>,
        comp_asset: Uuid,
        project_runtime_operations: &dyn RuntimeOperations,
    ) -> Result<CompGraphDocument, GraphTransactionRefusal> {
        match project_repository {
            Some(project_repository) => Ok(project_repository.comp_graph_document(comp_asset)?),
            None => CompGraphDocument::from_value(
                self.async_runtime
                    .block_on(project_runtime_operations.to_json_async())
                    .map_err(GraphTransactionRefusal::of_the_whole_transaction)?,
            )
            .map_err(GraphTransactionRefusal::of_the_whole_transaction),
        }
    }

    /// The graph document of the comp at `project_location`, whose loaded comp
    /// `project_runtime_operations` runs, as it stands: the one `project_repository` holds when the
    /// comp is of its project, or else the one the comp's live graph renders.
    pub(super) fn the_graph_document_of_a_loaded_comp_as_it_stands(
        &self,
        project_repository: Option<&ProjectRepository>,
        project_location: &ProjectLocation,
        project_runtime_operations: &dyn RuntimeOperations,
    ) -> Result<CompGraphDocument, GraphTransactionRefusal> {
        self.the_comp_graph_document_as_it_stands(
            project_repository
                .filter(|held| held.project_file().project == project_location.project),
            project_location.comp_asset,
            project_runtime_operations,
        )
    }

    /// Each of `loaded`, none a comp `named` names, that places, at any depth, a comp of the
    /// project `project_repository` holds that an edit of the comp assets `edited` can change:
    /// one of them, or one they place, at any depth, as their documents are on disk now.
    pub(super) fn the_placements_an_edit_can_reach(
        &self,
        loaded: Vec<LoadedCompHoldingACompFragment>,
        named: &[String],
        edited: impl IntoIterator<Item = Uuid>,
        project_repository: &ProjectRepository,
    ) -> Vec<LoadedCompHoldingACompFragment> {
        let project = project_repository.project_file().project;
        let mut an_edit_can_change: BTreeSet<Uuid> = BTreeSet::new();
        let mut to_visit: Vec<Uuid> = edited.into_iter().collect();
        while let Some(comp_asset) = to_visit.pop() {
            if !an_edit_can_change.insert(comp_asset) {
                continue;
            }
            if let Ok(document) = project_repository.comp_graph_document(comp_asset) {
                to_visit.extend(comp_assets_of_the_project_a_graph_document_places(
                    &document.to_value(),
                ));
            }
        }
        loaded
            .into_iter()
            .filter(|placement| !named.contains(&placement.project_id))
            .filter(|placement| {
                places_one_of_the_projects(
                    &placement.project_location,
                    &placement.live_graph,
                    None,
                    project_repository,
                    |held_project, comp_asset| {
                        held_project == project && an_edit_can_change.contains(&comp_asset)
                    },
                )
            })
            .collect()
    }

    /// Bring each of `comps` that places, at any depth, a comp whose document the
    /// transaction changes, and each of `taking_their_edits_through_their_staged_graph`, whose
    /// edits place a comp or follow one that does, to the comps it places, inside its batch:
    /// a comp `named` names, or one taking its edits through its staged graph, to its graph as
    /// staged, any other to its live graph as drawn, each comp it places as the transaction has
    /// staged it; each is recorded in `reconciled`. Refused at the first project that refuses, in
    /// that project's words, the projects before it left in `reconciled` to be put back.
    pub(super) fn reconcile_each_placement_in_its_batch(
        &self,
        loaded_projects: &BTreeMap<String, ProjectATransactionEdits>,
        named: &[String],
        taking_their_edits_through_their_staged_graph: &BTreeSet<String>,
        staged: StagedGraphsAPlacementReads<'_>,
        project_repository: &ProjectRepository,
        reconciled: &mut PlacementsReconciledInTheirBatches,
    ) -> Result<(), GraphTransactionRefusal> {
        let StagedGraphsAPlacementReads {
            staged_graph_of_each_comp_not_running,
            comps_the_running_project_holds_as_staged,
        } = staged;
        let comp_documents_the_edit_changed = the_comp_documents_the_transaction_changes(
            loaded_projects,
            staged_graph_of_each_comp_not_running,
            project_repository,
        )?;
        for (project_id, loaded_project) in loaded_projects {
            let takes_its_edits_through_its_staged_graph =
                taking_their_edits_through_their_staged_graph.contains(project_id);
            let places_a_changed_project = || {
                self.async_runtime
                    .block_on(loaded_project.project_runtime_operations.to_json_async())
                    .is_ok_and(|live_graph| {
                        places_one_of_the_projects(
                            &loaded_project.project_location,
                            &live_graph,
                            Some(&loaded_project.staged_graph.to_value()),
                            project_repository,
                            |project, comp_asset| {
                                comp_documents_the_edit_changed.holds(project, comp_asset)
                                    && !a_top_level_comp_the_running_project_holds_as_staged(
                                        &loaded_project.staged_graph,
                                        comp_asset,
                                        comps_the_running_project_holds_as_staged,
                                        staged_graph_of_each_comp_not_running,
                                    )
                            },
                        )
                    })
            };
            if !takes_its_edits_through_its_staged_graph && !places_a_changed_project() {
                continue;
            }
            // A comp the transaction names, or one taking its edits through its staged graph,
            // is brought to its graph as staged, which holds each edit of its own that places a
            // comp or follows one; any other to its live graph as drawn, which holds what only
            // it runs.
            let (graph_document, graph_put_back_to) =
                if named.contains(project_id) || takes_its_edits_through_its_staged_graph {
                    (
                        Some(loaded_project.staged_graph.to_value()),
                        Some(
                            self.the_graph_document_of_a_loaded_comp_as_it_stands(
                                Some(project_repository),
                                &loaded_project.project_location,
                                loaded_project.project_runtime_operations.as_ref(),
                            )?
                            .to_value(),
                        ),
                    )
                } else {
                    (None, None)
                };
            let graph_edit_batch = the_open_batch_of(loaded_projects, project_id)
                .map_err(GraphTransactionRefusal::of_the_whole_transaction)?;
            reconciled
                .graph_put_back_to_of_each_project_id
                .insert(project_id.clone(), graph_put_back_to);
            self.async_runtime
                .block_on(
                    graph_edit_batch.reconcile_the_live_graph_to_the_comps_an_edit_staged(
                        graph_document,
                        &comp_documents_the_edit_changed,
                    ),
                )
                .map_err(GraphTransactionRefusal::of_the_whole_transaction)?;
        }
        Ok(())
    }

    /// Put back what a refused transaction ran: each edit of `applied_live` reversed, then each
    /// running comp of `reconciled` brought back to what it records, each comp it places as
    /// its document is on disk, which the refused transaction left as it was.
    pub(super) fn put_back_what_the_refused_transaction_ran(
        &self,
        loaded_projects: &BTreeMap<String, ProjectATransactionEdits>,
        applied_live: Vec<(String, OneOperationAppliedLive)>,
        reconciled: PlacementsReconciledInTheirBatches,
    ) {
        self.reverse_what_was_applied_live(loaded_projects, applied_live);
        for (project_id, graph_put_back_to) in reconciled.graph_put_back_to_of_each_project_id {
            let Some(loaded_project) = loaded_projects.get(&project_id) else {
                continue;
            };
            let put_back = Arc::clone(&loaded_project.project_runtime_operations)
                .open_a_graph_edit_batch()
                .and_then(|batch| {
                    self.async_runtime.block_on(
                        batch.reconcile_the_live_graph_to_the_comps_an_edit_staged(
                            graph_put_back_to,
                            &CompDocumentsAnEditStaged::default(),
                        ),
                    )?;
                    batch.close().map_err(|refused| refused.refusal)
                });
            if let Err(not_put_back) = put_back {
                tracing::error!(
                    loaded_project = %project_id,
                    %not_put_back,
                    "a comp a refused transaction brought to the comps it places was not put \
                     back to the comps it placed before"
                );
            }
        }
    }
}

/// Whether the loaded comp at `project_location` places, at any depth, a comp `is_one`
/// holds: one its live graph `live_graph` places, or, for a comp of the project
/// `project_repository` holds, one its graph document, `staged_graph` or else the one on disk,
/// places through that project's comps as their documents are on disk now.
fn places_one_of_the_projects(
    project_location: &ProjectLocation,
    live_graph: &Value,
    staged_graph: Option<&Value>,
    project_repository: &ProjectRepository,
    is_one: impl Fn(Uuid, Uuid) -> bool,
) -> bool {
    if the_comps_a_live_graph_places(live_graph, project_location.project)
        .into_iter()
        .any(|(project, comp_asset)| is_one(project, comp_asset))
    {
        return true;
    }
    let project = project_repository.project_file().project;
    if project_location.project != project {
        return false;
    }
    let document = match staged_graph {
        Some(staged_graph) => staged_graph.clone(),
        None => match project_repository.comp_graph_document(project_location.comp_asset) {
            Ok(document) => document.to_value(),
            Err(_) => return false,
        },
    };
    let mut reached = BTreeSet::new();
    let mut to_visit: Vec<Uuid> = comp_assets_of_the_project_a_graph_document_places(&document)
        .into_iter()
        .collect();
    while let Some(placed_comp) = to_visit.pop() {
        if !reached.insert(placed_comp) {
            continue;
        }
        if is_one(project, placed_comp) {
            return true;
        }
        if let Ok(placed_graph) = project_repository.comp_graph_document(placed_comp) {
            to_visit.extend(comp_assets_of_the_project_a_graph_document_places(
                &placed_graph.to_value(),
            ));
        }
    }
    false
}

/// The graphs a transaction has staged that a reconcile of its placements reads: the graph of
/// each comp it edits that is not running, and each comp the running project holds as staged.
#[derive(Clone, Copy)]
pub(super) struct StagedGraphsAPlacementReads<'staged> {
    pub(super) staged_graph_of_each_comp_not_running: &'staged BTreeMap<Uuid, CompGraphDocument>,
    pub(super) comps_the_running_project_holds_as_staged:
        &'staged BTreeMap<Uuid, Option<CompGraphDocument>>,
}

impl WhatTheTransactionHasStaged<'_> {
    /// What this transaction has staged that a reconcile of its placements reads.
    pub(super) fn the_graphs_a_placement_reads(&self) -> StagedGraphsAPlacementReads<'_> {
        StagedGraphsAPlacementReads {
            staged_graph_of_each_comp_not_running: &self.staged_graph_of_each_comp_not_running,
            comps_the_running_project_holds_as_staged: &self
                .comps_the_running_project_holds_as_staged,
        }
    }
}

/// Whether `comp` is a comp the open project whose root is `root` places at its top level, which
/// no other comp places, and whose every edit of the transaction was made on the running
/// project, so it holds the comp as the transaction staged it.
fn a_top_level_comp_the_running_project_holds_as_staged(
    root: &CompGraphDocument,
    comp: Uuid,
    comps_the_running_project_holds_as_staged: &BTreeMap<Uuid, Option<CompGraphDocument>>,
    staged_graph_of_each_comp_not_running: &BTreeMap<Uuid, CompGraphDocument>,
) -> bool {
    root.is_a_projects_root()
        && root.node(comp).is_ok()
        && comps_the_running_project_holds_as_staged
            .get(&comp)
            .and_then(Option::as_ref)
            .is_some_and(|held| staged_graph_of_each_comp_not_running.get(&comp) == Some(held))
}

/// The graph document of each comp of the project `project_repository` holds that the
/// transaction changes, a loaded one's and one not running, as the transaction has staged it.
fn the_comp_documents_the_transaction_changes(
    loaded_projects: &BTreeMap<String, ProjectATransactionEdits>,
    staged_graph_of_each_comp_not_running: &BTreeMap<Uuid, CompGraphDocument>,
    project_repository: &ProjectRepository,
) -> Result<CompDocumentsAnEditStaged, GraphTransactionRefusal> {
    let project = project_repository.project_file().project;
    let name_of_each_comp: HashMap<Uuid, String> = project_repository
        .assets()?
        .into_iter()
        .filter(|asset| asset.kind == ProjectAssetKind::Comp)
        .map(|asset| (asset.asset, asset.path.comp_name().to_owned()))
        .collect();
    // A comp not running staged beside a loaded one of the same comp asset holds the
    // edits made through a placement of it, so it is staged last.
    let staged_graph_of_each_comp = loaded_projects
        .values()
        .filter(|loaded_project| loaded_project.project_location.project == project)
        .map(|loaded_project| {
            (
                loaded_project.project_location.comp_asset,
                &loaded_project.staged_graph,
            )
        })
        .chain(
            staged_graph_of_each_comp_not_running
                .iter()
                .map(|(comp_asset, document)| (*comp_asset, document)),
        );
    let mut changed = CompDocumentsAnEditStaged::default();
    for (comp_asset, staged_graph) in staged_graph_of_each_comp {
        let staged_graph = staged_graph.to_value();
        if project_repository
            .comp_graph_document(comp_asset)
            .is_ok_and(|on_disk| on_disk.to_value() == staged_graph)
        {
            continue;
        }
        let comp_name = name_of_each_comp
            .get(&comp_asset)
            .cloned()
            .unwrap_or_else(|| comp_asset.to_string());
        changed.stage(project, comp_asset, comp_name, staged_graph);
    }
    Ok(changed)
}
