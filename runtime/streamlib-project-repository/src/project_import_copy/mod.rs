// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::name_every_system_holds::{refuse_unless_every_system_holds, why_windows_cannot_hold};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use streamlib_runtime_client_contract::moved_or_removed_once_no_program_holds_it::{
    move_once_no_program_holds_it, remove_a_folder_once_no_program_holds_it,
};

use serde_json::Value;
use uuid::Uuid;

use crate::canonical_project_json::canonical_project_json_bytes;
use crate::content_sha256::content_sha256_of;
use crate::core_project_import::is_at_or_inside_a_core_project_import_folder;
use crate::project_asset::{DIRECTORIES_A_PROJECT_SCAN_SKIPS, PROJECT_IMPORTS_DIRECTORY};
use crate::project_file::{PROJECT_FILE_NAME, TatolabProjectFile};
use crate::project_repository::ModuleArchivesTheRuntimeFetches;
use crate::project_repository_refusal::ProjectRepositoryRefusal;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// Where a project stages each import's files before a transaction moves them into place, and
/// keeps an import's folder a transaction takes out until it commits, relative to the project.
pub(crate) const PROJECT_IMPORT_STAGING_DIRECTORY: &str = ".tatolab/staged-imports";

/// The file that makes a folder a Python virtual environment.
const PYVENV_CONFIG_FILE_NAME: &str = "pyvenv.cfg";

/// Finder writes this file into any folder a person opens on macOS.
const FINDER_FOLDER_METADATA_FILE_NAME: &str = ".DS_Store";

/// A project copied, whole, into the importing project's staging folder.
#[derive(Clone, Debug)]
pub(crate) struct StagedProjectImportCopy {
    /// Where the copy sits, relative to the importing project.
    pub(crate) staged_at: String,
    /// The copied project's UUID.
    pub(crate) project: Uuid,
    /// The copied project's name.
    pub(crate) name: String,
    /// The SHA-256 of each file the copy carries, by its path inside the copy.
    pub(crate) copied_files: BTreeMap<String, String>,
}

impl StagedProjectImportCopy {
    /// The SHA-256 naming the version the copy carried: of its files' paths and hashes.
    pub(crate) fn version(&self) -> Result<String, ProjectRepositoryRefusal> {
        version_of_the_copied_files(&self.copied_files)
    }
}

/// The SHA-256 of `copied_files`' canonical JSON, which names the version of an import.
pub(crate) fn version_of_the_copied_files(
    copied_files: &BTreeMap<String, String>,
) -> Result<String, ProjectRepositoryRefusal> {
    Ok(content_sha256_of(&canonical_project_json_bytes(
        copied_files,
    )?))
}

/// The scheme of a module archive an import names by its URL.
const MODULE_ARCHIVE_URL_SCHEME: &str = "https://";

/// The module distribution and release a module archive's URL names, `tatolab-camera` and
/// `0.72.13` of `https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip`: its file name is
/// the distribution, a `-`, and a release starting with a number. `None` for any other source.
pub fn the_module_release_an_archive_url_names(source: &str) -> Option<(String, String)> {
    let file_name = source
        .strip_prefix(MODULE_ARCHIVE_URL_SCHEME)?
        .rsplit('/')
        .next()?
        .strip_suffix(".zip")?;
    let (distribution, release) = file_name.char_indices().rev().find_map(|(at, character)| {
        (character == '-'
            && file_name[at + 1..]
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_digit()))
        .then(|| (&file_name[..at], &file_name[at + 1..]))
    })?;
    (!distribution.is_empty()).then(|| (distribution.to_owned(), release.to_owned()))
}

