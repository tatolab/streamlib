// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::{Component, Path};

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use crate::core_project_import::CORE_PROJECT_IMPORT_FOLDER;
use crate::project_asset::PROJECT_IMPORTS_DIRECTORY;
use crate::project_file::ProjectImport;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// The Python project file uv reads beside `tatolab-project.json`.
pub const PYPROJECT_FILE_NAME: &str = "pyproject.toml";

/// `pyproject_text` with each import holding a `pyproject.toml` named as a requirement of the
/// project, unless one already names it, and as a uv path source into its folder, and every
/// source into `imports/` that no import holds now taken out with its requirement. Each source
/// is written `{ path = "imports/<folder>", package = false }`: uv installs the module's
/// requirements and never builds the module, so no import's code reaches the project's shared
/// import path. A distribution an import requires and sources from files it ships, such as a
/// module's wheels, is the import's to bring: the project's own source for it is taken out, since
/// uv refuses two sources for one distribution, and so is its requirement, which with no source
/// left would send uv to an index for it on every platform the import's wheels leave out. A manifest with no `[project]` table
/// has no requirements to name an import in, so it is left as it is.
pub fn pyproject_with_each_import_as_a_uv_path_source(
    pyproject_text: &str,
    project_directory: &Path,
    imports: &[ProjectImport],
) -> Result<String, ProjectRepositoryRefusal> {
    let mut pyproject: DocumentMut =
        pyproject_text
            .parse()
            .map_err(|not_toml: toml_edit::TomlError| {
                ProjectRepositoryRefusal::PyprojectUnreadable {
                    path: project_directory.join(PYPROJECT_FILE_NAME),
                    why: not_toml.to_string(),
                }
            })?;
    if !pyproject.contains_table("project") {
        return Ok(pyproject_text.to_owned());
    }
    let mut source_path_of_each_requirement = BTreeMap::new();
    let mut distributions_the_imports_bring = Vec::new();
    for import in imports {
        let import_folder = project_directory
            .join(PROJECT_IMPORTS_DIRECTORY)
            .join(&import.folder);
        let Some(declared) = what_the_folder_declares(&import_folder)? else {
            continue;
        };
        distributions_the_imports_bring.extend(declared.distributions_it_brings);
        if let Some(distribution_name) = declared.distribution_name {
            let source_path = format!("{PROJECT_IMPORTS_DIRECTORY}/{}", import.folder);
            if let Some(first_source_path) =
                source_path_of_each_requirement.insert(distribution_name.clone(), source_path)
            {
                return Err(ProjectRepositoryRefusal::ImportsDeclareOneDistribution {
                    distribution_name,
                    first_folder: first_source_path,
                    second_folder: format!("{PROJECT_IMPORTS_DIRECTORY}/{}", import.folder),
                });
            }
        }
    }

    let uv_sources = the_table_at(
        &mut pyproject,
        &["tool", "uv", "sources"],
        project_directory,
    )?;
    let requirements_no_import_holds: Vec<String> = uv_sources
        .iter()
        .filter(|(name, source)| {
            is_a_source_into_the_imports_folder(source)
                && !source_path_of_each_requirement
                    .contains_key(&normalized_distribution_name(name))
        })
        .map(|(name, _)| name.to_owned())
        .collect();
    let sources_an_import_replaces: Vec<String> = uv_sources
        .iter()
        .map(|(name, _)| name.to_owned())
        // One already under the name it is written by is written over where it stands, so a
        // manifest that says it already keeps its lines in place.
        .filter(|name| !source_path_of_each_requirement.contains_key(name))
        .filter(|name| {
            let name = normalized_distribution_name(name);
            source_path_of_each_requirement.contains_key(&name)
                || distributions_the_imports_bring.contains(&name)
        })
        .collect();
    for name in requirements_no_import_holds
        .iter()
        .chain(&sources_an_import_replaces)
    {
        uv_sources.remove(name);
    }
    for (name, path) in &source_path_of_each_requirement {
        let mut source = InlineTable::new();
        source.insert("path", Value::from(path.as_str()));
        source.insert("package", Value::from(false));
        uv_sources.insert(name, Item::Value(Value::InlineTable(source)));
    }
    if uv_sources.is_empty() {
        remove_the_empty_tables_down_to(&mut pyproject, &["tool", "uv", "sources"]);
    }

    let requirements = the_project_requirements(&mut pyproject, project_directory)?;
    let names_taken_out: Vec<String> = requirements_no_import_holds
        .iter()
        .map(|name| normalized_distribution_name(name))
        .chain(
            distributions_the_imports_bring
                .iter()
                .filter(|name| !source_path_of_each_requirement.contains_key(*name))
                .cloned(),
        )
        .collect();
    requirements.retain(|requirement| {
        requirement
            .as_str()
            .map(|requirement| {
                !names_taken_out.contains(&normalized_distribution_name(
                    the_name_a_requirement_names(requirement),
                ))
            })
            .unwrap_or(true)
    });
    let names_already_required: Vec<String> = requirements
        .iter()
        .filter_map(|requirement| requirement.as_str())
        .map(|requirement| normalized_distribution_name(the_name_a_requirement_names(requirement)))
        .collect();
    for name in source_path_of_each_requirement.keys() {
        if !names_already_required.contains(name) {
            requirements.push(name.as_str());
        }
    }
    Ok(pyproject.to_string())
}

