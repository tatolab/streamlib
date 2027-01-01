// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use crate::PROJECT_RUNTIME_DIRECTORY;
#[cfg(feature = "history")]
use crate::core_project_import::{CORE_PROJECT_IMPORT_FOLDER, the_core_project_link_in};
#[cfg(feature = "history")]
use crate::name_every_system_holds::refuse_unless_every_system_holds;
use crate::name_every_system_holds::windows_reads_another_file_at;
use crate::project_asset::DIRECTORIES_A_PROJECT_SCAN_SKIPS;
#[cfg(feature = "history")]
use crate::project_asset::PROJECT_IMPORTS_DIRECTORY;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

const WINDOWS_READS_ANOTHER_FILE: &str =
    "Windows reads another file at that name; name the file as the project's listing spells it";

/// A file's path inside its project as the file verbs name it: relative, `/`-separated, never
/// outside the project and never into `.tatolab/`, what the runtime keeps.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProjectRelativeFilePath(String);

impl ProjectRelativeFilePath {
    /// Check `path` names a file inside the project and outside `.tatolab/`.
    pub fn parse(path: &str) -> Result<Self, ProjectRepositoryRefusal> {
        let refuse = |why: &'static str| ProjectRepositoryRefusal::ProjectFilePathRefused {
            path: path.to_owned(),
            why,
        };
        if path.is_empty() {
            return Err(refuse("it is empty"));
        }
        if path.contains('\\') {
            return Err(refuse("its separator is `/`, never `\\`"));
        }
        if Path::new(path).is_absolute() || path.starts_with('/') {
            return Err(refuse(
                "it is absolute; a file path is relative to its project",
            ));
        }
        if path.ends_with('/') {
            return Err(refuse("it names a directory, not a file"));
        }
        if path.split('/').any(str::is_empty) {
            return Err(refuse("it holds an empty segment"));
        }
        if Path::new(path)
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(refuse(
                "it holds `.`, `..` or a root, which could lead outside the project",
            ));
        }
        if cfg!(windows) && windows_reads_another_file_at(path) {
            return Err(refuse(WINDOWS_READS_ANOTHER_FILE));
        }
        if path.split('/').next().is_some_and(|first_segment| {
            first_segment.eq_ignore_ascii_case(PROJECT_RUNTIME_DIRECTORY)
        }) {
            return Err(refuse("it is inside `.tatolab/`, which the runtime keeps"));
        }
        Ok(Self(path.to_owned()))
    }

    /// [`Self::parse`] for a path a new file is about to be written at, refusing one another
    /// system could not hold. A file already at such a path keeps it.
    #[cfg(feature = "history")]
    pub(crate) fn parse_for_a_new_file(path: &str) -> Result<Self, ProjectRepositoryRefusal> {
        let parsed = Self::parse(path)?;
        parsed.refuse_a_name_some_system_cannot_hold()?;
        Ok(parsed)
    }

    /// Refuse the path when some system a project opens on could not hold a file there.
    #[cfg(feature = "history")]
    pub(crate) fn refuse_a_name_some_system_cannot_hold(
        &self,
    ) -> Result<(), ProjectRepositoryRefusal> {
        refuse_unless_every_system_holds(&self.0, |why| {
            ProjectRepositoryRefusal::ProjectFilePathRefused {
                path: self.0.clone(),
                why,
            }
        })
    }

    /// The path as the project spells it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The file on disk under `project_directory`.
    pub fn on_disk_under(&self, project_directory: &Path) -> PathBuf {
        project_directory.join(&self.0)
    }

    /// Each folder the path passes through, outermost first, without the file's own name.
    #[cfg(feature = "history")]
    pub(crate) fn folders(&self) -> impl Iterator<Item = &str> {
        let folders = self.0.rsplit_once('/').map_or("", |(folders, _)| folders);
        folders.split('/').filter(|folder| !folder.is_empty())
    }

    /// Refuse the path when a folder on its way, or the file itself, is a symbolic link, which
    /// could lead outside the project, or, on Windows, is named by its short name (`TATOLA~1.JSO`).
    pub(crate) fn refuse_a_symbolic_link_on_the_way_under(
        &self,
        project_directory: &Path,
    ) -> Result<(), ProjectRepositoryRefusal> {
        let mut on_the_way = project_directory.to_path_buf();
        for segment in self.0.split('/') {
            on_the_way.push(segment);
            let refuse = |why: &'static str| {
                Err(ProjectRepositoryRefusal::ProjectFilePathRefused {
                    path: self.0.clone(),
                    why,
                })
            };
            if std::fs::symlink_metadata(&on_the_way).is_ok_and(|metadata| metadata.is_symlink()) {
                return refuse(
                    "it passes through a symbolic link, which could lead outside the project",
                );
            }
            if cfg!(windows) && stands_under_another_name(&on_the_way, segment) {
                return refuse(WINDOWS_READS_ANOTHER_FILE);
            }
        }
        Ok(())
    }

    /// Refuse a read or a listing of the path when a folder on its way, or the file itself, is
    /// a symbolic link, save the one link the runtime makes to the core project it carries: a path into
    /// that import passes through the link while it points at
    /// `core_project_directory_the_runtime_carries`, and a link below it, or `imports` being
    /// one, is refused as any other.
    #[cfg(feature = "history")]
    pub(crate) fn refuse_a_symbolic_link_on_the_way_to_a_read_under(
        &self,
        project_directory: &Path,
        core_project_directory_the_runtime_carries: Option<&Path>,
    ) -> Result<(), ProjectRepositoryRefusal> {
        let the_link_points_at_the_runtimes_core_project = || {
            let imports_is_a_link =
                std::fs::symlink_metadata(project_directory.join(PROJECT_IMPORTS_DIRECTORY))
                    .is_ok_and(|metadata| metadata.is_symlink());
            !imports_is_a_link
                && core_project_directory_the_runtime_carries.is_some_and(|carried| {
                    std::fs::read_link(the_core_project_link_in(project_directory))
                        .is_ok_and(|pointed_at| pointed_at == carried)
                })
        };
        let into_the_core_project = self
            .0
            .strip_prefix(PROJECT_IMPORTS_DIRECTORY)
            .and_then(|below_imports| below_imports.strip_prefix('/'))
            .and_then(|below_imports| below_imports.strip_prefix(CORE_PROJECT_IMPORT_FOLDER))
            .and_then(|below_the_link| below_the_link.strip_prefix('/'))
            .filter(|_| the_link_points_at_the_runtimes_core_project());
        match into_the_core_project {
            Some(inside_the_core_project) => Self(inside_the_core_project.to_owned())
                .refuse_a_symbolic_link_on_the_way_under(&the_core_project_link_in(
                    project_directory,
                ))
                .map_err(|_| ProjectRepositoryRefusal::ProjectFilePathRefused {
                    path: self.0.clone(),
                    why: "it passes through a symbolic link, which could lead outside the project",
                }),
            None => self.refuse_a_symbolic_link_on_the_way_under(project_directory),
        }
    }
}

