// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::placements_reconciled_in_the_batch::{
    PlacementsReconciledInTheirBatches, StagedGraphsAPlacementReads,
};
use super::*;
use streamlib::sdk::runtime::{GraphEditBatch, HowFarARefusedBatchWasTakenBack};

/// One loaded comp a transaction edits: its operations, where it lives, its graph as the
/// transaction has staged it, and the batch of graph edits it makes on the running comp.
pub(super) struct ProjectATransactionEdits {
    pub(super) project_runtime_operations: Arc<dyn RuntimeOperations>,
    pub(super) project_location: ProjectLocation,
    pub(super) staged_graph: CompGraphDocument,
    graph_edit_batch: GraphEditBatchState,
}

/// Where the batch of graph edits a transaction makes on one running comp stands.
enum GraphEditBatchState {
    /// Open: each graph edit of the comp is applied through it.
    Open(Box<dyn GraphEditBatch>),
    /// Closed, its edits compiled in one commit.
    Closed,
    /// Taken back: whole, which leaves only the values its edits set to reverse, or only as far
    /// as nothing built or wired holds it, since its commit failed after it changed what runs,
    /// which leaves every edit to reverse.
    TakenBack(HowFarARefusedBatchWasTakenBack),
}

impl ProjectATransactionEdits {
    /// The project `project_runtime_operations` serves, at `project_location`, its graph staged as
    /// `staged_graph`, with a batch of graph edits opened on it, once no other writer's is open.
    pub(super) fn new(
        project_runtime_operations: Arc<dyn RuntimeOperations>,
        project_location: ProjectLocation,
        staged_graph: CompGraphDocument,
    ) -> Result<Self, String> {
        let graph_edit_batch = GraphEditBatchState::Open(
            Arc::clone(&project_runtime_operations)
                .open_a_graph_edit_batch()
                .map_err(|refusal| refusal.to_string())?,
        );
        Ok(Self {
            project_runtime_operations,
            project_location,
            staged_graph,
            graph_edit_batch,
        })
    }
}

/// The batch of graph edits open on the comp `project_id` of `comps`, to apply a graph edit
/// through.
pub(super) fn the_open_batch_of<'loaded_projects>(
    loaded_projects: &'loaded_projects BTreeMap<String, ProjectATransactionEdits>,
    project_id: &str,
) -> Result<&'loaded_projects dyn GraphEditBatch, String> {
    match loaded_projects
        .get(project_id)
        .map(|loaded_project| &loaded_project.graph_edit_batch)
    {
        Some(GraphEditBatchState::Open(graph_edit_batch)) => Ok(graph_edit_batch.as_ref()),
        Some(_) => Err(format!(
            "project `{project_id}` holds no batch of graph edits open to apply to"
        )),
        None => Err(format!(
            "project `{project_id}` holds no batch of graph edits"
        )),
    }
}

