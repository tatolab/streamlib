// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The edits an author made for one request, held as one change until it is accepted or undone.
//! History alone says which they are: each names its request, and an acceptance or an undo is a
//! transaction of its own.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    PendingChangeLinkOnTheWire, PendingChangeNodeOnTheWire, PendingChangeOnTheWire,
    PendingChangeValueOnTheWire,
};

use super::*;
use crate::comp_graph_document::{
    CompGraphDocumentLink, CompGraphDocumentNode, CompGraphOperation, the_input_value_held_on,
};
use crate::project_comp_document::give_each_comp_a_uuid_of_its_own;
use crate::project_transaction::{ProjectTransactionAuthorKind, ProjectTransactionRequest};

mod what_the_edits_come_to;

use what_the_edits_come_to::{ValueChanged, WhatTheEditsComeTo};

/// One input value of a change, named to be put back: the comp by its asset's UUID, the node,
/// the input, and the member where the change names one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueOfAChange {
    /// The comp whose graph the node is in.
    pub comp: Uuid,
    /// The node.
    pub node: Uuid,
    /// The input.
    pub input: String,
    /// The member of a bundle input.
    pub member: Option<String>,
}

/// The transactions in force made for one request since it was last accepted, oldest first.
struct TransactionsOfAChange {
    request: ProjectTransactionRequest,
    transactions: Vec<AppliedProjectTransaction>,
}

impl TransactionsOfAChange {
    fn what_it_comes_to(&self) -> WhatTheEditsComeTo {
        let mut come_to = WhatTheEditsComeTo::default();
        for applied in &self.transactions {
            for operation in &applied.transaction.operations {
                come_to.follow(operation);
            }
        }
        come_to
    }
}

impl ProjectRepository {
    /// Each change neither accepted nor undone, by its first edit, oldest first.
    pub fn the_pending_changes(
        &self,
    ) -> Result<Vec<PendingChangeOnTheWire>, ProjectRepositoryRefusal> {
        self.the_transactions_of_each_pending_change()?
            .iter()
            .map(|change| self.a_pending_change_on_the_wire(change))
            .collect()
    }

    /// Accept the pending change `change` as `author`: its edits stay, and it is pending no
    /// more. Recorded as a transaction that edits nothing.
    pub fn accept_change(
        &mut self,
        author: &ProjectTransactionAuthor,
        idempotency_key: Option<&ProjectActionIdempotencyKey>,
        change: &str,
    ) -> Result<ProjectActionApplyOutcome, ProjectRepositoryRefusal> {
        if let Some(applied_before) =
            self.the_transaction_applied_under_a_key_the_caller_sent(idempotency_key)?
        {
            return Ok(ProjectActionApplyOutcome::AppliedBeforeUnderItsKey(
                applied_before,
            ));
        }
        self.the_transactions_of_the_pending_change(change)?;
        self.apply_and_commit_project_operations(
            author,
            idempotency_key,
            Vec::new(),
            Vec::new(),
            ProjectTransactionLineage::AcceptanceOf(change.to_owned()),
        )
        .map(ProjectActionApplyOutcome::AppliedNow)
    }

    /// The undo of the whole pending change `change`, as one transaction: the inverse of each
    /// of its edits, the latest first.
    pub fn undo_of_the_change(
        &self,
        change: &str,
    ) -> Result<ProjectTransactionReversal, ProjectRepositoryRefusal> {
        let transactions = self
            .the_transactions_of_the_pending_change(change)?
            .transactions;
        Ok(ProjectTransactionReversal {
            operations: with_each_file_put_back_once(
                transactions
                    .iter()
                    .rev()
                    .flat_map(|applied| applied.transaction.inverse_operations.iter().cloned())
                    .collect(),
            ),
            lineage: ProjectTransactionLineage::TakingBack(
                transactions
                    .iter()
                    .map(|applied| applied.transaction.transaction)
                    .collect(),
            ),
        })
    }

