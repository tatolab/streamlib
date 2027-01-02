// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::{Component, Path};
use streamlib_runtime_client_contract::once_no_program_holds_it::read_a_file_once_no_program_holds_it;

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBinding, GraphicsFramesInFlight, ProjectClockSpec,
};
use uuid::Uuid;

use crate::canonical_project_json::canonical_project_json_bytes;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// The project file's name at the root of every project.
pub const PROJECT_FILE_NAME: &str = "tatolab-project.json";

/// What `tatolab-project.json` holds: the project's identity, how people see it, and the modules
/// it imports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// The OpenColorIO config the project's color nodes take their color spaces, displays,
    /// views and looks from: one of OCIO's built-in configs by its `ocio://` name, or a config
    /// file by its path inside the project. With none, OCIO's ACES studio config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocio: Option<String>,
    /// The one clock every comp of the project runs on, as a graph document's `clock` names
    /// it; with none, the machine's monotonic clock. A comp's own document names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<ProjectClockSpec>,
    /// The most frames each node of the project may have on the GPU at once, 1 or 2; with
    /// none, 2. A comp's own document names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_frames_in_flight: Option<GraphicsFramesInFlight>,
    /// Each MIDI control or OSC address joined to an input of the project, in the order made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_control_bindings: Vec<ExternalControlBinding>,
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

/// The start of the name of each of OpenColorIO's built-in configs, as `ocio://studio-config-…`.
pub const BUILT_IN_OCIO_SCHEME: &str = "ocio://";

/// What a project's `ocio` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcioName<'name> {
    /// One of OpenColorIO's built-in configs, by its `ocio://` name.
    BuiltIn(&'name str),
    /// A config file, by its relative path inside the project, as `color/config.ocio`.
    ProjectFile(&'name Path),
}

impl<'name> OcioName<'name> {
    /// What `config` names: a built-in config by its `ocio://` name, or a relative path that
    /// stays inside the project. `None` for anything else, a blank name among them. Whether a
    /// file is there is not asked here.
    pub fn of(config: &'name str) -> Option<Self> {
        if let Some(built_in) = config.strip_prefix(BUILT_IN_OCIO_SCHEME) {
            return (!built_in.trim().is_empty()).then_some(Self::BuiltIn(config));
        }
        let path = Path::new(config);
        let stays_inside = path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
        (!config.trim().is_empty() && stays_inside).then_some(Self::ProjectFile(path))
    }
}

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
            ocio: None,
            clock: None,
            graphics_frames_in_flight: None,
            external_control_bindings: Vec::new(),
        }
    }

    /// Where in the list the binding `binding` is, when the project holds it.
    #[cfg(feature = "history")]
    pub(crate) fn place_of_the_external_control_binding(&self, binding: Uuid) -> Option<usize> {
        self.external_control_bindings
            .iter()
            .position(|held| held.binding == binding)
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
        let bytes = match read_a_file_once_no_program_holds_it(&path) {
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

    /// What `config` names as a project's OpenColorIO config; `None` where it names none.
    pub fn ocio_named(config: &str) -> Option<OcioName<'_>> {
        OcioName::of(config)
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
                "{{\"project\": \"{}\", \"name\": \"a\", \"color\": \"red\"}}",
                Uuid::new_v4()
            ),
        )
        .unwrap();
        let refusal =
            TatolabProjectFile::read_from_project_directory(project_directory.path()).unwrap_err();
        assert!(refusal.to_string().contains("color"), "{refusal}");
    }

    #[test]
    fn a_color_config_is_a_built_in_by_its_ocio_name_or_a_path_inside_the_project() {
        assert_eq!(
            TatolabProjectFile::ocio_named("color/config.ocio"),
            Some(OcioName::ProjectFile(Path::new("color/config.ocio")))
        );
        for named in [
            "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6",
            "color/config.ocio",
            "./config.ocio",
        ] {
            assert!(TatolabProjectFile::ocio_named(named).is_some(), "{named}");
        }
        for refused in [
            "",
            "  ",
            "ocio://",
            "../elsewhere.ocio",
            "/etc/config.ocio",
            "color/../../x.ocio",
        ] {
            assert!(
                TatolabProjectFile::ocio_named(refused).is_none(),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_color_config_is_written_only_when_named_and_read_back() {
        let mut project_file = TatolabProjectFile::of_a_new_project("robot-cell");
        let unnamed = String::from_utf8(project_file.canonical_bytes().unwrap()).unwrap();
        assert!(!unnamed.contains("ocio"), "{unnamed}");

        project_file.ocio = Some("color/config.ocio".to_owned());
        let project_directory = tempfile::tempdir().unwrap();
        std::fs::write(
            project_directory.path().join(PROJECT_FILE_NAME),
            project_file.canonical_bytes().unwrap(),
        )
        .unwrap();
        assert_eq!(
            TatolabProjectFile::read_from_project_directory(project_directory.path())
                .unwrap()
                .ocio
                .as_deref(),
            Some("color/config.ocio")
        );
    }
}