/// Copy the project `source` holds into a fresh staging folder of the project at
/// `project_directory`: `source` is a project folder or a `.zip` of one, a GitHub archive's
/// one top folder included, by absolute path, or a module archive by its `https://` URL, which
/// `module_archives` fetches to a `.zip` on this machine and refused when none is given. What is copied is every file its history would
/// record and every asset file it holds, its own `imports/` included, never a hidden folder such
/// as its `.tatolab/`, a cache, a Python virtual environment, a symbolic link or anything at
/// `imports/core-nodes`, which the runtime that opens the copy links itself. Refused, nothing
/// left behind, when the source holds no `tatolab-project.json` naming a project UUID.
pub(crate) fn stage_a_copy_of_the_project_source(
    project_directory: &Path,
    source: &str,
    module_archives: Option<&ModuleArchivesTheRuntimeFetches>,
) -> Result<StagedProjectImportCopy, ProjectRepositoryRefusal> {
    let fetched_archive;
    let source_path = if source.starts_with(MODULE_ARCHIVE_URL_SCHEME) {
        let fetch =
            module_archives.ok_or_else(|| ProjectRepositoryRefusal::ModuleArchiveNotFetched {
                import_source: source.to_owned(),
                why: "this runtime fetches no module archive".to_owned(),
            })?;
        fetched_archive =
            fetch(source).map_err(|why| ProjectRepositoryRefusal::ModuleArchiveNotFetched {
                import_source: source.to_owned(),
                why,
            })?;
        fetched_archive.as_path()
    } else {
        Path::new(source)
    };
    if !source_path.is_absolute() {
        return Err(ProjectRepositoryRefusal::ImportSourceNotAnAbsolutePath {
            import_source: source.to_owned(),
        });
    }
    let staged_at = format!("{PROJECT_IMPORT_STAGING_DIRECTORY}/{}", Uuid::new_v4());
    let staging_directory = project_directory.join(&staged_at);
    let staged = if source_path.is_dir() {
        copy_the_project_folder(source_path, &staging_directory)
    } else if source_path.is_file() {
        extract_the_project_archive(source_path, &staging_directory)
    } else {
        Err(ProjectRepositoryRefusal::ImportSourceUnreadable {
            path: source_path.to_path_buf(),
            why: "no folder or file is there".to_owned(),
        })
    }
    .and_then(|()| the_project_a_staged_copy_holds(&staging_directory, source))
    .and_then(|(project, name)| {
        Ok(StagedProjectImportCopy {
            copied_files: sha256_of_each_file_under(&staging_directory)?,
            staged_at: staged_at.clone(),
            project,
            name,
        })
    });
    if staged.is_err() {
        let _ = remove_a_folder_once_no_program_holds_it(&staging_directory);
    }
    staged
}

/// Unpack the project the `.zip` at `source` holds, a GitHub archive's one top folder included,
/// into `project_directory`, which must not exist yet, under a project UUID of its own. What is
/// unpacked is what `add_dependency` copies from a zip; nothing is left behind when refused.
pub(crate) fn unpack_a_project_archive_as_a_new_project(
    project_directory: &Path,
    source: &str,
) -> Result<(), ProjectRepositoryRefusal> {
    let source_path = Path::new(source);
    if !source_path.is_absolute() {
        return Err(ProjectRepositoryRefusal::ImportSourceNotAnAbsolutePath {
            import_source: source.to_owned(),
        });
    }
    if source_path.is_dir() {
        return Err(ProjectRepositoryRefusal::ProjectArchiveIsAFolder {
            import_source: source.to_owned(),
        });
    }
    if !source_path.is_file() {
        return Err(ProjectRepositoryRefusal::ImportSourceUnreadable {
            path: source_path.to_path_buf(),
            why: "no file is there".to_owned(),
        });
    }
    let (Some(parent_directory), Some(folder_name)) =
        (project_directory.parent(), project_directory.file_name())
    else {
        return Err(ProjectRepositoryRefusal::ProjectDirectoryAlreadyExists {
            project_directory: project_directory.to_path_buf(),
        });
    };
    if std::fs::symlink_metadata(project_directory).is_ok() {
        return Err(ProjectRepositoryRefusal::ProjectDirectoryAlreadyExists {
            project_directory: project_directory.to_path_buf(),
        });
    }
    create_directory_and_its_missing_parents_at_the_process_umask(parent_directory)?;
    let unpacking_directory = parent_directory.join(format!(
        ".{}.unpacking-{}",
        folder_name.to_string_lossy(),
        Uuid::new_v4()
    ));
    let unpacked = extract_the_project_archive(source_path, &unpacking_directory)
        .and_then(|()| the_project_a_staged_copy_holds(&unpacking_directory, source))
        .and_then(|_| give_the_unpacked_project_a_uuid_of_its_own(&unpacking_directory))
        .and_then(|()| {
            move_once_no_program_holds_it(&unpacking_directory, project_directory).map_err(
                |not_moved| {
                    if std::fs::symlink_metadata(project_directory).is_ok() {
                        ProjectRepositoryRefusal::ProjectDirectoryAlreadyExists {
                            project_directory: project_directory.to_path_buf(),
                        }
                    } else {
                        not_moved.into()
                    }
                },
            )
        });
    if unpacked.is_err() {
        let _ = remove_a_folder_once_no_program_holds_it(&unpacking_directory);
    }
    unpacked
}