/// Whether what stands at `path` is named otherwise than `name`, letter case aside.
fn stands_under_another_name(path: &Path, name: &str) -> bool {
    resolve_every_link_in(path).is_ok_and(|resolved| {
        resolved
            .file_name()
            .is_some_and(|held| held.to_string_lossy().to_lowercase() != name.to_lowercase())
    })
}

impl TryFrom<String> for ProjectRelativeFilePath {
    type Error = ProjectRepositoryRefusal;
    fn try_from(path: String) -> Result<Self, Self::Error> {
        Self::parse(&path)
    }
}

impl From<ProjectRelativeFilePath> for String {
    fn from(path: ProjectRelativeFilePath) -> Self {
        path.0
    }
}

impl std::fmt::Display for ProjectRelativeFilePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One file of a project as a listing shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFileListed {
    /// Where the file sits in the project, `/`-separated.
    pub path: String,
    /// The file's length in bytes.
    pub byte_len: u64,
}

/// Every regular file of the project at `project_directory` under `under` (the whole project
/// when `None`), sorted by path: past hidden folders, the folders a project scan skips, Python
/// virtual environments and symbolic links.
pub fn project_files_a_listing_shows(
    project_directory: &Path,
    under: Option<&ProjectRelativeFilePath>,
) -> Result<Vec<ProjectFileListed>, ProjectRepositoryRefusal> {
    if let Some(under) = under {
        under.refuse_a_symbolic_link_on_the_way_under(project_directory)?;
    }
    project_files_listed_under_a_checked_folder(project_directory, under)
}