/// Where a project links each first-party module the runtime carries, relative to the project.
pub const PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY: &str = ".tatolab/first-party-imports";

/// A first-party module an import's `pyproject.toml` names: the distribution its wheel installs and
/// the wheel file name its link has under
/// [`PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstPartyModuleDeclaredByAProject {
    /// The distribution name the module's wheel installs.
    pub distribution_name: String,
    /// The module's wheel file name, which its link inside
    /// [`PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY`] keeps, since uv reads a wheel's tags from it.
    pub link_file_name: String,
}

/// The distribution the Core Nodes project's `pyproject.toml` names. No index serves it: it is
/// linked into each project by the runtime that carries it.
const CORE_NODES_DISTRIBUTION: &str = "tatolab-core-nodes";

/// `pyproject_text` without what an earlier runtime declared in it: each uv source into the
/// first-party module links or to the Core Nodes link, the requirement naming it alone that the
/// runtime wrote beside it, and the carried wheels' find-links entry. So goes a requirement of
/// the Core Nodes project with no source, which only that runtime's source let uv resolve. A
/// requirement with a version of its own is the project's and stays. A manifest holding none of
/// them is answered as it is, to the byte, so a project under version control is not changed by
/// being opened.
pub fn pyproject_without_what_an_earlier_runtime_declared(
    pyproject_text: &str,
    project_directory: &Path,
) -> Result<String, ProjectRepositoryRefusal> {
    let mut pyproject: DocumentMut =
        pyproject_text
            .parse()
            .map_err(|not_toml: toml_edit::TomlError| {
                ProjectRepositoryRefusal::PyprojectUnreadable {
                    path: project_directory.join(PYPROJECT_FILE_NAME),
                    why: not_toml.to_string(),
                }
            })?;
    let sources_declared = take_out_the_sources_a_runtime_declared(&mut pyproject);
    let named_the_carried_wheels = take_the_carried_wheels_out_of_the_find_links(&mut pyproject);
    let mut requirements_to_take_out = sources_declared.clone();
    if !distributions_the_manifest_sources(&pyproject)
        .iter()
        .any(|sourced| sourced == CORE_NODES_DISTRIBUTION)
    {
        requirements_to_take_out.push(CORE_NODES_DISTRIBUTION.to_owned());
    }
    let took_a_requirement_out =
        take_out_the_bare_requirements_of(&mut pyproject, &requirements_to_take_out);
    if sources_declared.is_empty() && !named_the_carried_wheels && !took_a_requirement_out {
        return Ok(pyproject_text.to_owned());
    }
    remove_the_empty_tables_down_to(&mut pyproject, &["tool", "uv", "sources"]);
    remove_the_empty_tables_down_to(&mut pyproject, &["tool", "uv"]);
    Ok(pyproject.to_string())
}

/// `[tool.uv]` of `pyproject`, `None` when it holds none.
fn the_uv_table_of(pyproject: &mut DocumentMut) -> Option<&mut dyn TableLike> {
    pyproject
        .get_mut("tool")?
        .as_table_like_mut()?
        .get_mut("uv")?
        .as_table_like_mut()
}

/// Take each source an earlier runtime declared out of `pyproject`, answering the distributions.
fn take_out_the_sources_a_runtime_declared(pyproject: &mut DocumentMut) -> Vec<String> {
    let Some(sources) = the_uv_table_of(pyproject)
        .and_then(|uv| uv.get_mut("sources"))
        .and_then(Item::as_table_like_mut)
    else {
        return Vec::new();
    };
    let declared: Vec<String> = sources
        .iter()
        .filter(|(_, source)| is_a_source_a_runtime_declared(source))
        .map(|(distribution_name, _)| distribution_name.to_owned())
        .collect();
    for distribution_name in &declared {
        sources.remove(distribution_name);
    }
    declared
}