fn give_the_unpacked_project_a_uuid_of_its_own(
    unpacked_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    let mut project_file = TatolabProjectFile::read_from_project_directory(unpacked_directory)?;
    project_file.project = Uuid::new_v4();
    std::fs::write(
        unpacked_directory.join(PROJECT_FILE_NAME),
        project_file.canonical_bytes()?,
    )?;
    Ok(())
}

/// The SHA-256 of each file under `directory` an import carries, by its path inside it.
pub(crate) fn sha256_of_each_file_under(
    directory: &Path,
) -> Result<BTreeMap<String, String>, ProjectRepositoryRefusal> {
    let mut hashes = BTreeMap::new();
    for relative in files_an_import_carries(directory)? {
        hashes.insert(
            relative.clone(),
            content_sha256_of(&std::fs::read(directory.join(&relative))?),
        );
    }
    Ok(hashes)
}

/// Every file under `directory` an import carries, relative and sorted: each regular file
/// outside a hidden folder, a folder a project scan skips, a Python virtual environment and
/// the folder the runtime links the core project at.
pub(crate) fn files_an_import_carries(
    directory: &Path,
) -> Result<Vec<String>, ProjectRepositoryRefusal> {
    let mut found = Vec::new();
    let mut directories_to_read = vec![(directory.to_path_buf(), String::new())];
    while let Some((reading, relative_directory)) = directories_to_read.pop() {
        for entry in std::fs::read_dir(&reading)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if relative_directory.is_empty() {
                name.clone()
            } else {
                format!("{relative_directory}/{name}")
            };
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                if is_a_folder_an_import_carries(&name)
                    && !is_at_or_inside_a_core_project_import_folder(&relative)
                    && !entry.path().join(PYVENV_CONFIG_FILE_NAME).exists()
                {
                    directories_to_read.push((entry.path(), relative));
                }
            } else if file_type.is_file() && is_a_file_an_import_carries(&relative) {
                found.push(relative);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Each file `edited` holds that differs from `copied_files`: changed, added or taken out.
pub(crate) fn files_edited_since_the_copy(
    copied_files: &BTreeMap<String, String>,
    edited: &BTreeMap<String, String>,
) -> Vec<String> {
    let every_path: BTreeSet<&String> = copied_files.keys().chain(edited.keys()).collect();
    every_path
        .into_iter()
        .filter(|path| is_a_file_an_import_carries(path))
        .filter(|path| copied_files.get(*path) != edited.get(*path))
        .cloned()
        .collect()
}

/// The folder name a copy of the project named `name` takes under `imports/`: its name in
/// lowercase, each run of characters other than letters, digits, `-` and `_` made one `-`, and
/// `-module` after a name Windows keeps for itself.
pub(crate) fn the_import_folder_named_after(name: &str) -> String {
    let mut folder = String::new();
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            folder.push(character.to_ascii_lowercase());
        } else if !folder.ends_with('-') {
            folder.push('-');
        }
    }
    let folder = folder.trim_matches('-').to_owned();
    if folder.is_empty() {
        "module".to_owned()
    } else if why_windows_cannot_hold(&folder).is_some() {
        format!("{folder}-module")
    } else {
        folder
    }
}

