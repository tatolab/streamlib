// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use uuid::Uuid;

use crate::core_project_import::{CORE_PROJECT_IMPORT_FOLDER, every_import_a_project_resolves};
use crate::project_asset::{PROJECT_IMPORTS_DIRECTORY, read_every_asset_sidecar};
use crate::project_file::TatolabProjectFile;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// The folder holding the import of `project` as the project at `project_directory` sees it:
/// one of its own imports first, then one nested in an import, nearest first. An import whose
/// recorded folder is not one folder name is passed over.
pub fn the_folder_of_an_import(
    project_directory: &Path,
    project: Uuid,
) -> Result<PathBuf, ProjectRepositoryRefusal> {
    each_folder_of_an_import_nearest_first(project_directory, project)
        .into_iter()
        .next()
        .ok_or(ProjectRepositoryRefusal::NoSuchImport(project))
}

/// Every folder holding a copy of `project` as the project at `project_directory` sees it,
/// nearest first.
fn each_folder_of_an_import_nearest_first(project_directory: &Path, project: Uuid) -> Vec<PathBuf> {
    let mut folders_of_the_import = Vec::new();
    let mut projects_to_read = VecDeque::from([project_directory.to_path_buf()]);
    let mut directories_read = BTreeSet::new();
    while let Some(importing_directory) = projects_to_read.pop_front() {
        let Ok(directory_on_disk) = resolve_every_link_in(&importing_directory) else {
            continue;
        };
        if !directories_read.insert(directory_on_disk) {
            continue;
        }
        let Ok(importing_project) =
            TatolabProjectFile::read_from_project_directory(&importing_directory)
        else {
            continue;
        };
        for import in every_import_a_project_resolves(&importing_directory, &importing_project)
            .iter()
            .filter(|import| is_one_folder_name(&import.folder))
        {
            let import_folder = importing_directory
                .join(PROJECT_IMPORTS_DIRECTORY)
                .join(&import.folder);
            if import.project == project {
                folders_of_the_import.push(import_folder.clone());
            }
            projects_to_read.push_back(import_folder);
        }
    }
    folders_of_the_import
}

/// Whether `folder` names one folder inside `imports/`: one normal path component, never an
/// absolute path, `.` or `..`.
pub(crate) fn is_one_folder_name(folder: &str) -> bool {
    let mut components = Path::new(folder).components();
    matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

/// The file of the asset `asset` of the import `from`, as the project at `project_directory`
/// resolves it: the file at the asset's path inside the nearest copy of the import holding the
/// asset. Refused when no copy holds the asset, or when its file is missing, naming the file it
/// needs.
pub fn the_file_of_an_imported_asset(
    project_directory: &Path,
    from: Uuid,
    asset: Uuid,
) -> Result<PathBuf, ProjectRepositoryRefusal> {
    let folders_of_the_import = each_folder_of_an_import_nearest_first(project_directory, from);
    let Some(nearest_folder) = folders_of_the_import.first() else {
        return Err(ProjectRepositoryRefusal::NoSuchImport(from));
    };
    for import_folder in &folders_of_the_import {
        let Some(held_asset) = read_every_asset_sidecar(import_folder)?.remove(&asset) else {
            continue;
        };
        let file = held_asset.path.on_disk_under(import_folder);
        if !file.is_file() {
            return Err(ProjectRepositoryRefusal::AssetFileMissing { asset, file });
        }
        return Ok(file);
    }
    Err(ProjectRepositoryRefusal::ImportHoldsNoAsset {
        project: from,
        asset,
        import_folder: nearest_folder.clone(),
    })
}

/// Each folder under the `imports/` of the project at `project_directory` that `project_file`
/// records no import in, in name order: what an import leaves behind once the project file
/// stops recording it. The core project's link is never one, and neither is a file or a link.
pub fn every_unrecorded_import_folder_in(
    project_directory: &Path,
    project_file: &TatolabProjectFile,
) -> Vec<String> {
    let Ok(imports_directory) =
        std::fs::read_dir(project_directory.join(PROJECT_IMPORTS_DIRECTORY))
    else {
        return Vec::new();
    };
    let mut unrecorded_folders: Vec<String> = imports_directory
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|file_type| file_type.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|folder| {
            folder != CORE_PROJECT_IMPORT_FOLDER
                && !project_file
                    .dependencies
                    .iter()
                    .any(|import| &import.folder == folder)
        })
        .collect();
    unrecorded_folders.sort();
    unrecorded_folders
}