/// Take [`PROJECT_CARRIED_WHEELS_LINK`] out of `[tool.uv].find-links`, answering whether it was
/// there.
fn take_the_carried_wheels_out_of_the_find_links(pyproject: &mut DocumentMut) -> bool {
    let Some(uv) = the_uv_table_of(pyproject) else {
        return false;
    };
    let Some(find_links) = uv.get_mut("find-links").and_then(Item::as_array_mut) else {
        return false;
    };
    let entries_before = find_links.len();
    find_links.retain(|entry| entry.as_str() != Some(PROJECT_CARRIED_WHEELS_LINK));
    let took_it_out = find_links.len() < entries_before;
    if took_it_out && find_links.is_empty() {
        uv.remove("find-links");
    }
    took_it_out
}

/// Take each requirement naming one of `distributions` and nothing more out of `pyproject`,
/// answering whether one was there.
fn take_out_the_bare_requirements_of(
    pyproject: &mut DocumentMut,
    distributions: &[String],
) -> bool {
    let Some(requirements) = pyproject
        .get_mut("project")
        .and_then(Item::as_table_like_mut)
        .and_then(|project| project.get_mut("dependencies"))
        .and_then(Item::as_array_mut)
    else {
        return false;
    };
    let requirements_before = requirements.len();
    requirements.retain(|requirement| {
        !requirement.as_str().is_some_and(|requirement| {
            distributions
                .iter()
                .any(|distribution| distribution_names_are_one(distribution, requirement))
        })
    });
    requirements.len() < requirements_before
}

/// The normalized name of each distribution the `pyproject.toml` in `pyproject_text` gives a uv
/// source of its own; none when it does not parse.
pub fn distributions_a_pyproject_sources(pyproject_text: &str) -> Vec<String> {
    pyproject_text
        .parse::<DocumentMut>()
        .map(|pyproject| distributions_the_manifest_sources(&pyproject))
        .unwrap_or_default()
}

fn distributions_the_manifest_sources(pyproject: &DocumentMut) -> Vec<String> {
    pyproject
        .get("tool")
        .and_then(|tool| tool.get("uv"))
        .and_then(|uv| uv.get("sources"))
        .and_then(Item::as_table_like)
        .map(|sources| {
            sources
                .iter()
                .map(|(name, _)| normalized_distribution_name(name))
                .collect()
        })
        .unwrap_or_default()
}

/// Each first-party module link the `pyproject.toml` in `pyproject_text` names as a uv path source,
/// `{ path = ".tatolab/first-party-imports/<wheel file name>" }`: the source's distribution and the
/// wheel file name its link has. A source that names a path below the links folder rather than one
/// file in it is left out, as is every source when the manifest names none.
pub fn first_party_module_links_a_pyproject_names(
    pyproject_text: &str,
    project_directory: &Path,
) -> Result<Vec<FirstPartyModuleDeclaredByAProject>, ProjectRepositoryRefusal> {
    let pyproject: DocumentMut =
        pyproject_text
            .parse()
            .map_err(|not_toml: toml_edit::TomlError| {
                ProjectRepositoryRefusal::PyprojectUnreadable {
                    path: project_directory.join(PYPROJECT_FILE_NAME),
                    why: not_toml.to_string(),
                }
            })?;
    let Some(uv_sources) = pyproject
        .get("tool")
        .and_then(|tool| tool.get("uv"))
        .and_then(|uv| uv.get("sources"))
        .and_then(Item::as_table_like)
    else {
        return Ok(Vec::new());
    };
    let links_folder_prefix = format!("{PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY}/");
    Ok(uv_sources
        .iter()
        .filter_map(|(distribution_name, source)| {
            let link_file_name = source
                .get("path")
                .and_then(Item::as_str)?
                .strip_prefix(&links_folder_prefix)?;
            let is_one_file_in_the_links_folder = !link_file_name.is_empty()
                && !link_file_name.contains(['/', '\\'])
                && link_file_name != ".."
                && link_file_name != ".";
            is_one_file_in_the_links_folder.then(|| FirstPartyModuleDeclaredByAProject {
                distribution_name: distribution_name.to_owned(),
                link_file_name: link_file_name.to_owned(),
            })
        })
        .collect())
}

/// Whether `first` and `second` name one distribution, as PEP 503 compares distribution names.
pub fn distribution_names_are_one(first: &str, second: &str) -> bool {
    normalized_distribution_name(first) == normalized_distribution_name(second)
}

/// Where a project links the third-party wheels the runtime carries, relative to the project.
pub const PROJECT_CARRIED_WHEELS_LINK: &str = ".tatolab/carried-wheels";

