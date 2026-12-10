// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::canonical_project_json::canonical_project_json_bytes;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// The project file's name at the root of every project.
pub const PROJECT_FILE_NAME: &str = "tatolab-project.json";

/// What `tatolab-project.json` holds: the project's identity, how people see it, and the modules
/// it imports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TatolabProjectFile {
    /// The project's UUID, generated when the project was created and never changed.
    pub project: Uuid,
    /// The project's name as people see it; a label, never an identity.
    pub name: String,
    /// What the project is, in the words of whoever described it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The image asset the project is shown by, by its UUID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Uuid>,
    /// The version of the runtime that created the project: a record, never a lock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_with_runtime: Option<String>,
    /// Each project copied into this one's `imports/` folder.
    #[serde(default)]
    pub dependencies: Vec<ProjectImport>,
    /// The group the project files each node type it moved under, by the node type as `add_node`
    /// takes it, overriding the group its author declared: a path where the group is inside
    /// another, as `Effects/Stylize`. Display only; it never changes what a node does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_type_groups: BTreeMap<String, String>,
    /// The OpenColorIO config the project's colour nodes take their colour spaces, displays,
    /// views and looks from: one of OCIO's built-in configs by its `ocio://` name, or a config
    /// file by its path inside the project. With none, OCIO's ACES studio config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour_config: Option<String>,
}

/// Another project copied whole into `imports/<folder>/` and referenced there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectImport {
    /// The imported project's UUID.
    pub project: Uuid,
    /// The folder under `imports/` that holds it.
    pub folder: String,
    /// Where it was copied from, as `add_dependency` was given it.
    pub source: String,
    /// The SHA-256 of the files the copy carried, which names the version it carried.
    pub version: String,
    /// The SHA-256 of each file the copy carried, by its path inside the folder.
    pub copied_files: BTreeMap<String, String>,
}

/// The version of this runtime, as a new project records it.
pub const THIS_RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

impl TatolabProjectFile {
    /// A new project's file, with a fresh UUID, this runtime's version and no imports.
    pub fn of_a_new_project(name: &str) -> Self {
        Self {
            project: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            cover: None,
            created_with_runtime: Some(THIS_RUNTIME_VERSION.to_owned()),
            dependencies: Vec::new(),
            node_type_groups: BTreeMap::new(),
            colour_config: None,
        }
    }

    /// The import of `project`, when this project holds one.
    pub fn import_of(&self, project: Uuid) -> Option<&ProjectImport> {
        self.dependencies
            .iter()
            .find(|import| import.project == project)
    }

    /// Read the project file at the root of `project_directory`.
    pub fn read_from_project_directory(
        project_directory: &Path,
    ) -> Result<Self, ProjectRepositoryRefusal> {
        let path = project_directory.join(PROJECT_FILE_NAME);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ProjectRepositoryRefusal::NotAProject {
                    project_directory: project_directory.to_path_buf(),
                    project_file_name: PROJECT_FILE_NAME,
                });
            }
            Err(error) => return Err(error.into()),
        };
        serde_json::from_slice(&bytes).map_err(|error| {
            ProjectRepositoryRefusal::ProjectFileUnreadable {
                path,
                why: error.to_string(),
            }
        })
    }

    /// Whether `group` can file a node type: a path of one or more names split by `/`, none of
    /// them blank, as `Effects/Stylize`.
    pub fn is_a_node_type_group(group: &str) -> bool {
        group.split('/').all(|name| !name.trim().is_empty())
    }

    /// Whether `config` can name a project's OpenColorIO config: one of OCIO's built-in configs
    /// by its `ocio://` name, or a relative path that stays inside the project, as
    /// `colour/config.ocio`. Whether a file is there is not asked: the project's colour nodes
    /// say so while it is missing.
    pub fn is_a_colour_config_name(config: &str) -> bool {
        if let Some(built_in) = config.strip_prefix("ocio://") {
            return !built_in.trim().is_empty();
        }
        let path = std::path::Path::new(config);
        !config.trim().is_empty()
            && path.components().all(|component| {
                matches!(
                    component,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
    }

    /// The file's canonical bytes, as the runtime writes and history records them.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ProjectRepositoryRefusal> {
        Ok(canonical_project_json_bytes(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_file_reads_back_what_it_wrote() {
        let project_directory = tempfile::tempdir().unwrap();
        let written = TatolabProjectFile::of_a_new_project("robot-cell");
        std::fs::write(
            project_directory.path().join(PROJECT_FILE_NAME),
            written.canonical_bytes().unwrap(),
        )
        .unwrap();
        assert_eq!(
            TatolabProjectFile::read_from_project_directory(project_directory.path()).unwrap(),
            written
        );
    }

    #[test]
    fn a_directory_without_a_project_file_is_not_a_project() {
        let project_directory = tempfile::tempdir().unwrap();
        assert!(matches!(
            TatolabProjectFile::read_from_project_directory(project_directory.path()),
            Err(ProjectRepositoryRefusal::NotAProject { .. })
        ));
    }

    #[test]
    fn an_unknown_key_is_refused_by_name() {
        let project_directory = tempfile::tempdir().unwrap();
        std::fs::write(
            project_directory.path().join(PROJECT_FILE_NAME),
            format!(
                "{{\"project\": \"{}\", \"name\": \"a\", \"colour\": \"red\"}}",
                Uuid::new_v4()
            ),
        )
        .unwrap();
        let refusal =
            TatolabProjectFile::read_from_project_directory(project_directory.path()).unwrap_err();
        assert!(refusal.to_string().contains("colour"), "{refusal}");
    }

    #[test]
    fn a_colour_config_is_a_built_in_by_its_ocio_name_or_a_path_inside_the_project() {
        for named in [
            "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6",
            "colour/config.ocio",
            "./config.ocio",
        ] {
            assert!(
                TatolabProjectFile::is_a_colour_config_name(named),
                "{named}"
            );
        }
        for refused in [
            "",
            "  ",
            "ocio://",
            "../elsewhere.ocio",
            "/etc/config.ocio",
            "colour/../../x.ocio",
        ] {
            assert!(
                !TatolabProjectFile::is_a_colour_config_name(refused),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_colour_config_is_written_only_when_named_and_read_back() {
        let mut project_file = TatolabProjectFile::of_a_new_project("robot-cell");
        let unnamed = String::from_utf8(project_file.canonical_bytes().unwrap()).unwrap();
        assert!(!unnamed.contains("colour_config"), "{unnamed}");

        project_file.colour_config = Some("colour/config.ocio".to_owned());
        let project_directory = tempfile::tempdir().unwrap();
        std::fs::write(
            project_directory.path().join(PROJECT_FILE_NAME),
            project_file.canonical_bytes().unwrap(),
        )
        .unwrap();
        assert_eq!(
            TatolabProjectFile::read_from_project_directory(project_directory.path())
                .unwrap()
                .colour_config
                .as_deref(),
            Some("colour/config.ocio")
        );
    }
}
