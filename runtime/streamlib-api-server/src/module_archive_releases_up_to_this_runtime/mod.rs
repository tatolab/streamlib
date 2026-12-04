// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which archive of a Tatolab module a project updated to this runtime imports: the newest
//! release of the module up to the runtime's version that Tatolab publishes as an archive. A
//! module is not republished at every runtime release, so its releases are read from the
//! package index that serves its wheels, newest first, and the first whose archive fetches is
//! the one imported; the fetch keeps it, so the import that follows copies it with no second
//! download.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use streamlib_project_repository::{
    ModuleArchiveImport, PYPROJECT_FILE_NAME, ProjectImport, ProjectRepository,
    ProjectTransactionAuthor, THIS_RUNTIME_VERSION, module_requirements_an_index_serves,
    the_module_release_an_archive_url_names,
};

use crate::module_archives_fetched_over_https::the_module_archive_kept_for;

/// Where Tatolab publishes each module's archives, `<distribution>-<release>.zip`.
pub(crate) const TATOLAB_MODULE_ARCHIVES: &str = "https://get.tatolab.com/modules/";

/// Tatolab's catalog of the modules it publishes as archives.
const TATOLAB_MODULE_CATALOG: &str = "https://get.tatolab.com/catalog/v1.json";

/// The package index serving each module's wheels, one PEP 503 page per distribution.
const TATOLAB_PACKAGE_INDEX: &str = "https://get.tatolab.com/simple/";

/// How many of a module's newest releases up to the runtime's are tried for an archive before
/// the module is left as the project holds it.
const MODULE_RELEASES_TRIED_FOR_AN_ARCHIVE: usize = 8;

/// How long the index is given to answer one module's page.
const PACKAGE_INDEX_TIMEOUT: Duration = Duration::from_secs(30);

/// The URL of the newest archive of `distribution` up to `runtime_version` that Tatolab
/// publishes, fetched and kept on this machine; `None` when the index serves no release of it up
/// to that version or none of the newest of them has an archive. The error says why the index
/// could not be read.
pub(crate) fn the_newest_module_archive_up_to(
    distribution: &str,
    runtime_version: &str,
) -> Result<Option<String>, String> {
    the_newest_module_archive_among(
        distribution,
        runtime_version,
        &the_releases_the_index_serves,
        &the_module_archive_kept_for,
    )
}

/// The archive lookup a project's modules are brought in with at this runtime: the newest
/// archive of each module up to this runtime's version, as [`the_newest_module_archive_up_to`]
/// finds it, but none for a module Tatolab's catalog does not list, such as one the runtime
/// carries, so no release of it is tried. The catalog is read once, at the first module asked
/// of; one that cannot be read leaves every module to its releases.
pub(crate) fn the_newest_module_archives_up_to_this_runtime()
-> impl Fn(&str) -> Result<Option<String>, String> {
    let catalogued = std::cell::OnceCell::new();
    move |distribution: &str| {
        if is_left_out_by_the_catalog(
            catalogued.get_or_init(the_modules_tatolab_catalogs),
            distribution,
        ) {
            return Ok(None);
        }
        the_newest_module_archive_up_to(distribution, THIS_RUNTIME_VERSION)
    }
}

/// Whether `catalogued`, the modules Tatolab's catalog lists or why it was not read, leaves
/// `distribution` out: never when it was not read.
fn is_left_out_by_the_catalog(
    catalogued: &Result<Vec<String>, String>,
    distribution: &str,
) -> bool {
    catalogued
        .as_ref()
        .is_ok_and(|names| !names.iter().any(|name| name == distribution))
}

/// Each module Tatolab's catalog lists, by its distribution name.
fn the_modules_tatolab_catalogs() -> Result<Vec<String>, String> {
    let response = reqwest::blocking::Client::builder()
        .timeout(PACKAGE_INDEX_TIMEOUT)
        .https_only(true)
        .build()
        .map_err(|not_built| format!("no HTTPS client was made: {not_built}"))?
        .get(TATOLAB_MODULE_CATALOG)
        .send()
        .map_err(|not_sent| format!("{TATOLAB_MODULE_CATALOG} did not answer: {not_sent}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "{TATOLAB_MODULE_CATALOG} answered {}",
            response.status()
        ));
    }
    let catalog = response
        .text()
        .map_err(|unread| format!("{TATOLAB_MODULE_CATALOG} was not read: {unread}"))?;
    the_modules_a_catalog_lists(&catalog)
}

