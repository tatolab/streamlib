// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What undo, redo and the pending changes need of a project's history, replayed once from its
//! first commit and then from each commit after the last one replayed.

use std::cell::Ref;

use super::placed_comp_ports::PortsPlacedCompsDeclareNow;
use super::*;
use crate::comp_graph_placed_comp_ports::holds_a_port_named_by_a_uuid;
use crate::project_history_repository::CommitsNewerThanAKnownOne;

/// One transaction a stack holds, its operations left in the commit that records it.
pub(super) struct TransactionHeld {
    pub(super) transaction: Uuid,
    /// The commit that records it.
    pub(super) commit: String,
    /// The edit it is, or the edit it is a redo of.
    edit: Uuid,
    /// How many transactions history records before it.
    position: usize,
    /// Who made it, naming the request it was made for; a redo belongs to the request of the
    /// edit it reapplies.
    pub(super) author: Arc<ProjectTransactionAuthor>,
}

/// One transaction made for a request and not accepted since, with the operations the pending
/// change it is of comes to, so no read of that change reads its commit.
pub(super) struct TransactionNotAcceptedSince {
    pub(super) held: Arc<TransactionHeld>,
    /// Its operations as history records them.
    operations_as_recorded: Box<[ProjectOperation]>,
    /// Whether an operation names a port by the UUID of a placed comp's interface node, so it
    /// reads as that comp declares the port now.
    names_a_port_by_a_uuid: bool,
}

impl TransactionNotAcceptedSince {
    /// Hand `follow` each of its operations, in order, each link onto a placed comp naming its
    /// port as `ports` has the placed comp declare it now.
    pub(super) fn follow_each_operation(
        &self,
        ports: &PortsPlacedCompsDeclareNow<'_>,
        mut follow: impl FnMut(&ProjectOperation),
    ) -> Result<(), ProjectRepositoryRefusal> {
        for operation in &self.operations_as_recorded {
            if self.names_a_port_by_a_uuid {
                let mut operation = operation.clone();
                ports.name_each_port_as_declared_now(&mut operation)?;
                follow(&operation);
            } else {
                follow(operation);
            }
        }
        Ok(())
    }
}

/// One author's transactions an undo reverses and a redo reapplies, each newest last.
#[derive(Default)]
struct UndoAndRedoStacksOfOneAuthor {
    undoable: Vec<Arc<TransactionHeld>>,
    redoable: Vec<Arc<TransactionHeld>>,
}

/// Where an edit stands, and the transaction that left it there: itself or its latest redo.
struct WhereAnEditStands {
    undo_state: ProjectTransactionUndoState,
    left_there_by: Uuid,
}

/// A project's history replayed up to one commit.
#[derive(Default)]
pub(super) struct HistoryReplayed {
    /// The commit it is replayed up to, `None` before the first.
    up_to_commit: Option<String>,
    transaction_count: usize,
    /// Every author's stacks, in the order the authors first appear in history.
    stacks: Vec<(ProjectTransactionAuthor, UndoAndRedoStacksOfOneAuthor)>,
    where_each_edit_stands: HashMap<Uuid, WhereAnEditStands>,
    edit_each_redo_reapplies: HashMap<Uuid, Uuid>,
    /// What each undo of a whole change took back, that undo itself not undone.
    taken_back_by_each_undo_of_a_change: HashMap<Uuid, Vec<Uuid>>,
    /// Each transaction not undone that was made for a request not accepted since, by its
    /// position in history.
    not_accepted_since: BTreeMap<usize, TransactionNotAcceptedSince>,
}