/// Whether `source` is one an earlier runtime wrote: into the first-party module links, or to the
/// Core Nodes link.
fn is_a_source_a_runtime_declared(source: &Item) -> bool {
    source
        .get("path")
        .and_then(Item::as_str)
        .is_some_and(|path| {
            path.starts_with(&format!("{PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY}/"))
                || path == format!("{PROJECT_IMPORTS_DIRECTORY}/{CORE_PROJECT_IMPORT_FOLDER}")
        })
}

/// What an import folder's `pyproject.toml` declares, read by [`what_the_folder_declares`].
struct WhatAnImportFolderDeclares {
    /// Its `[project].name`, normalized; `None` when it names none.
    distribution_name: Option<String>,
    /// Each distribution it brings, normalized: one its `[project].dependencies` requires and its
    /// `[tool.uv.sources]` takes only from files it ships, such as a module's wheels.
    distributions_it_brings: Vec<String>,
}

/// What the `pyproject.toml` in `folder` declares; `None` when it holds none.
fn what_the_folder_declares(
    folder: &Path,
) -> Result<Option<WhatAnImportFolderDeclares>, ProjectRepositoryRefusal> {
    let path = folder.join(PYPROJECT_FILE_NAME);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(not_read) if not_read.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(not_read) => return Err(not_read.into()),
    };
    let pyproject: DocumentMut = text.parse().map_err(|not_toml: toml_edit::TomlError| {
        ProjectRepositoryRefusal::PyprojectUnreadable {
            path: path.clone(),
            why: not_toml.to_string(),
        }
    })?;
    let distribution_name = pyproject
        .get("project")
        .and_then(|project| project.get("name"))
        .and_then(Item::as_str)
        .map(normalized_distribution_name);
    let names_it_requires: Vec<String> = pyproject
        .get("project")
        .and_then(|project| project.get("dependencies"))
        .and_then(Item::as_array)
        .map(|requirements| {
            requirements
                .iter()
                .filter_map(Value::as_str)
                .map(|requirement| {
                    normalized_distribution_name(the_name_a_requirement_names(requirement))
                })
                .collect()
        })
        .unwrap_or_default();
    let distributions_it_brings = pyproject
        .get("tool")
        .and_then(|tool| tool.get("uv"))
        .and_then(|uv| uv.get("sources"))
        .and_then(Item::as_table_like)
        .map(|sources| {
            sources
                .iter()
                .filter(|(_, source)| every_path_of_the_source_is_a_file_the_folder_ships(source))
                .map(|(name, _)| normalized_distribution_name(name))
                .filter(|name| names_it_requires.contains(name))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(WhatAnImportFolderDeclares {
        distribution_name,
        distributions_it_brings,
    }))
}

/// Whether `source`, one uv source or an array of them split by marker, takes its distribution
/// only from files the folder declaring it ships: relative paths that stay inside it, outside its
/// `.tatolab/` (the first-party module links the runtime writes into every project, which name the
/// same wheels as the importing project's own) and its own `imports/`.
fn every_path_of_the_source_is_a_file_the_folder_ships(source: &Item) -> bool {
    let is_a_file_the_folder_ships = |path: &str| {
        let path = Path::new(path);
        let first_part = path.components().find_map(|component| match component {
            Component::Normal(part) => Some(part),
            _ => None,
        });
        path.is_relative()
            && path
                .components()
                .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
            && first_part.is_some_and(|first_part| {
                first_part != ".tatolab" && first_part != PROJECT_IMPORTS_DIRECTORY
            })
    };
    let path_of = |one_source: &dyn TableLike| {
        one_source
            .get("path")
            .and_then(Item::as_str)
            .map(str::to_owned)
    };
    let paths: Vec<Option<String>> = match source {
        Item::Value(Value::Array(sources)) => sources
            .iter()
            .map(|one_source| {
                one_source
                    .as_inline_table()
                    .and_then(|table| path_of(table))
            })
            .collect(),
        Item::ArrayOfTables(sources) => sources.iter().map(|table| path_of(table)).collect(),
        _ => vec![source.as_table_like().and_then(path_of)],
    };
    !paths.is_empty()
        && paths
            .iter()
            .all(|path| path.as_deref().is_some_and(is_a_file_the_folder_ships))
}

fn is_a_source_into_the_imports_folder(source: &Item) -> bool {
    source
        .get("path")
        .and_then(Item::as_str)
        .is_some_and(|path| path.starts_with(&format!("{PROJECT_IMPORTS_DIRECTORY}/")))
}

/// The Tatolab SDK's distribution, which a project requires from an index whatever modules it
/// imports: it is no module.
const TATOLAB_SDK_DISTRIBUTION: &str = "tatolab-sdk";