/// [`project_files_a_listing_shows`] once the caller has refused the links on the way to
/// `under`.
pub(crate) fn project_files_listed_under_a_checked_folder(
    project_directory: &Path,
    under: Option<&ProjectRelativeFilePath>,
) -> Result<Vec<ProjectFileListed>, ProjectRepositoryRefusal> {
    let (start, start_relative) = match under {
        Some(under) => {
            let start = under.on_disk_under(project_directory);
            if !start.is_dir() {
                return Err(ProjectRepositoryRefusal::NoSuchProjectFolder(
                    under.to_string(),
                ));
            }
            (start, under.as_str().to_owned())
        }
        None => (project_directory.to_path_buf(), String::new()),
    };
    let mut listed = Vec::new();
    let mut directories_to_read = vec![(start, start_relative)];
    while let Some((directory, relative_directory)) = directories_to_read.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if relative_directory.is_empty() {
                name.clone()
            } else {
                format!("{relative_directory}/{name}")
            };
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                let is_a_listed_folder = !name.starts_with('.')
                    && !DIRECTORIES_A_PROJECT_SCAN_SKIPS.contains(&name.as_str())
                    && !entry.path().join("pyvenv.cfg").exists();
                if is_a_listed_folder {
                    directories_to_read.push((entry.path(), relative));
                }
            } else if file_type.is_file() {
                listed.push(ProjectFileListed {
                    path: relative,
                    byte_len: entry.metadata()?.len(),
                });
            }
        }
    }
    listed.sort_by(|first, second| first.path.cmp(&second.path));
    Ok(listed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

    #[test]
    fn a_path_outside_the_project_or_into_what_the_runtime_keeps_is_refused() {
        for refused in [
            "",
            "/etc/passwd",
            "../outside.py",
            "nodes/../../outside.py",
            "./nodes/camera.py",
            "nodes//camera.py",
            "nodes\\camera.py",
            "nodes/",
            ".tatolab/history.git/config",
            ".tatolab",
        ] {
            assert!(
                matches!(
                    ProjectRelativeFilePath::parse(refused),
                    Err(ProjectRepositoryRefusal::ProjectFilePathRefused { .. })
                ),
                "{refused:?}"
            );
        }
        for accepted in [
            "nodes/camera.py",
            ".python-version",
            "views/panel/dist/logo.png",
        ] {
            assert_eq!(
                ProjectRelativeFilePath::parse(accepted).unwrap().as_str(),
                accepted
            );
        }
    }

    #[test]
    fn a_listing_shows_every_file_but_hidden_folders_venvs_and_what_a_scan_skips() {
        let project_directory = tempfile::tempdir().unwrap();
        for path in [
            "project.py",
            ".python-version",
            "nodes/camera.py",
            "views/panel/dist/logo.png",
            ".tatolab/history.git/HEAD",
            ".venv/bin/python",
            "env/pyvenv.cfg",
            "nodes/__pycache__/camera.pyc",
            "views/panel/node_modules/left-pad/index.js",
        ] {
            let on_disk = project_directory.path().join(path);
            create_directory_and_its_missing_parents_at_the_process_umask(
                on_disk.parent().unwrap(),
            )
            .unwrap();
            std::fs::write(on_disk, path).unwrap();
        }
        let listed_paths = |under: Option<&str>| -> Vec<String> {
            let under = under.map(|under| ProjectRelativeFilePath::parse(under).unwrap());
            project_files_a_listing_shows(project_directory.path(), under.as_ref())
                .unwrap()
                .into_iter()
                .map(|listed| listed.path)
                .collect()
        };

        assert_eq!(
            listed_paths(None),
            [
                ".python-version",
                "nodes/camera.py",
                "project.py",
                "views/panel/dist/logo.png"
            ]
        );
        assert_eq!(listed_paths(Some("views")), ["views/panel/dist/logo.png"]);
        assert!(matches!(
            project_files_a_listing_shows(
                project_directory.path(),
                Some(&ProjectRelativeFilePath::parse("missing").unwrap())
            ),
            Err(ProjectRepositoryRefusal::NoSuchProjectFolder(_))
        ));
    }
}