impl HistoryReplayed {
    /// Follow `applied`, history's next transaction: an edit clears what its author could redo.
    fn follow(&mut self, applied: AppliedProjectTransaction) {
        let lineage = applied.transaction.lineage();
        let AppliedProjectTransaction {
            transaction:
                ProjectTransaction {
                    transaction,
                    author,
                    operations,
                    ..
                },
            commit,
            ..
        } = applied;
        let position = self.transaction_count;
        self.transaction_count += 1;
        let stacks_position = self
            .stacks
            .iter()
            .position(|(held, _)| held.is_the_author(&author))
            .unwrap_or_else(|| {
                self.stacks
                    .push((author.clone(), UndoAndRedoStacksOfOneAuthor::default()));
                self.stacks.len() - 1
            });
        let stacks = &mut self.stacks[stacks_position].1;
        let now_undoable = match lineage {
            ProjectTransactionLineage::NewEdit | ProjectTransactionLineage::TakingBack(_) => {
                for no_longer_redoable in stacks.redoable.drain(..) {
                    self.where_each_edit_stands.insert(
                        no_longer_redoable.edit,
                        WhereAnEditStands {
                            undo_state: ProjectTransactionUndoState::UndoneNotRedoable,
                            left_there_by: no_longer_redoable.transaction,
                        },
                    );
                }
                if let ProjectTransactionLineage::TakingBack(taken_back) = lineage {
                    self.taken_back_by_each_undo_of_a_change
                        .insert(transaction, taken_back);
                }
                TransactionHeld {
                    transaction,
                    commit,
                    edit: transaction,
                    position,
                    author: stacks
                        .undoable
                        .last()
                        .filter(|held| *held.author == author)
                        .map_or_else(|| Arc::new(author), |held| Arc::clone(&held.author)),
                }
            }
            ProjectTransactionLineage::UndoOf(undone) => {
                if let Some(undone_at) = stacks
                    .undoable
                    .iter()
                    .rposition(|held| held.transaction == undone)
                {
                    let undone = stacks.undoable.remove(undone_at);
                    self.taken_back_by_each_undo_of_a_change
                        .remove(&undone.transaction);
                    self.not_accepted_since.remove(&undone.position);
                    self.where_each_edit_stands.insert(
                        undone.edit,
                        WhereAnEditStands {
                            undo_state: ProjectTransactionUndoState::UndoneRedoable,
                            left_there_by: undone.transaction,
                        },
                    );
                    stacks.redoable.push(undone);
                }
                return;
            }
            ProjectTransactionLineage::RedoOf(redone) => {
                let edit = self
                    .edit_each_redo_reapplies
                    .get(&redone)
                    .copied()
                    .unwrap_or(redone);
                self.edit_each_redo_reapplies.insert(transaction, edit);
                let Some(redone_at) = stacks
                    .redoable
                    .iter()
                    .rposition(|held| held.transaction == redone)
                else {
                    return;
                };
                TransactionHeld {
                    transaction,
                    commit,
                    edit,
                    position,
                    author: Arc::clone(&stacks.redoable.remove(redone_at).author),
                }
            }
            ProjectTransactionLineage::AcceptanceOf(change) => {
                self.not_accepted_since.retain(|_, not_accepted| {
                    not_accepted
                        .held
                        .author
                        .request
                        .as_ref()
                        .is_none_or(|request| request.id != change)
                });
                return;
            }
        };
        self.where_each_edit_stands.insert(
            now_undoable.edit,
            WhereAnEditStands {
                undo_state: ProjectTransactionUndoState::Applied,
                left_there_by: now_undoable.transaction,
            },
        );
        let now_undoable = Arc::new(now_undoable);
        if now_undoable.author.request.is_some() {
            self.not_accepted_since.insert(
                position,
                TransactionNotAcceptedSince {
                    held: Arc::clone(&now_undoable),
                    names_a_port_by_a_uuid: operations.iter().any(|operation| {
                        serde_json::to_value(operation)
                            .map_or(true, |operation| holds_a_port_named_by_a_uuid(&operation))
                    }),
                    operations_as_recorded: operations.into_boxed_slice(),
                },
            );
        }
        stacks.undoable.push(now_undoable);
    }

    /// The transaction `author`'s next undo reverses: what the undo of a whole change took back
    /// is not undone again.
    pub(super) fn the_next_undone_by(
        &self,
        author: &ProjectTransactionAuthor,
    ) -> Option<&TransactionHeld> {
        let taken_back = self.each_transaction_taken_back();
        self.the_stacks_of(author)?
            .undoable
            .iter()
            .rfind(|held| !taken_back.contains(&held.transaction))
            .map(Arc::as_ref)
    }

    /// The transaction `author`'s next redo reapplies.
    pub(super) fn the_next_redone_by(
        &self,
        author: &ProjectTransactionAuthor,
    ) -> Option<&TransactionHeld> {
        self.the_stacks_of(author)?.redoable.last().map(Arc::as_ref)
    }

    fn the_stacks_of(
        &self,
        author: &ProjectTransactionAuthor,
    ) -> Option<&UndoAndRedoStacksOfOneAuthor> {
        self.stacks
            .iter()
            .find(|(held, _)| held.is_the_author(author))
            .map(|(_, stacks)| stacks)
    }