impl CompGraphTransactionExecutor<'_> {
    /// Apply the undo or redo `reversal_of` names for `author` in the project at
    /// `project_directory`: its graph edits to the running comps, then the whole of it to
    /// the project, recorded as a new transaction.
    pub(crate) fn apply_a_reversal(
        &self,
        project_directory: &std::path::Path,
        author: &ProjectTransactionAuthor,
        idempotency_key: Option<String>,
        reversal_of: impl FnOnce(
            &ProjectRepository,
            &ProjectTransactionAuthor,
        ) -> Result<
            ProjectTransactionReversal,
            streamlib_project_repository::ProjectRepositoryRefusal,
        >,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::ProjectTransactionOnTheWire,
        GraphRequestRefusal,
    > {
        let project_repository = self
            .project_repositories
            .the_project_repository_at(project_directory)?;
        let mut project_repository = project_repository.lock();
        let idempotency_key = the_idempotency_key_a_caller_sent(idempotency_key)?;
        if let Some(applied_before) = project_repository
            .the_transaction_applied_under_a_key_the_caller_sent(idempotency_key.as_ref())?
        {
            let undo_state_of_each_transaction = project_repository
                .the_undo_state_of_each_of(std::slice::from_ref(&applied_before))?;
            return Ok(project_transaction_on_the_wire(
                applied_before,
                &undo_state_of_each_transaction,
            ));
        }
        let reversal = reversal_of(&project_repository, author)?;
        let project = project_repository.project_file().project;
        let project_id_of_each_comp_asset = self.the_project_id_of_each_loaded_comp_asset(project);
        let staged_graph_of_each_comp_asset =
            the_comp_documents_with_the_reversal_applied(&project_repository, &reversal)?;
        let mut loaded_projects: BTreeMap<String, ProjectATransactionEdits> = BTreeMap::new();
        let mut applied_live: Vec<(String, OneOperationAppliedLive)> = Vec::new();
        let mut comps_taking_their_edits_through_their_staged_graph: BTreeSet<String> =
            BTreeSet::new();
        self.refuse_an_input_value_set_its_input_no_longer_takes(
            &project_repository,
            &self.the_project_id_running_each_comp_and_each_loaded_comp_asset(
                project,
                &project_id_of_each_comp_asset,
                &project_repository,
            ),
            &reversal.operations,
        )?;
        // Every batch opens before any edit is applied, in the order of the project ids, so two
        // transactions editing the same projects never each wait on a batch the other holds.
        let comp_assets_a_batch_opens_on: BTreeMap<&String, Uuid> = reversal
            .operations
            .iter()
            .filter_map(|operation| match operation {
                ProjectOperation::CompGraph(GraphOperationOnAComp {
                    comp: loaded_project,
                    ..
                }) => project_id_of_each_comp_asset
                    .get(loaded_project)
                    .map(|project_id| (project_id, *loaded_project)),
                _ => None,
            })
            .collect();
        let mut project_ids_a_batch_opens_on: Vec<String> = comp_assets_a_batch_opens_on
            .keys()
            .map(|project_id| (*project_id).clone())
            .collect();
        // Each loaded project the reversal edits, whether its edits reach it one by one or through
        // its staged graph.
        let project_ids_named: Vec<String> = staged_graph_of_each_comp_asset
            .keys()
            .filter_map(|comp_asset| project_id_of_each_comp_asset.get(comp_asset))
            .cloned()
            .collect();
        // A change the reversal makes as a whole file, an import's or a comp document's, is
        // staged by no batch, so the comps placing what it changes are brought to it once it
        // is recorded.
        let changes_a_whole_file = reversal.operations.iter().any(|operation| {
            matches!(
                operation,
                ProjectOperation::Import(_) | ProjectOperation::CompDocument(_)
            )
        });
        // A reversal also holds a batch open on each loaded project it reaches through a
        // placement, so each is brought to what it places within it, and refuses it whole.
        let mut placements_not_named: BTreeMap<String, LoadedCompHoldingACompFragment> = self
            .the_placements_an_edit_can_reach(
                self.the_loaded_comps_holding_a_comp_fragment_an_edit_reaches(
                    project_repository.project_directory(),
                ),
                &project_ids_a_batch_opens_on,
                staged_graph_of_each_comp_asset.keys().copied(),
                &project_repository,
            )
            .into_iter()
            .map(|placement| (placement.project_id.clone(), placement))
            .collect();
        project_ids_a_batch_opens_on.extend(placements_not_named.keys().cloned());
        project_ids_a_batch_opens_on.sort();
        for project_id in &project_ids_a_batch_opens_on {
            if let Some(placement) = placements_not_named.remove(project_id) {
                let staged_graph = match staged_graph_of_each_comp_asset
                    .get(&placement.project_location.comp_asset)
                    .filter(|_| placement.project_location.project == project)
                {
                    Some(staged_graph) => staged_graph.clone(),
                    None => self
                        .the_graph_document_of_a_loaded_comp_as_it_stands(
                            Some(&project_repository),
                            &placement.project_location,
                            placement.project_runtime_operations.as_ref(),
                        )
                        .map_err(|refused| refused.refusal)?,
                };
                loaded_projects.insert(
                    project_id.clone(),
                    ProjectATransactionEdits::new(
                        placement.project_runtime_operations,
                        placement.project_location,
                        staged_graph,
                    )?,
                );
                continue;
            }
            let comp_asset = comp_assets_a_batch_opens_on[project_id];
            let project_runtime_operations = self
                .operations_on_the_loaded_projects
                .runtime_operations_of_the_project_a_call_names(project_id)?;
            let staged_graph = match staged_graph_of_each_comp_asset.get(&comp_asset) {
                Some(staged_graph) => staged_graph.clone(),
                None => project_repository.comp_graph_document(comp_asset)?,
            };
            loaded_projects.insert(
                project_id.clone(),
                ProjectATransactionEdits::new(
                    project_runtime_operations,
                    ProjectLocation {
                        project_directory: project_repository.project_directory().to_path_buf(),
                        project,
                        comp_asset,
                    },
                    staged_graph,
                )?,
            );
        }
        for operation in &reversal.operations {
            let ProjectOperation::CompGraph(GraphOperationOnAComp {
                comp: loaded_project,
                graph_operation,
            }) = operation
            else {
                continue;
            };
            let Some(project_id) = project_id_of_each_comp_asset.get(loaded_project) else {
                continue;
            };
            if graph_operation.reaches_a_running_project_only_through_its_staged_graph()
                || comps_taking_their_edits_through_their_staged_graph.contains(project_id)
            {
                comps_taking_their_edits_through_their_staged_graph.insert(project_id.clone());
                continue;
            }
            let applied_to_the_running_project = || {
                let graph_edit_batch = the_open_batch_of(&loaded_projects, project_id)?;
                self.async_runtime
                    .block_on(
                        graph_edit_batch.apply_a_comp_graph_operation_live(graph_operation.clone()),
                    )
                    .map_err(GraphRequestRefusal::from)
                    .map(|applied| {
                        (
                            project_id.clone(),
                            OneOperationAppliedLive::replacing_no_live_value(applied),
                        )
                    })
            };
            let applied = applied_to_the_running_project();
            match applied {
                Ok(applied) => applied_live.push(applied),
                Err(refusal) => {
                    take_back_the_graph_edits_of_each_comp(&mut loaded_projects);
                    self.reverse_what_was_applied_live(&loaded_projects, applied_live);
                    return Err(refusal);
                }
            }
        }
        let mut placements_reconciled = PlacementsReconciledInTheirBatches::default();
        if let Err(refused) = self.reconcile_each_placement_in_its_batch(
            &loaded_projects,
            &project_ids_named,
            &comps_taking_their_edits_through_their_staged_graph,
            StagedGraphsAPlacementReads {
                staged_graph_of_each_comp_not_running: &staged_graph_of_each_comp_asset,
                comps_the_running_project_holds_as_staged: &BTreeMap::new(),
            },
            &project_repository,
            &mut placements_reconciled,
        ) {
            take_back_the_graph_edits_of_each_comp(&mut loaded_projects);
            self.put_back_what_the_refused_transaction_ran(
                &loaded_projects,
                applied_live,
                placements_reconciled,
            );
            return Err(refused.refusal);
        }
        if let Err(refusal) = close_the_graph_edits_of_each_comp(&mut loaded_projects) {
            self.put_back_what_the_refused_transaction_ran(
                &loaded_projects,
                applied_live,
                placements_reconciled,
            );
            return Err(refusal);
        }
        match project_repository.apply_project_operations(
            author,
            idempotency_key.as_ref(),
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        ) {
            Ok(outcome) => {
                self.project_repositories
                    .announce_the_transaction_if_applied_now(&project_repository, &outcome);
                let applied = outcome.into_applied_transaction();
                let undo_state_of_each_transaction =
                    project_repository.the_undo_state_of_each_of(std::slice::from_ref(&applied))?;
                let edited_project_directory = project_repository.project_directory().to_path_buf();
                drop(project_repository);
                bring_the_loaded_comps_in_line_with_the_comp_documents_of(
                    self.operations_on_the_loaded_projects,
                    project,
                    &edited_project_directory,
                    &applied.transaction,
                )
                .map_err(|not_in_line| {
                    format!(
                        "the transaction {} applied, and the loaded projects were not brought in \
                         line with it: {not_in_line}",
                        applied.transaction.transaction
                    )
                })?;
                if changes_a_whole_file {
                    self.reconcile_each_loaded_comp_holding_a_comp_fragment(
                        &edited_project_directory,
                    );
                } else {
                    self.operations_on_the_loaded_projects
                        .bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
                            &edited_project_directory,
                        );
                }
                Ok(project_transaction_on_the_wire(
                    applied,
                    &undo_state_of_each_transaction,
                ))
            }
            Err(refusal) => {
                self.put_back_what_the_refused_transaction_ran(
                    &loaded_projects,
                    applied_live,
                    placements_reconciled,
                );
                Err(refusal.into())
            }
        }
    }

    /// Refuse, before any of `operations` is applied, an input value one of them sets on a node
    /// of a running project when the input no longer takes it, as the project resolves the node's
    /// type now: an undo or redo of an edit whose input was taken out since stops there, in the
    /// runtime's words. Each node holds every value an earlier set of `operations` left it.
    fn refuse_an_input_value_set_its_input_no_longer_takes(
        &self,
        project_repository: &ProjectRepository,
        project_id_of_each_comp_asset: &HashMap<Uuid, String>,
        operations: &[ProjectOperation],
    ) -> Result<(), GraphRequestRefusal> {
        let mut node_as_the_operations_leave_it: HashMap<(Uuid, Uuid), CompGraphDocumentNode> =
            HashMap::new();
        for operation in operations {
            let ProjectOperation::CompGraph(GraphOperationOnAComp {
                comp: loaded_project,
                graph_operation:
                    CompGraphOperation::SetNodeInputValue {
                        node,
                        input,
                        member,
                        to,
                        ..
                    },
            }) = operation
            else {
                continue;
            };
            let Some(project_id) = project_id_of_each_comp_asset.get(loaded_project) else {
                continue;
            };
            let held = match node_as_the_operations_leave_it.remove(&(*loaded_project, *node)) {
                Some(held) => Some(held),
                None => project_repository
                    .comp_graph_document(*loaded_project)
                    .ok()
                    .and_then(|document| document.node(*node).ok()),
            };
            let Some(mut set_on) = held.filter(its_input_values_are_checked) else {
                continue;
            };
            let project_runtime_operations = self
                .operations_on_the_loaded_projects
                .runtime_operations_of_the_project_a_call_names(project_id)?;
            // A value an older runtime recorded, or saved, in a form its input's type held then
            // is checked in the form the project applies it in now.
            let ports =
                project_runtime_operations.the_ports_a_node_type_declares(&set_on.node_type);
            let to = match (&ports, member, to) {
                (Some(ports), None, Some(to)) => {
                    ports.input_value_in_the_form_it_takes_now(input, to.clone())
                }
                (_, _, to) => to.clone(),
            };
            if let Some(ports) = &ports {
                set_on.input_values = ports
                    .input_values_under_the_current_names(std::mem::take(&mut set_on.input_values));
            }
            let input_values_after_the_set = input_values_after_the_set(
                &set_on.input_values,
                input,
                member.as_deref(),
                to.as_ref(),
            );
            refuse_a_value_the_input_does_not_take(
                project_runtime_operations.as_ref(),
                &set_on,
                &input_values_after_the_set,
                input,
                member.as_deref(),
                to.as_ref(),
                None,
            )?;
            set_on.input_values = input_values_after_the_set;
            node_as_the_operations_leave_it.insert((*loaded_project, *node), set_on);
        }
        Ok(())
    }

    /// Apply the inverse of each operation of `applied_live`, newest first, to the running
    /// comp it was applied to, setting live again each value set live it replaced, so a
    /// refused transaction leaves the comps as they were. A comp that took back the graph
    /// edits of its batch has only the values they set left to reverse.
    ///
    /// The inverses of one project are applied in one batch: the transaction's own while it is
    /// open, or else one opened to reverse them, so none is judged by a graph the others leave
    /// half reversed and a project's one writer is never waited for while its batch is open.
    pub(super) fn reverse_what_was_applied_live(
        &self,
        loaded_projects: &BTreeMap<String, ProjectATransactionEdits>,
        applied_live: Vec<(String, OneOperationAppliedLive)>,
    ) {
        let applied_live: Vec<(String, OneOperationAppliedLive)> = applied_live
            .into_iter()
            .filter(|(project_id, applied)| {
                loaded_projects
                    .get(project_id)
                    .is_some_and(|loaded_project| {
                        !matches!(
                            loaded_project.graph_edit_batch,
                            GraphEditBatchState::TakenBack(HowFarARefusedBatchWasTakenBack::Whole)
                        ) || sets_a_value_a_take_back_leaves(&applied.operation)
                    })
            })
            .collect();
        let projects_to_reverse_in_a_batch_of_their_own: BTreeSet<String> = applied_live
            .iter()
            .map(|(project_id, _)| project_id)
            .filter(|project_id| the_open_batch_of(loaded_projects, project_id).is_err())
            .cloned()
            .collect();
        let mut batch_reversing_each_project: BTreeMap<String, Box<dyn GraphEditBatch>> =
            BTreeMap::new();
        for project_id in projects_to_reverse_in_a_batch_of_their_own {
            let Some(loaded_project) = loaded_projects.get(&project_id) else {
                continue;
            };
            match Arc::clone(&loaded_project.project_runtime_operations).open_a_graph_edit_batch() {
                Ok(batch) => {
                    batch_reversing_each_project.insert(project_id, batch);
                }
                Err(not_opened) => tracing::error!(
                    loaded_project = %project_id,
                    %not_opened,
                    "no batch of graph edits was opened to reverse a refused graph \
                     transaction; each part of it is reversed on its own"
                ),
            }
        }
        for (project_id, applied) in applied_live.into_iter().rev() {
            let Some(loaded_project) = loaded_projects.get(&project_id) else {
                continue;
            };
            let batch = the_open_batch_of(loaded_projects, &project_id)
                .ok()
                .or_else(|| {
                    batch_reversing_each_project
                        .get(&project_id)
                        .map(|batch| batch.as_ref())
                });
            self.reverse_one_operation_applied_live(
                &project_id,
                loaded_project.project_runtime_operations.as_ref(),
                batch,
                &applied,
            );
        }
        for (project_id, batch) in batch_reversing_each_project {
            if let Err(refused) = batch.close() {
                tracing::error!(
                    loaded_project = %project_id,
                    refusal = %refused.refusal,
                    "could not reverse a refused graph transaction on its running comp"
                );
            }
        }
    }

    /// Reverse `applied` on the running project `project_runtime_operations` serves: apply its inverse,
    /// through `batch` when one is open on the project, then set live again the live value it
    /// replaced, logging a step the comp refuses.
    pub(super) fn reverse_one_operation_applied_live(
        &self,
        project_id: &str,
        project_runtime_operations: &dyn RuntimeOperations,
        batch: Option<&dyn GraphEditBatch>,
        applied: &OneOperationAppliedLive,
    ) {
        let inverse = applied.operation.inverse();
        let reversed = match batch {
            Some(batch) => self
                .async_runtime
                .block_on(batch.apply_a_comp_graph_operation_live(inverse)),
            None => self
                .async_runtime
                .block_on(project_runtime_operations.apply_a_comp_graph_operation_live(inverse)),
        };
        if let Err(not_reversed) = reversed {
            tracing::error!(
                loaded_project = %project_id,
                %not_reversed,
                "could not reverse part of a refused graph transaction on its running comp"
            );
            return;
        }
        if let Some(live_value) = &applied.live_value_it_replaced
            && let Err(not_set_live_again) =
                project_runtime_operations.set_input_values_live(std::slice::from_ref(live_value))
        {
            tracing::error!(
                loaded_project = %project_id,
                node = %live_value.node,
                input = live_value.input,
                ?not_set_live_again,
                "could not set live again a value a refused graph transaction replaced"
            );
        }
    }
}