/// Each module the catalog `catalog` lists, by the `name` of each of its `entries`.
fn the_modules_a_catalog_lists(catalog: &str) -> Result<Vec<String>, String> {
    let catalog: serde_json::Value = serde_json::from_str(catalog)
        .map_err(|unread| format!("{TATOLAB_MODULE_CATALOG} is no JSON: {unread}"))?;
    Ok(catalog
        .get("entries")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("name")?.as_str().map(str::to_owned))
        .collect())
}

fn the_newest_module_archive_among(
    distribution: &str,
    runtime_version: &str,
    releases_the_index_serves: &dyn Fn(&str) -> Result<Vec<String>, String>,
    fetch_the_archive: &dyn Fn(&str) -> Result<PathBuf, String>,
) -> Result<Option<String>, String> {
    let Some(runtime_release) = release_numbers_of(runtime_version) else {
        return Ok(None);
    };
    let mut releases: Vec<(Vec<u64>, String)> = releases_the_index_serves(distribution)?
        .into_iter()
        .filter(|release| is_a_final_release(release))
        .filter_map(|release| Some((release_numbers_of(&release)?, release)))
        .filter(|(numbers, _)| !is_a_release_after(numbers, &runtime_release))
        .collect();
    releases.sort_by(|(left, _), (right, _)| right.cmp(left));
    releases.dedup_by(|(left, _), (right, _)| left == right);
    for (_, release) in releases
        .into_iter()
        .take(MODULE_RELEASES_TRIED_FOR_AN_ARCHIVE)
    {
        let url = format!("{TATOLAB_MODULE_ARCHIVES}{distribution}-{release}.zip");
        match fetch_the_archive(&url) {
            Ok(_) => return Ok(Some(url)),
            Err(not_fetched) => tracing::info!(
                %url,
                %not_fetched,
                "a module release has no archive to import, so an earlier one is tried"
            ),
        }
    }
    Ok(None)
}

/// Each release of `distribution` the package index serves a wheel of; none when the index
/// holds no page for it.
fn the_releases_the_index_serves(distribution: &str) -> Result<Vec<String>, String> {
    let url = format!("{TATOLAB_PACKAGE_INDEX}{distribution}/");
    let response = reqwest::blocking::Client::builder()
        .timeout(PACKAGE_INDEX_TIMEOUT)
        .https_only(true)
        .build()
        .map_err(|not_built| format!("no HTTPS client was made: {not_built}"))?
        .get(&url)
        .send()
        .map_err(|not_sent| format!("{url} did not answer: {not_sent}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !response.status().is_success() {
        return Err(format!("{url} answered {}", response.status()));
    }
    let page = response
        .text()
        .map_err(|unread| format!("{url} was not read: {unread}"))?;
    Ok(the_wheel_releases_a_page_names(&page, distribution))
}

/// Each release a PEP 503 page names a wheel of `distribution` at, `0.72.13` of
/// `tatolab_camera-0.72.13-cp312-abi3-manylinux_2_28_x86_64.whl`, in the order it names them.
fn the_wheel_releases_a_page_names(page: &str, distribution: &str) -> Vec<String> {
    let wheel_prefix = format!("{}-", distribution.replace(['-', '.'], "_"));
    let mut releases = Vec::new();
    for (at, _) in page.match_indices(&wheel_prefix) {
        let after = &page[at + wheel_prefix.len()..];
        let release: String = after
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '.')
            .collect();
        let is_a_wheel = after[release.len()..].starts_with('-')
            && after
                .split(['"', '<', '#'])
                .next()
                .is_some_and(|file| file.ends_with(".whl"));
        if is_a_wheel
            && release.starts_with(|first: char| first.is_ascii_digit())
            && !releases.contains(&release)
        {
            releases.push(release);
        }
    }
    releases
}

/// The leading release numbers of a version, `0.72.13` of `0.72.13rc1`; `None` when it starts
/// with no number.
fn release_numbers_of(version: &str) -> Option<Vec<u64>> {
    let mut numbers = Vec::new();
    for segment in version.split('.') {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        let Ok(number) = digits.parse() else {
            break;
        };
        numbers.push(number);
        if digits.len() != segment.len() {
            break;
        }
    }
    (!numbers.is_empty()).then_some(numbers)
}

