// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each comp of a copied project under a UUID of its own, so the copy runs beside the project
//! and an edit naming a comp by its asset reaches one of the two.

use std::path::Path;

use uuid::Uuid;

use super::project_comp_documents;
use crate::project_repository::write_file_whole;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// Give each comp of the project at `project_directory` a new UUID, in its own document and in
/// each document placing it. A document naming no comp asset is left as it is.
pub(crate) fn give_each_comp_a_uuid_of_its_own(
    project_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    let comp_documents = project_comp_documents(project_directory)?;
    let new_uuid_of_each_comp: Vec<(String, String)> = comp_documents
        .iter()
        .filter_map(|document| document.asset_written_in_it().ok())
        .map(|comp| (comp.to_string(), Uuid::new_v4().to_string()))
        .collect();
    for document in &comp_documents {
        let Some(written) = document
            .bytes
            .as_ref()
            .ok()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
        else {
            continue;
        };
        let renamed = new_uuid_of_each_comp
            .iter()
            .fold(written.to_owned(), |text, (comp, new_uuid)| {
                text.replace(comp.as_str(), new_uuid)
            });
        if renamed != written {
            write_file_whole(
                document.path.on_disk_under(project_directory).as_path(),
                renamed.as_bytes(),
            )?;
        }
    }
    Ok(())
}
