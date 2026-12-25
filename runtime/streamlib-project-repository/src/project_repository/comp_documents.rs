// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::once_no_program_holds_it::{
    read_a_file_if_there_once_no_program_holds_it, read_a_file_once_no_program_holds_it,
    remove_a_file_once_no_program_holds_it,
};

impl ProjectRepository {
    /// Write each staged graph document, as its file is to hold it, at the path its comp
    /// asset holds once the transaction applies, answering what each held before so a refusal
    /// can restore it.
    pub(super) fn write_staged_documents(
        &self,
        staged_assets: &BTreeMap<Uuid, ProjectAsset>,
        staged_documents: &BTreeMap<Uuid, CompGraphDocument>,
    ) -> Result<Vec<ProjectFileAsItWasBeforeAWrite>, ProjectRepositoryRefusal> {
        let mut written_documents = Vec::with_capacity(staged_documents.len());
        for (the_comp, staged_document) in staged_documents {
            let Some(comp_asset) = staged_assets.get(the_comp) else {
                continue;
            };
            let on_disk = comp_asset.path.on_disk_under(&self.project_directory);
            let bytes_before = match read_a_file_if_there_once_no_program_holds_it(&on_disk) {
                Ok(bytes_before) => bytes_before,
                Err(not_read) => {
                    self.restore_written_documents(written_documents);
                    return Err(not_read.into());
                }
            };
            let written = staged_document
                .canonical_bytes()
                .map_err(ProjectRepositoryRefusal::from)
                .and_then(|bytes| write_file_whole(&on_disk, &bytes));
            if let Err(refusal) = written {
                self.restore_written_documents(written_documents);
                return Err(refusal);
            }
            written_documents.push((on_disk, bytes_before));
        }
        Ok(written_documents)
    }

    /// Remove each graph document at `paths`, answering what each held so a refusal can
    /// restore it.
    pub(super) fn take_out_comp_documents(
        &self,
        paths: &BTreeSet<ProjectRelativeAssetPath>,
    ) -> Result<Vec<ProjectFileAsItWasBeforeAWrite>, ProjectRepositoryRefusal> {
        let mut taken_out = Vec::with_capacity(paths.len());
        for path in paths {
            let on_disk = path.on_disk_under(&self.project_directory);
            let removed = read_a_file_once_no_program_holds_it(&on_disk).and_then(|bytes_before| {
                remove_a_file_once_no_program_holds_it(&on_disk).map(|()| bytes_before)
            });
            match removed {
                Ok(bytes_before) => taken_out.push((on_disk, Some(bytes_before))),
                Err(not_removed) => {
                    self.restore_written_documents(taken_out);
                    return Err(not_removed.into());
                }
            }
        }
        Ok(taken_out)
    }