/// Each `tatolab-*` module the `pyproject.toml` in `pyproject_text` requires from an index, by
/// its normalized distribution name, in the order it lists them: a requirement of a project made
/// before a module import was the one way a project gets a Tatolab module. `tatolab-sdk`, the
/// SDK, is none, nor is a requirement naming its own URL, `tatolab-camera @ https://…`, or one the
/// manifest gives a uv source of its own, such as one an import brings. None when the manifest does
/// not parse.
pub fn module_requirements_an_index_serves(pyproject_text: &str) -> Vec<String> {
    let Ok(pyproject) = pyproject_text.parse::<DocumentMut>() else {
        return Vec::new();
    };
    let names_given_a_source = distributions_the_manifest_sources(&pyproject);
    let mut module_requirements = Vec::new();
    for requirement in pyproject
        .get("project")
        .and_then(|project| project.get("dependencies"))
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let names_its_own_url = requirement
            .split(';')
            .next()
            .is_some_and(|specifier| specifier.contains('@'));
        let name = normalized_distribution_name(the_name_a_requirement_names(requirement));
        if !names_its_own_url
            && name.starts_with("tatolab-")
            && name != TATOLAB_SDK_DISTRIBUTION
            && !names_given_a_source.contains(&name)
            && !module_requirements.contains(&name)
        {
            module_requirements.push(name);
        }
    }
    module_requirements
}

/// The table at `keys`, made where it is missing, each one written as its own `[header]`
/// section, an inline one included. Refused when a key on the way holds something other than a table.
fn the_table_at<'document>(
    pyproject: &'document mut DocumentMut,
    keys: &[&str],
    project_directory: &Path,
) -> Result<&'document mut Table, ProjectRepositoryRefusal> {
    let mut table = pyproject.as_table_mut();
    for (depth, key) in keys.iter().enumerate() {
        let is_the_last_key = depth + 1 == keys.len();
        let entry = table.entry(key).or_insert_with(|| {
            let mut new_table = Table::new();
            new_table.set_implicit(!is_the_last_key);
            Item::Table(new_table)
        });
        if let Some(inline_table) = entry.as_inline_table().cloned() {
            *entry = Item::Table(inline_table.into_table());
        }
        table =
            entry
                .as_table_mut()
                .ok_or_else(|| ProjectRepositoryRefusal::PyprojectUnreadable {
                    path: project_directory.join(PYPROJECT_FILE_NAME),
                    why: format!("its `{}` is not a table", keys[..=depth].join(".")),
                })?;
    }
    Ok(table)
}

fn remove_the_empty_tables_down_to(pyproject: &mut DocumentMut, keys: &[&str]) {
    for depth in (1..=keys.len()).rev() {
        let Some((last, parents)) = keys[..depth].split_last() else {
            return;
        };
        let mut table = pyproject.as_table_mut();
        for key in parents {
            match table.get_mut(key).and_then(Item::as_table_mut) {
                Some(child) => table = child,
                None => return,
            }
        }
        if table
            .get(last)
            .and_then(Item::as_table)
            .is_some_and(Table::is_empty)
        {
            table.remove(last);
        } else {
            return;
        }
    }
}

fn the_project_requirements<'document>(
    pyproject: &'document mut DocumentMut,
    project_directory: &Path,
) -> Result<&'document mut Array, ProjectRepositoryRefusal> {
    let project = the_table_at(pyproject, &["project"], project_directory)?;
    project
        .entry("dependencies")
        .or_insert_with(|| Item::Value(Value::Array(Array::new())))
        .as_array_mut()
        .ok_or_else(|| ProjectRepositoryRefusal::PyprojectUnreadable {
            path: project_directory.join(PYPROJECT_FILE_NAME),
            why: "its `[project].dependencies` is not an array".to_owned(),
        })
}

/// The distribution name at the start of a PEP 508 requirement.
fn the_name_a_requirement_names(requirement: &str) -> &str {
    let requirement = requirement.trim_start();
    let end = requirement
        .find(|character: char| {
            !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
        })
        .unwrap_or(requirement.len());
    &requirement[..end]
}

/// `name` as PEP 503 compares distribution names: lowercase, each run of `-`, `_` and `.` one `-`.
fn normalized_distribution_name(name: &str) -> String {
    let mut normalized = String::new();
    for character in name.trim().chars() {
        if matches!(character, '-' | '_' | '.') {
            if !normalized.ends_with('-') {
                normalized.push('-');
            }
        } else {
            normalized.push(character.to_ascii_lowercase());
        }
    }
    normalized
}

#[cfg(all(test, feature = "history"))]
mod tests;