/// Whether `release` is a final release, numbers and dots alone: a pre-, post- or dev release
/// is never imported in place of one.
fn is_a_final_release(release: &str) -> bool {
    release
        .split('.')
        .all(|number| !number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit()))
}

/// Whether the release `version` comes after `runtime_version`, a missing trailing number
/// counted as zero.
fn is_a_release_after(version: &[u64], runtime_version: &[u64]) -> bool {
    let length = version.len().max(runtime_version.len());
    let padded = |release: &[u64]| {
        let mut padded = release.to_vec();
        padded.resize(length, 0);
        padded
    };
    padded(version) > padded(runtime_version)
}

/// The module archives the project in `project_directory` takes at this runtime: an archive of
/// each `tatolab-*` module its `pyproject.toml` requires from an index, and a newer archive for
/// each of `imports_as_copied`, the imports whose folder is as it was copied, that is a module
/// archive Tatolab publishes, each the newest release of its module up to this runtime's
/// version as `newest_module_archive_of` answers it. A module whose archive is not found is
/// named in the log and left out. Read with no lock on the project held, since it asks the
/// network.
pub(crate) fn the_module_archives_the_project_takes_at_this_runtime(
    project_directory: &std::path::Path,
    imports_as_copied: &[ProjectImport],
    newest_module_archive_of: &dyn Fn(&str) -> Result<Option<String>, String>,
) -> Vec<ModuleArchiveImport> {
    let the_newest_archive_of = |distribution: &str| match newest_module_archive_of(distribution) {
        Ok(Some(url)) => Some(url),
        Ok(None) => {
            tracing::warn!(
                project_directory = %project_directory.display(),
                distribution,
                "no archive of the module is published for this runtime, so the project keeps it \
                 as a requirement"
            );
            None
        }
        Err(unread) => {
            tracing::warn!(
                project_directory = %project_directory.display(),
                distribution,
                %unread,
                "the module's releases were not read, so the project keeps it as it is"
            );
            None
        }
    };
    let mut module_archives = Vec::new();
    for import in imports_as_copied {
        let Some((distribution, _)) = the_module_release_an_archive_url_names(&import.source)
            .filter(|_| import.source.starts_with(TATOLAB_MODULE_ARCHIVES))
        else {
            continue;
        };
        if let Some(source) = the_newest_archive_of(&distribution)
            && source != import.source
        {
            module_archives.push(ModuleArchiveImport::Moved {
                project: import.project,
                source,
            });
        }
    }
    let pyproject =
        std::fs::read_to_string(project_directory.join(PYPROJECT_FILE_NAME)).unwrap_or_default();
    for distribution in module_requirements_an_index_serves(&pyproject) {
        if let Some(source) = the_newest_archive_of(&distribution) {
            module_archives.push(ModuleArchiveImport::Added { source });
        }
    }
    module_archives
}

/// Commit the project `project_directory` holds as written, as the first commit of its history
/// by the runtime, then bring the `tatolab-*` modules its `pyproject.toml` requires from an index
/// in as imports of their archives, as one more transaction by the runtime: a project made from a
/// sample whose example names its modules as requirements lists them as imports, as one made
/// since modules became imports does. A requirement with a source of its own, as a unit proven
/// under a test root gives each module into this checkout, stays as it is. Refused only when
/// the first commit is; modules that are not imported are named in the log and left as
/// requirements.
pub fn commit_a_created_project_with_its_modules_as_imports(
    project_directory: &Path,
) -> Result<(), String> {
    let mut project_repository = ProjectRepository::commit_a_written_project_as_its_first(
        project_directory,
        &ProjectTransactionAuthor::the_runtime(),
    )
    .map_err(|refusal| refusal.to_string())?;
    let module_archives = the_module_archives_the_project_takes_at_this_runtime(
        project_directory,
        &[],
        &the_newest_module_archives_up_to_this_runtime(),
    );
    if module_archives.is_empty() {
        return Ok(());
    }
    project_repository.fetch_module_archives_with(Arc::new(the_module_archive_kept_for));
    if let Err(not_imported) = project_repository.import_module_archives(
        &ProjectTransactionAuthor::the_runtime(),
        None,
        &module_archives,
    ) {
        tracing::warn!(
            project_directory = %project_directory.display(),
            %not_imported,
            "the created project's modules were not brought in as imports, so it keeps them as \
             requirements"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
