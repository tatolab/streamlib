// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Linking the packages the runtime unit carries into a project: each first-party module, the core nodes project and the carried wheels. None is named in the project's `pyproject.toml`, which is the person's own file, often under version control: what an earlier runtime named there is taken out.

use std::path::{Path, PathBuf};

use streamlib_project_repository::{
    PROJECT_CARRIED_WHEELS_LINK, PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY,
    ProjectRepositoryRefusal, TatolabProjectFile, link_a_directory, link_the_core_project_into,
    link_the_core_project_into_each_import_of, pyproject_without_what_an_earlier_runtime_declared,
};

use super::link_to_a_carried_wheel::{
    a_link_stands_for_the_wheel, link_a_wheel, the_wheel_each_import_links_to,
};
use super::project_venv_sync_stamp::the_distribution_name_of_the_module_wheel;
use super::{ProjectVenvNotMade, remove_what_stands_at};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// Link each wheel of `first_party_module_wheels` into the project's
/// [`PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY`] and take out each link to a module the runtime
/// no longer carries. Nothing is linked when the runtime carries no first-party module or the
/// project holds no `pyproject.toml`.
pub(super) fn link_each_first_party_module_into_the_project(
    project_directory: &Path,
    first_party_module_wheels: &[PathBuf],
) -> Result<(), ProjectVenvNotMade> {
    if first_party_module_wheels.is_empty() || !project_directory.join("pyproject.toml").is_file() {
        return Ok(());
    }
    let not_linked_because = |why: String| ProjectVenvNotMade::Failed {
        failed_because: format!(
            "the first-party modules the runtime carries could not be linked into {}: {why}",
            project_directory.display()
        ),
    };
    let links_directory = project_directory.join(PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY);
    create_directory_and_its_missing_parents_at_the_process_umask(&links_directory).map_err(
        |not_made| {
            not_linked_because(format!(
                "{} was not made: {not_made}",
                links_directory.display()
            ))
        },
    )?;
    for module_wheel in first_party_module_wheels {
        let Some(link_file_name) = module_wheel.file_name() else {
            continue;
        };
        let link = links_directory.join(link_file_name);
        if a_link_stands_for_the_wheel(&link, module_wheel) {
            continue;
        }
        remove_what_stands_at(&link)?;
        link_a_wheel(module_wheel, &link).map_err(|not_linked| {
            not_linked_because(format!(
                "{} was not linked to {}: {not_linked}",
                link.display(),
                module_wheel.display()
            ))
        })?;
    }
    let links_the_runtime_no_longer_carries: Vec<PathBuf> = std::fs::read_dir(&links_directory)
        .map_err(|not_read| {
            not_linked_because(format!(
                "{} was not read: {not_read}",
                links_directory.display()
            ))
        })?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            !first_party_module_wheels
                .iter()
                .any(|module_wheel| module_wheel.file_name() == Some(entry.file_name().as_os_str()))
        })
        .map(|entry| entry.path())
        .collect();
    for link in links_the_runtime_no_longer_carries {
        remove_what_stands_at(&link)?;
    }
    for import_folder in each_import_folder_below(project_directory) {
        link_each_first_party_module_the_import_names(
            &import_folder,
            first_party_module_wheels,
            &links_directory,
        )?;
    }
    Ok(())
}

/// Link the Core Nodes project the runtime unit carries into the project, and into each of its
/// imports, as an import. Nothing is linked when the unit carries no Core Nodes project, and the
/// Core Nodes project opened as a project itself takes no link.
pub(super) fn link_the_core_nodes_project_into_the_project(
    project_directory: &Path,
    core_nodes_project_directory: Option<&Path>,
) -> Result<(), ProjectVenvNotMade> {
    let Some(core_nodes_project_directory) = core_nodes_project_directory else {
        return Ok(());
    };
    let not_linked_because = |why: String| ProjectVenvNotMade::Failed {
        failed_because: format!(
            "the Core Nodes project the runtime carries at {} could not be linked into {}: {why}",
            core_nodes_project_directory.display(),
            project_directory.display()
        ),
    };
    match TatolabProjectFile::read_from_project_directory(project_directory) {
        Ok(_) => {}
        Err(ProjectRepositoryRefusal::NotAProject { .. }) => return Ok(()),
        Err(refusal) => return Err(not_linked_because(refusal.to_string())),
    }
    link_the_core_project_into(project_directory, core_nodes_project_directory)
        .map_err(|refusal| not_linked_because(refusal.to_string()))?;
    link_the_core_project_into_each_import_of(project_directory, core_nodes_project_directory)
        .map_err(|refusal| not_linked_because(refusal.to_string()))
}

/// Every folder of the project's `imports/`, and of each import's own `imports/` below it, in
/// name order: uv follows each one's path sources from the project's own.
fn each_import_folder_below(project_directory: &Path) -> Vec<PathBuf> {
    let mut import_folders = Vec::new();
    let mut imports_directories_to_read =
        vec![project_directory.join(streamlib_project_repository::PROJECT_IMPORTS_DIRECTORY)];
    while let Some(imports_directory) = imports_directories_to_read.pop() {
        let Ok(entries) = std::fs::read_dir(&imports_directory) else {
            continue;
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            if entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                imports_directories_to_read.push(
                    entry
                        .path()
                        .join(streamlib_project_repository::PROJECT_IMPORTS_DIRECTORY),
                );
                import_folders.push(entry.path());
            }
        }
    }
    import_folders.sort();
    import_folders
}