/// Refuse `folder` unless it names one folder directly under `imports/`.
pub(crate) fn refuse_an_import_folder_name(folder: &str) -> Result<(), ProjectRepositoryRefusal> {
    let refuse = |why: &'static str| ProjectRepositoryRefusal::ImportFolderRefused {
        folder: folder.to_owned(),
        why,
    };
    if folder.is_empty() {
        return Err(refuse("it is empty"));
    }
    if folder.contains('/') || folder.contains('\\') {
        return Err(refuse("it names one folder directly under `imports/`"));
    }
    if folder.starts_with('.') {
        return Err(refuse("it starts with `.`"));
    }
    if folder == crate::core_project_import::CORE_PROJECT_IMPORT_FOLDER {
        return Err(refuse(
            "the runtime holds the Core Nodes project it carries there",
        ));
    }
    if DIRECTORIES_A_PROJECT_SCAN_SKIPS.contains(&folder) {
        return Err(refuse("a project's scan never enters it"));
    }
    Ok(())
}

/// [`refuse_an_import_folder_name`] for the folder a new import is about to be given, refusing one
/// another system could not hold. An import already in such a folder keeps it.
pub(crate) fn refuse_a_new_import_folder_name(
    folder: &str,
) -> Result<(), ProjectRepositoryRefusal> {
    refuse_an_import_folder_name(folder)?;
    refuse_unless_every_system_holds(folder, |why| {
        ProjectRepositoryRefusal::ImportFolderRefused {
            folder: folder.to_owned(),
            why,
        }
    })
}

/// Where the import in `folder` sits in the project at `project_directory`.
pub(crate) fn the_import_folder_in(project_directory: &Path, folder: &str) -> PathBuf {
    project_directory
        .join(PROJECT_IMPORTS_DIRECTORY)
        .join(folder)
}

fn is_a_file_an_import_carries(relative_path: &str) -> bool {
    relative_path.rsplit('/').next() != Some(FINDER_FOLDER_METADATA_FILE_NAME)
}

fn is_a_folder_an_import_carries(name: &str) -> bool {
    !name.starts_with('.') && !DIRECTORIES_A_PROJECT_SCAN_SKIPS.contains(&name)
}

fn copy_the_project_folder(
    source: &Path,
    staging_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    let unreadable = |why: std::io::Error| ProjectRepositoryRefusal::ImportSourceUnreadable {
        path: source.to_path_buf(),
        why: why.to_string(),
    };
    copy_the_files_a_project_copy_carries(source, staging_directory, unreadable)
}

/// Copy into `destination`, made when missing, every file of the project folder `source` a copy
/// of it carries, as [`files_an_import_carries`] lists them; a file that does not copy is
/// refused as `refusal_of_a_file_not_copied` words it.
pub(crate) fn copy_the_files_a_project_copy_carries(
    source: &Path,
    destination: &Path,
    refusal_of_a_file_not_copied: impl Fn(std::io::Error) -> ProjectRepositoryRefusal,
) -> Result<(), ProjectRepositoryRefusal> {
    create_directory_and_its_missing_parents_at_the_process_umask(destination)?;
    for relative in files_an_import_carries(source)? {
        let copied_to = destination.join(&relative);
        if let Some(parent) = copied_to.parent() {
            create_directory_and_its_missing_parents_at_the_process_umask(parent)?;
        }
        std::fs::copy(source.join(&relative), copied_to).map_err(&refusal_of_a_file_not_copied)?;
    }
    Ok(())
}