    /// An edit setting each of `values` to what it held before the pending change `change`,
    /// the rest of the change left as it is; a value that holds it already is left out.
    pub fn values_put_back_to_before_the_change(
        &self,
        change: &str,
        values: &[ValueOfAChange],
    ) -> Result<ProjectTransactionReversal, ProjectRepositoryRefusal> {
        let come_to = self
            .the_transactions_of_the_pending_change(change)?
            .what_it_comes_to();
        let mut operations = Vec::new();
        for value in values {
            let changed = come_to
                .values_changed()
                .find(|changed| {
                    changed.comp == value.comp
                        && changed.node == value.node
                        && changed.input == value.input
                        && changed.member == value.member
                })
                .ok_or_else(|| ProjectRepositoryRefusal::ChangeSetNoSuchValue {
                    change: change.to_owned(),
                    node: value.node,
                    input: value.input.clone(),
                })?;
            let node = self
                .comp_graph_document(changed.comp)?
                .node(changed.node)
                .map_err(|why| ProjectRepositoryRefusal::GraphOperationRefused {
                    path: changed.comp.to_string(),
                    why: why.to_string(),
                })?;
            if the_value_now(&node, changed) == changed.old {
                continue;
            }
            operations.push(ProjectOperation::CompGraph(GraphOperationOnAComp {
                comp: changed.comp,
                graph_operation: CompGraphOperation::set_node_input_value_of(
                    &node,
                    changed.input.clone(),
                    changed.member.clone(),
                    changed.old.clone(),
                ),
            }));
        }
        if operations.is_empty() {
            return Err(ProjectRepositoryRefusal::EachValueAlreadyPutBack(
                change.to_owned(),
            ));
        }
        Ok(ProjectTransactionReversal {
            operations,
            lineage: ProjectTransactionLineage::NewEdit,
        })
    }

    /// Duplicate the project into `into`, as [`Self::duplicate_into`] does, with the pending
    /// change `change` undone in the duplicate, named `<name> before` and each comp of it under
    /// a UUID of its own, so the two run side by side and an edit naming a comp reaches one of
    /// them; nothing left at `into` where the change cannot be undone. An edit made before the
    /// duplicate names a comp by its UUID in this project, so it is not undone in the duplicate.
    pub fn duplicate_before_the_change_into(
        &self,
        change: &str,
        into: &Path,
        author: &ProjectTransactionAuthor,
    ) -> Result<Self, ProjectRepositoryRefusal> {
        let undo = self.undo_of_the_change(change)?;
        let mut duplicate = self.duplicate_into(into, author)?;
        let mut operations = undo.operations;
        operations.push(ProjectOperation::ProjectSettings(
            ProjectSettingsAction::SetProjectName {
                name: format!("{} before", self.project_file.name),
            }
            .operation_against(&duplicate.project_file),
        ));
        let undone = duplicate.apply_and_commit_project_operations(
            author,
            None,
            Vec::new(),
            operations,
            undo.lineage,
        );
        drop(duplicate);
        let before =
            undone.and_then(|_| Self::with_each_comp_under_a_uuid_of_its_own(into, author));
        if before.is_err() {
            let _ = streamlib_runtime_client_contract::once_no_program_holds_it::remove_a_folder_once_no_program_holds_it(into);
        }
        before
    }

    /// The copied project at `project_directory`, each of its comps given a new UUID, committed
    /// by `author`.
    fn with_each_comp_under_a_uuid_of_its_own(
        project_directory: &Path,
        author: &ProjectTransactionAuthor,
    ) -> Result<Self, ProjectRepositoryRefusal> {
        give_each_comp_a_uuid_of_its_own(project_directory)?;
        let copy = Self::open(project_directory)?;
        copy.history.commit_project_files(
            &copy.tracked_files(&copy.assets_by_uuid)?,
            author,
            "duplicate_project_before_change: each comp under a UUID of its own",
        )?;
        Ok(copy)
    }