    /// Each transaction in force made for a request not accepted since, oldest first.
    pub(super) fn each_in_force_and_not_accepted_since(
        &self,
    ) -> impl Iterator<Item = &TransactionNotAcceptedSince> {
        let taken_back = self.each_transaction_taken_back();
        self.not_accepted_since
            .values()
            .filter(move |not_accepted| !taken_back.contains(&not_accepted.held.transaction))
    }

    /// Each edit and each redo in history.
    pub(super) fn each_edit_and_redo(&self) -> impl Iterator<Item = Uuid> {
        self.where_each_edit_stands
            .keys()
            .chain(self.edit_each_redo_reapplies.keys())
            .copied()
    }

    /// Where each of `transactions` that is an edit or a redo stands, an edit and every redo of
    /// it standing together.
    pub(super) fn the_undo_state_of(
        &self,
        transactions: impl Iterator<Item = Uuid>,
    ) -> HashMap<Uuid, ProjectTransactionUndoState> {
        let taken_back = self.each_transaction_taken_back();
        transactions
            .filter_map(|transaction| {
                let edit_reapplied = self.edit_each_redo_reapplies.get(&transaction);
                let stands = self
                    .where_each_edit_stands
                    .get(edit_reapplied.unwrap_or(&transaction));
                let undo_state = match stands {
                    None if edit_reapplied.is_none() => return None,
                    None => ProjectTransactionUndoState::UndoneNotRedoable,
                    Some(stands)
                        if stands.undo_state == ProjectTransactionUndoState::Applied
                            && taken_back.contains(&stands.left_there_by) =>
                    {
                        ProjectTransactionUndoState::UndoneNotRedoable
                    }
                    Some(stands) => stands.undo_state,
                };
                Some((transaction, undo_state))
            })
            .collect()
    }

    /// Each transaction the undo of a whole change took back, that undo itself neither undone
    /// nor taken back.
    fn each_transaction_taken_back(&self) -> HashSet<Uuid> {
        let mut taken_back: HashSet<Uuid> = HashSet::new();
        // A transaction only ever takes back earlier ones, so each pass settles one more level.
        loop {
            let now_taken_back: HashSet<Uuid> = self
                .taken_back_by_each_undo_of_a_change
                .iter()
                .filter(|(undo, _)| !taken_back.contains(*undo))
                .flat_map(|(_, taken_back)| taken_back.iter().copied())
                .collect();
            if now_taken_back == taken_back {
                return taken_back;
            }
            taken_back = now_taken_back;
        }
    }
}

impl ProjectRepository {
    /// The project's history replayed up to its newest commit as it is on disk now: from the
    /// commit last replayed where the newest still follows it, and from the first where another
    /// program rewrote what came before.
    pub(super) fn the_history_replayed(
        &self,
    ) -> Result<Ref<'_, HistoryReplayed>, ProjectRepositoryRefusal> {
        let CommitsNewerThanAKnownOne {
            newest_first,
            follow_the_known_one,
        } = self
            .history
            .commits_newer_than(self.history_replayed.borrow().up_to_commit.as_deref())?;
        if !follow_the_known_one || !newest_first.is_empty() {
            let up_to_commit = newest_first.first().map(|newest| newest.commit.clone());
            // Every trailer is read before any is followed, so one that cannot be read leaves
            // the replay as it was.
            let applied_newest_first = newest_first
                .into_iter()
                .filter_map(the_applied_transaction_a_commit_records)
                .collect::<Result<Vec<_>, _>>()?;
            let mut replayed = self.history_replayed.borrow_mut();
            if !follow_the_known_one {
                *replayed = HistoryReplayed::default();
            }
            for applied in applied_newest_first.into_iter().rev() {
                replayed.follow(applied);
            }
            replayed.up_to_commit = up_to_commit;
        }
        Ok(self.history_replayed.borrow())
    }

    /// The transaction `held` names, read back from its commit.
    pub(super) fn the_transaction_held(
        &self,
        held: &TransactionHeld,
        ports: &PortsPlacedCompsDeclareNow<'_>,
    ) -> Result<AppliedProjectTransaction, ProjectRepositoryRefusal> {
        let history_commit = self.history.commit_named(&held.commit)?;
        let applied =
            the_applied_transaction_a_commit_records(history_commit).ok_or_else(|| {
                ProjectRepositoryRefusal::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("the commit {} no longer records a transaction", held.commit),
                ))
            })??;
        ports.the_transaction_as_read_now(applied)
    }
}

#[cfg(test)]
mod tests;