fn extract_the_project_archive(
    archive_path: &Path,
    staging_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    let unreadable = |why: String| ProjectRepositoryRefusal::ImportSourceUnreadable {
        path: archive_path.to_path_buf(),
        why,
    };
    let archive_file =
        std::fs::File::open(archive_path).map_err(|why| unreadable(why.to_string()))?;
    let mut archive = zip::ZipArchive::new(archive_file)
        .map_err(|why| unreadable(format!("it is no folder and no zip archive: {why}")))?;
    let entry_paths: Vec<Option<PathBuf>> = (0..archive.len())
        .map(|index| {
            archive
                .by_index_raw(index)
                .ok()
                .and_then(|entry| entry.enclosed_name())
        })
        .collect();
    let root = the_project_root_inside_the_archive(&entry_paths);
    let virtual_environments: BTreeSet<PathBuf> = entry_paths
        .iter()
        .flatten()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name == PYVENV_CONFIG_FILE_NAME)
        })
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .filter(|environment| *environment != root)
        .collect();
    create_directory_and_its_missing_parents_at_the_process_umask(staging_directory)?;
    for (index, entry_path) in entry_paths.iter().enumerate() {
        let Some(entry_path) = entry_path else {
            continue;
        };
        let Ok(inside_the_project) = entry_path.strip_prefix(&root) else {
            continue;
        };
        let mut entry = archive
            .by_index(index)
            .map_err(|why| unreadable(why.to_string()))?;
        if !entry.is_file() || entry.is_symlink() {
            continue;
        }
        let in_a_folder_no_import_carries = inside_the_project
            .parent()
            .into_iter()
            .flat_map(Path::components)
            .any(|component| {
                !is_a_folder_an_import_carries(&component.as_os_str().to_string_lossy())
            });
        let in_a_virtual_environment = virtual_environments
            .iter()
            .any(|environment| entry_path.starts_with(environment));
        let is_finder_metadata =
            !is_a_file_an_import_carries(&inside_the_project.to_string_lossy());
        let in_the_core_project_folder = is_at_or_inside_a_core_project_import_folder(
            &inside_the_project.to_string_lossy().replace('\\', "/"),
        );
        if in_a_folder_no_import_carries
            || in_a_virtual_environment
            || is_finder_metadata
            || in_the_core_project_folder
        {
            continue;
        }
        let destination = staging_directory.join(inside_the_project);
        if let Some(parent) = destination.parent() {
            create_directory_and_its_missing_parents_at_the_process_umask(parent)?;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|why| unreadable(why.to_string()))?;
        std::fs::write(destination, bytes)?;
    }
    Ok(())
}

/// The folder of the archive the project sits in: its root when it holds `tatolab-project.json`
/// there, else its one top folder, as a GitHub archive wraps a repository.
fn the_project_root_inside_the_archive(entry_paths: &[Option<PathBuf>]) -> PathBuf {
    let holds_the_project_file_at = |root: &Path| {
        entry_paths
            .iter()
            .flatten()
            .any(|path| path == &root.join(PROJECT_FILE_NAME))
    };
    if holds_the_project_file_at(Path::new("")) {
        return PathBuf::new();
    }
    let top_folders: BTreeSet<PathBuf> = entry_paths
        .iter()
        .flatten()
        .filter_map(|path| path.components().next())
        .map(|component| PathBuf::from(component.as_os_str()))
        .collect();
    match top_folders.into_iter().collect::<Vec<_>>().as_slice() {
        [only_top_folder] if holds_the_project_file_at(only_top_folder) => only_top_folder.clone(),
        _ => PathBuf::new(),
    }
}

fn the_project_a_staged_copy_holds(
    staging_directory: &Path,
    source: &str,
) -> Result<(Uuid, String), ProjectRepositoryRefusal> {
    let holds_no_project =
        |what_is_missing: String| ProjectRepositoryRefusal::ImportSourceHoldsNoProject {
            import_source: source.to_owned(),
            what_is_missing,
        };
    let bytes = match std::fs::read(staging_directory.join(PROJECT_FILE_NAME)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(holds_no_project(format!(
                "it has no `{PROJECT_FILE_NAME}` at its root"
            )));
        }
        Err(error) => return Err(error.into()),
    };
    let project_file: Value = serde_json::from_slice(&bytes).map_err(|why| {
        holds_no_project(format!("its `{PROJECT_FILE_NAME}` does not parse: {why}"))
    })?;
    let project = project_file
        .get("project")
        .and_then(Value::as_str)
        .and_then(|project| Uuid::parse_str(project).ok())
        .ok_or_else(|| {
            holds_no_project(format!(
                "its `{PROJECT_FILE_NAME}` names no project UUID under `project`"
            ))
        })?;
    let name = project_file
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok((project, name))
}

#[cfg(test)]
mod tests;