/// Whether `operation` sets a value a running comp does not take back with the graph edits
/// of a batch: a node's config, input or studio fields.
fn sets_a_value_a_take_back_leaves(operation: &CompGraphOperation) -> bool {
    matches!(
        operation,
        CompGraphOperation::SetNodeConfig { .. }
            | CompGraphOperation::SetNodeInputValue { .. }
            | CompGraphOperation::SetStudioFields { .. }
    )
}

/// Take back the batch of graph edits open on each of `comps`, which compiles none of them.
pub(super) fn take_back_the_graph_edits_of_each_comp(
    loaded_projects: &mut BTreeMap<String, ProjectATransactionEdits>,
) {
    for loaded_project in loaded_projects.values_mut() {
        if let GraphEditBatchState::Open(_) = loaded_project.graph_edit_batch {
            loaded_project.graph_edit_batch =
                GraphEditBatchState::TakenBack(HowFarARefusedBatchWasTakenBack::Whole);
        }
    }
}

/// Close the batch of graph edits open on each of `comps`, every one of them closed: each
/// running comp judges the graph its batch leaves and compiles it in one commit, or takes the
/// batch back, and the transaction is refused as the first running project refuses.
pub(super) fn close_the_graph_edits_of_each_comp(
    loaded_projects: &mut BTreeMap<String, ProjectATransactionEdits>,
) -> Result<(), GraphRequestRefusal> {
    let mut first_refusal = None;
    for loaded_project in loaded_projects.values_mut() {
        let GraphEditBatchState::Open(graph_edit_batch) = std::mem::replace(
            &mut loaded_project.graph_edit_batch,
            GraphEditBatchState::Closed,
        ) else {
            continue;
        };
        if let Err(refused) = graph_edit_batch.close() {
            loaded_project.graph_edit_batch = GraphEditBatchState::TakenBack(refused.taken_back);
            first_refusal.get_or_insert(refused.refusal);
        }
    }
    match first_refusal {
        Some(refusal) => Err(GraphRequestRefusal::from(refusal)),
        None => Ok(()),
    }
}