    /// Stage `operation` on the comp assets and their graph documents.
    pub(super) fn apply_operation_to_comp_documents(
        &self,
        staged_assets: &mut BTreeMap<Uuid, ProjectAsset>,
        staged_documents: &mut BTreeMap<Uuid, CompGraphDocument>,
        comp_documents_taken_out: &mut BTreeSet<ProjectRelativeAssetPath>,
        operation: &ProjectCompDocumentOperation,
    ) -> Result<(), ProjectRepositoryRefusal> {
        match operation {
            ProjectCompDocumentOperation::CreateCompDocument {
                comp: the_comp,
                path,
                document,
            } => {
                refuse_a_comp_document_path_without_its_suffix(path)?;
                self.refuse_a_path_through_a_symbolic_link(path)?;
                if let Some(holder) = staged_assets.values().find(|asset| asset.path == *path) {
                    return Err(ProjectRepositoryRefusal::AssetPathHeldByAnotherAsset {
                        path: path.to_string(),
                        holder: holder.asset,
                    });
                }
                if !comp_documents_taken_out.contains(path)
                    && path.on_disk_under(&self.project_directory).exists()
                {
                    return Err(ProjectRepositoryRefusal::AssetPathHoldsAnotherFile {
                        path: path.to_string(),
                    });
                }
                if let Some(earlier) = staged_assets.get(the_comp) {
                    return Err(ProjectRepositoryRefusal::AssetNamedTwice {
                        asset: *the_comp,
                        first: earlier.path.to_string(),
                        second: path.to_string(),
                    });
                }
                let unreadable = |why: String| ProjectRepositoryRefusal::GraphDocumentUnreadable {
                    path: path.to_string(),
                    why,
                };
                if document
                    .get(COMP_DOCUMENT_ASSET_KEY)
                    .and_then(Value::as_str)
                    != Some(the_comp.to_string().as_str())
                {
                    return Err(unreadable(format!(
                        "its `{COMP_DOCUMENT_ASSET_KEY}` does not name its comp asset {the_comp}"
                    )));
                }
                let staged_document =
                    CompGraphDocument::from_value(document.clone()).map_err(unreadable)?;
                let bytes = staged_document.canonical_bytes()?;
                for (node, input_values) in
                    staged_document.input_values_of_every_node_at_every_level()
                {
                    refuse_input_values_referencing_an_asset_the_project_does_not_hold(
                        staged_assets,
                        node,
                        input_values,
                    )?;
                }
                staged_assets.insert(
                    *the_comp,
                    ProjectAsset {
                        asset: *the_comp,
                        kind: ProjectAssetKind::Comp,
                        content_sha256: content_sha256_of(&bytes),
                        content_byte_len: bytes.len() as u64,
                        import_settings: serde_json::Map::new(),
                        path: path.clone(),
                    },
                );
                staged_documents.insert(*the_comp, staged_document);
                comp_documents_taken_out.remove(path);
            }
            ProjectCompDocumentOperation::DeleteCompDocument {
                comp: the_comp,
                path,
                document,
            } => {
                let comp_asset = staged_assets
                    .get(the_comp)
                    .filter(|asset| asset.kind == ProjectAssetKind::Comp && asset.path == *path)
                    .cloned()
                    .ok_or(ProjectRepositoryRefusal::NoSuchProject(*the_comp))?;
                let document_as_it_is = match staged_documents.get(the_comp) {
                    Some(staged_document) => staged_document.clone(),
                    None => self.read_comp_graph_document(staged_assets, *the_comp)?.1,
                };
                let document_as_it_was_written = CompGraphDocument::from_value(document.clone())
                    .map_err(|why| ProjectRepositoryRefusal::GraphDocumentUnreadable {
                        path: path.to_string(),
                        why,
                    })?;
                if document_as_it_is.canonical_bytes()?
                    != document_as_it_was_written.canonical_bytes()?
                {
                    return Err(
                        ProjectRepositoryRefusal::CompDocumentEditedSinceItWasWritten {
                            path: path.to_string(),
                        },
                    );
                }
                self.refuse_deleting_an_asset_a_graph_references(
                    &comp_asset,
                    staged_assets,
                    staged_documents,
                )?;
                staged_assets.remove(the_comp);
                staged_documents.remove(the_comp);
                comp_documents_taken_out.insert(path.clone());
            }
            ProjectCompDocumentOperation::SetCompDisplayName {
                comp: the_comp,
                path,
                from,
                to,
            } => {
                if !staged_assets.get(the_comp).is_some_and(|asset| {
                    asset.kind == ProjectAssetKind::Comp && asset.path == *path
                }) {
                    return Err(ProjectRepositoryRefusal::NoSuchProject(*the_comp));
                }
                let staged_document = match staged_documents.entry(*the_comp) {
                    Entry::Occupied(staged) => staged.into_mut(),
                    Entry::Vacant(unstaged) => {
                        unstaged.insert(self.read_comp_graph_document(staged_assets, *the_comp)?.1)
                    }
                };
                if staged_document.display_name() != from.as_deref() {
                    return Err(
                        ProjectRepositoryRefusal::CompDocumentEditedSinceItWasWritten {
                            path: path.to_string(),
                        },
                    );
                }
                staged_document.set_display_name(to.as_deref());
            }
        }
        Ok(())
    }

    pub(super) fn restore_written_documents(
        &self,
        written_documents: Vec<ProjectFileAsItWasBeforeAWrite>,
    ) {
        for (on_disk, bytes_before) in written_documents.into_iter().rev() {
            let restored = match bytes_before {
                Some(bytes) => write_file_whole(&on_disk, &bytes),
                None => remove_a_file_once_no_program_holds_it(&on_disk)
                    .map_err(ProjectRepositoryRefusal::from),
            };
            if let Err(refusal) = restored {
                tracing::error!(
                    project = %self.project_directory.display(),
                    document = %on_disk.display(),
                    %refusal,
                    "could not restore a graph document a refused transaction wrote"
                );
            }
        }
    }
}