    fn the_transactions_of_the_pending_change(
        &self,
        change: &str,
    ) -> Result<TransactionsOfAChange, ProjectRepositoryRefusal> {
        self.the_transactions_of_each_pending_change()?
            .into_iter()
            .find(|held| held.request.id == change)
            .ok_or_else(|| ProjectRepositoryRefusal::NoSuchPendingChange(change.to_owned()))
    }

    /// The transactions of each change that has one in force since it was last accepted. A redo
    /// belongs to the request of the edit it reapplies.
    fn the_transactions_of_each_pending_change(
        &self,
    ) -> Result<Vec<TransactionsOfAChange>, ProjectRepositoryRefusal> {
        let mut transactions = self.applied_transactions_newest_first(usize::MAX)?;
        transactions.reverse();
        let mut stacks_of_each_author = UndoAndRedoStacksOfEachAuthor::default();
        let mut request_of_each_transaction: HashMap<Uuid, ProjectTransactionRequest> =
            HashMap::new();
        let mut position_in_history: HashMap<Uuid, usize> = HashMap::new();
        let mut accepted_at: HashMap<String, usize> = HashMap::new();
        for (position, applied) in transactions.into_iter().enumerate() {
            let transaction = applied.transaction.transaction;
            position_in_history.insert(transaction, position);
            let request = match applied.transaction.lineage() {
                ProjectTransactionLineage::NewEdit | ProjectTransactionLineage::TakingBack(_) => {
                    applied.transaction.author.request.clone()
                }
                ProjectTransactionLineage::RedoOf(redone) => {
                    request_of_each_transaction.get(&redone).cloned()
                }
                ProjectTransactionLineage::AcceptanceOf(change) => {
                    accepted_at.insert(change, position);
                    None
                }
                ProjectTransactionLineage::UndoOf(_) => None,
            };
            if let Some(request) = request {
                request_of_each_transaction.insert(transaction, request);
            }
            stacks_of_each_author.replay(applied);
        }
        let taken_back = stacks_of_each_author.each_transaction_taken_back();
        let mut in_force: Vec<(usize, AppliedProjectTransaction)> = stacks_of_each_author
            .stacks
            .into_iter()
            .flat_map(|(_, stacks)| stacks.undoable)
            .filter(|applied| !taken_back.contains(&applied.transaction.transaction))
            .map(|applied| {
                (
                    position_in_history[&applied.transaction.transaction],
                    applied,
                )
            })
            .collect();
        in_force.sort_by_key(|(position, _)| *position);
        let mut changes: Vec<TransactionsOfAChange> = Vec::new();
        for (position, applied) in in_force {
            let Some(request) = request_of_each_transaction.get(&applied.transaction.transaction)
            else {
                continue;
            };
            if accepted_at
                .get(&request.id)
                .is_some_and(|accepted| position < *accepted)
            {
                continue;
            }
            match changes
                .iter_mut()
                .find(|change| change.request.id == request.id)
            {
                Some(change) => change.transactions.push(applied),
                None => changes.push(TransactionsOfAChange {
                    request: request.clone(),
                    transactions: vec![applied],
                }),
            }
        }
        Ok(changes)
    }

