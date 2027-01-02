// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl ProjectRepository {
    /// The undo `author`'s latest transaction not yet undone asks for: its inverse.
    pub fn undo_by(
        &self,
        author: &ProjectTransactionAuthor,
    ) -> Result<ProjectTransactionReversal, ProjectRepositoryRefusal> {
        let undone = self
            .the_history_replayed()?
            .the_next_undone_by(author)
            .map(|held| {
                self.the_transaction_held(held, &self.the_ports_placed_comps_declare_now()?)
            })
            .transpose()?
            .ok_or_else(|| ProjectRepositoryRefusal::NothingToUndo {
                author: author.name.clone(),
            })?;
        Ok(ProjectTransactionReversal {
            operations: undone.transaction.inverse_operations.clone(),
            lineage: ProjectTransactionLineage::UndoOf(undone.transaction.transaction),
        })
    }

    /// The redo `author`'s latest undo asks for: the operations it undid, each import a staged
    /// copy placed read back from the commit that placed it.
    pub fn redo_by(
        &self,
        author: &ProjectTransactionAuthor,
    ) -> Result<ProjectTransactionReversal, ProjectRepositoryRefusal> {
        let redone = self
            .the_history_replayed()?
            .the_next_redone_by(author)
            .map(|held| {
                self.the_transaction_held(held, &self.the_ports_placed_comps_declare_now()?)
            })
            .transpose()?
            .ok_or_else(|| ProjectRepositoryRefusal::NothingToRedo {
                author: author.name.clone(),
            })?;
        Ok(ProjectTransactionReversal {
            operations: redone
                .transaction
                .operations
                .iter()
                .map(|operation| match operation {
                    ProjectOperation::Import(ProjectImportOperation::PlaceImport {
                        import,
                        replacing,
                        files: ProjectImportFiles::StagedCopy { .. },
                    }) => ProjectOperation::Import(ProjectImportOperation::PlaceImport {
                        import: import.clone(),
                        replacing: replacing.clone(),
                        files: ProjectImportFiles::RecordedAtCommit {
                            commit: redone.commit.clone(),
                        },
                    }),
                    ProjectOperation::File(ProjectFileOperation::WriteProjectFile {
                        path,
                        content: ProjectFileContent::StagedCopy { .. },
                        replaced_a_file,
                    }) => ProjectOperation::File(ProjectFileOperation::WriteProjectFile {
                        path: path.clone(),
                        content: ProjectFileContent::RecordedAtCommit {
                            commit: redone.commit.clone(),
                        },
                        replaced_a_file: *replaced_a_file,
                    }),
                    operation => operation.clone(),
                })
                .collect(),
            lineage: ProjectTransactionLineage::RedoOf(redone.transaction.transaction),
        })
    }

    /// Where each edit and each redo in history stands with its author's undo and redo now, by
    /// transaction; an edit and every redo of it stand together. An undo and an acceptance have
    /// no entry.
    pub fn the_undo_state_of_each_transaction(
        &self,
    ) -> Result<HashMap<Uuid, ProjectTransactionUndoState>, ProjectRepositoryRefusal> {
        let replayed = self.the_history_replayed()?;
        Ok(replayed.the_undo_state_of(replayed.each_edit_and_redo()))
    }

    /// Where each of `transactions` stands, as [`Self::the_undo_state_of_each_transaction`]
    /// answers it for all of history.
    pub fn the_undo_state_of_each_of(
        &self,
        transactions: &[AppliedProjectTransaction],
    ) -> Result<HashMap<Uuid, ProjectTransactionUndoState>, ProjectRepositoryRefusal> {
        Ok(self.the_history_replayed()?.the_undo_state_of(
            transactions
                .iter()
                .map(|applied| applied.transaction.transaction),
        ))
    }
}