/// Link each first-party module the import's `pyproject.toml` names through its own
/// [`PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY`] to the wheel of that distribution the runtime
/// carries, under the file name the import names, and take out every other link there. A copy
/// never carries a project's `.tatolab/`, and uv reads an import's path sources from its own
/// folder, so without these links uv finds none of the wheels the import names. The import's
/// own files are never written. A module the runtime does not carry is left for uv to refuse.
fn link_each_first_party_module_the_import_names(
    import_folder: &Path,
    first_party_module_wheels: &[PathBuf],
    links_directory_of_the_project: &Path,
) -> Result<(), ProjectVenvNotMade> {
    let Ok(import_pyproject) = std::fs::read_to_string(import_folder.join("pyproject.toml")) else {
        return Ok(());
    };
    let Ok(links_the_import_names) =
        streamlib_project_repository::first_party_module_links_a_pyproject_names(
            &import_pyproject,
            import_folder,
        )
    else {
        return Ok(());
    };
    let not_linked_because = |why: String| ProjectVenvNotMade::Failed {
        failed_because: format!(
            "the first-party modules the import in {} names could not be linked: {why}",
            import_folder.display()
        ),
    };
    let links_directory = import_folder.join(PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY);
    let mut link_file_names_kept = Vec::new();
    for named_link in &links_the_import_names {
        let Some(carried_wheel) = first_party_module_wheels.iter().find(|module_wheel| {
            the_distribution_name_of_the_module_wheel(module_wheel).is_some_and(|carried| {
                streamlib_project_repository::distribution_names_are_one(
                    &carried,
                    &named_link.distribution_name,
                )
            })
        }) else {
            continue;
        };
        link_file_names_kept.push(named_link.link_file_name.as_str());
        let link = links_directory.join(&named_link.link_file_name);
        let linked_wheel =
            the_wheel_each_import_links_to(carried_wheel, links_directory_of_the_project);
        if a_link_stands_for_the_wheel(&link, &linked_wheel) {
            continue;
        }
        create_directory_and_its_missing_parents_at_the_process_umask(&links_directory).map_err(
            |not_made| {
                not_linked_because(format!(
                    "{} was not made: {not_made}",
                    links_directory.display()
                ))
            },
        )?;
        remove_what_stands_at(&link)?;
        link_a_wheel(&linked_wheel, &link).map_err(|not_linked| {
            not_linked_because(format!(
                "{} was not linked to {}: {not_linked}",
                link.display(),
                linked_wheel.display()
            ))
        })?;
    }
    let Ok(entries) = std::fs::read_dir(&links_directory) else {
        return Ok(());
    };
    let links_no_longer_named: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            !link_file_names_kept
                .iter()
                .any(|kept| entry.file_name() == *kept)
        })
        .map(|entry| entry.path())
        .collect();
    for link in links_no_longer_named {
        remove_what_stands_at(&link)?;
    }
    Ok(())
}

/// Link the project's [`PROJECT_CARRIED_WHEELS_LINK`] to `carried_wheels_directory`, or take the
/// link out when the unit carries no wheels. Nothing is linked when the project holds no
/// `pyproject.toml`.
pub(super) fn link_the_carried_wheels_into_the_project(
    project_directory: &Path,
    carried_wheels_directory: Option<&Path>,
) -> Result<(), ProjectVenvNotMade> {
    if !project_directory.join("pyproject.toml").is_file() {
        return Ok(());
    }
    let not_linked_because = |why: String| ProjectVenvNotMade::Failed {
        failed_because: format!(
            "the wheels the runtime carries could not be linked into {}: {why}",
            project_directory.display()
        ),
    };
    let link = project_directory.join(PROJECT_CARRIED_WHEELS_LINK);
    match carried_wheels_directory {
        Some(carried_wheels_directory) => {
            if !std::fs::read_link(&link).is_ok_and(|target| target == carried_wheels_directory) {
                remove_what_stands_at(&link)?;
                if let Some(links_parent) = link.parent() {
                    create_directory_and_its_missing_parents_at_the_process_umask(links_parent)
                        .map_err(|not_made| {
                            not_linked_because(format!(
                                "{} was not made: {not_made}",
                                links_parent.display()
                            ))
                        })?;
                }
                link_a_directory(carried_wheels_directory, &link).map_err(|not_linked| {
                    not_linked_because(format!(
                        "{} was not linked to {}: {not_linked}",
                        link.display(),
                        carried_wheels_directory.display()
                    ))
                })?;
            }
        }
        None => remove_what_stands_at(&link)?,
    }
    Ok(())
}

/// Take what an earlier runtime declared in the project's `pyproject.toml` out of it, as
/// [`pyproject_without_what_an_earlier_runtime_declared`] does. A manifest holding none of it is
/// never written.
pub(super) fn take_what_an_earlier_runtime_declared_out_of_the_project(
    project_directory: &Path,
) -> Result<(), ProjectVenvNotMade> {
    let pyproject_path = project_directory.join("pyproject.toml");
    let not_taken_out_because = |why: String| ProjectVenvNotMade::Failed {
        failed_because: format!(
            "what an earlier runtime declared in {} could not be taken out: {why}",
            pyproject_path.display()
        ),
    };
    let pyproject_as_it_was = match std::fs::read_to_string(&pyproject_path) {
        Ok(pyproject_as_it_was) => pyproject_as_it_was,
        Err(not_read) if not_read.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(not_read) => {
            return Err(not_taken_out_because(format!(
                "it was not read: {not_read}"
            )));
        }
    };
    let pyproject =
        pyproject_without_what_an_earlier_runtime_declared(&pyproject_as_it_was, project_directory)
            .map_err(|refusal| not_taken_out_because(refusal.to_string()))?;
    if pyproject == pyproject_as_it_was {
        return Ok(());
    }
    std::fs::write(&pyproject_path, pyproject)
        .map_err(|not_written| not_taken_out_because(format!("it was not written: {not_written}")))
}