    fn a_pending_change_on_the_wire(
        &self,
        change: &TransactionsOfAChange,
    ) -> Result<PendingChangeOnTheWire, ProjectRepositoryRefusal> {
        let come_to = change.what_it_comes_to();
        let nodes = |nodes: &[(Uuid, CompGraphDocumentNode)]| {
            nodes
                .iter()
                .map(|(comp, node)| PendingChangeNodeOnTheWire {
                    comp: comp.to_string(),
                    node: node.id.to_string(),
                    name: node.name.clone(),
                    node_type: node.node_type.clone(),
                })
                .collect()
        };
        let links = |links: &[(Uuid, CompGraphDocumentLink)]| {
            links
                .iter()
                .map(|(comp, link)| PendingChangeLinkOnTheWire {
                    comp: comp.to_string(),
                    source_node: link.source.node.to_string(),
                    source_port: link.source.port.clone(),
                    source_member: link.source.member.clone(),
                    target_node: link.target.node.to_string(),
                    target_port: link.target.port.clone(),
                    target_member: link.target.member.clone(),
                })
                .collect()
        };
        let mut documents: BTreeMap<Uuid, Option<CompGraphDocument>> = BTreeMap::new();
        let values_changed = come_to
            .values_changed()
            .map(|changed| {
                let node = documents
                    .entry(changed.comp)
                    .or_insert_with(|| self.comp_graph_document(changed.comp).ok())
                    .as_ref()
                    .and_then(|document| document.node(changed.node).ok());
                PendingChangeValueOnTheWire {
                    comp: changed.comp.to_string(),
                    node: changed.node.to_string(),
                    input: changed.input.clone(),
                    member: changed.member.clone(),
                    old_value: changed.old.clone(),
                    new_value: changed.new.clone(),
                    value_now: node.and_then(|node| the_value_now(&node, changed)),
                }
            })
            .collect();
        let author = &change.transactions[0].transaction.author;
        Ok(PendingChangeOnTheWire {
            change: change.request.id.clone(),
            request_text: change.request.text.clone(),
            author_kind: match author.kind {
                ProjectTransactionAuthorKind::Person => "person",
                ProjectTransactionAuthorKind::Agent => "agent",
                ProjectTransactionAuthorKind::Runtime => "runtime",
            }
            .to_owned(),
            author_name: author.name.clone(),
            transactions: change
                .transactions
                .iter()
                .map(|applied| applied.transaction.transaction.to_string())
                .collect(),
            nodes_added: nodes(&come_to.nodes_added),
            nodes_removed: nodes(&come_to.nodes_removed),
            links_added: links(&come_to.links_added),
            links_removed: links(&come_to.links_removed),
            values_changed,
            other_operations: come_to
                .other_operations
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
        })
    }
}

fn the_value_now(node: &CompGraphDocumentNode, changed: &ValueChanged) -> Option<Value> {
    the_input_value_held_on(
        &node.input_values,
        &changed.input,
        changed.member.as_deref(),
    )
    .cloned()
}

/// `operations` with every operation on one file but the last left out, that last one saying
/// whether a file is at its path before them all: a file is written or taken out once, however
/// many edits are undone.
fn with_each_file_put_back_once(operations: Vec<ProjectOperation>) -> Vec<ProjectOperation> {
    let mut a_file_is_there: BTreeMap<String, bool> = BTreeMap::new();
    let mut last_of_each_file: BTreeMap<String, usize> = BTreeMap::new();
    for (position, operation) in operations.iter().enumerate() {
        let ProjectOperation::File(file_operation) = operation else {
            continue;
        };
        let path = file_operation.path().as_str().to_owned();
        a_file_is_there
            .entry(path.clone())
            .or_insert(match file_operation {
                ProjectFileOperation::WriteProjectFile {
                    replaced_a_file, ..
                } => *replaced_a_file,
                ProjectFileOperation::RemoveProjectFile { .. } => true,
            });
        last_of_each_file.insert(path, position);
    }
    operations
        .into_iter()
        .enumerate()
        .filter_map(|(position, operation)| {
            let ProjectOperation::File(file_operation) = operation else {
                return Some(operation);
            };
            let path = file_operation.path().as_str();
            if last_of_each_file.get(path) != Some(&position) {
                return None;
            }
            let there = a_file_is_there.get(path).copied().unwrap_or_default();
            match file_operation {
                ProjectFileOperation::WriteProjectFile { path, content, .. } => {
                    Some(ProjectFileOperation::WriteProjectFile {
                        path,
                        content,
                        replaced_a_file: there,
                    })
                }
                ProjectFileOperation::RemoveProjectFile { .. } if !there => None,
                taken_out => Some(taken_out),
            }
            .map(ProjectOperation::File)
        })
        .collect()
}