/// The graph document of each comp asset `reversal` edits or makes: one it makes as the
/// reversal writes it, and any other as the project `project_repository` holds it, each with
/// each of the reversal's graph edits of it applied.
fn the_comp_documents_with_the_reversal_applied(
    project_repository: &ProjectRepository,
    reversal: &ProjectTransactionReversal,
) -> Result<BTreeMap<Uuid, CompGraphDocument>, GraphRequestRefusal> {
    let mut staged: BTreeMap<Uuid, CompGraphDocument> = BTreeMap::new();
    for operation in &reversal.operations {
        if let ProjectOperation::CompDocument(ProjectCompDocumentOperation::CreateCompDocument {
            comp: loaded_project,
            document,
            ..
        }) = operation
        {
            staged.insert(
                *loaded_project,
                CompGraphDocument::from_value(document.clone())?,
            );
            continue;
        }
        let ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp: loaded_project,
            graph_operation,
        }) = operation
        else {
            continue;
        };
        let document = match staged.entry(*loaded_project) {
            std::collections::btree_map::Entry::Occupied(held) => held.into_mut(),
            std::collections::btree_map::Entry::Vacant(vacant) => {
                match project_repository.comp_graph_document(*loaded_project) {
                    Ok(document) => vacant.insert(document),
                    Err(_) => continue,
                }
            }
        };
        document.apply(graph_operation)?;
    }
    Ok(staged)
}
