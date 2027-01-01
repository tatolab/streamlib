// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBinding, GraphTransactionInputOverriddenByALink,
    GraphTransactionNodeInsertedBecause,
};
use uuid::Uuid;

use crate::comp_graph_document::{CompGraphDocumentLink, CompGraphOperation};
use crate::project_asset::{ProjectAsset, ProjectAssetKind, ProjectRelativeAssetPath};
use crate::project_file::ProjectImport;
#[cfg(feature = "history")]
use crate::project_file::TatolabProjectFile;
use crate::project_file_access::ProjectRelativeFilePath;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// Who a transaction is by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTransactionAuthorKind {
    /// A person, through the studio or the CLI.
    Person,
    /// An agent, over MCP.
    Agent,
    /// The runtime itself.
    Runtime,
}

impl ProjectTransactionAuthorKind {
    /// The kind as the wire, a commit and a recording word it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Agent => "agent",
            Self::Runtime => "runtime",
        }
    }
}

/// What a person asked an author for, which every edit made for it names, so those edits are
/// held as one change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTransactionRequest {
    /// The id the author minted for the request, which names the change its edits make.
    pub id: String,
    /// The request in the person's own words.
    pub text: String,
}

/// The author a transaction names, which undo and history follow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTransactionAuthor {
    /// What kind of author it is.
    pub kind: ProjectTransactionAuthorKind,
    /// The author's name as history shows it.
    pub name: String,
    /// The request the author made the transaction for, when it named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<ProjectTransactionRequest>,
}

impl ProjectTransactionAuthor {
    /// The runtime as an author, for the commits it makes on its own.
    pub fn the_runtime() -> Self {
        Self {
            kind: ProjectTransactionAuthorKind::Runtime,
            name: "tatolab runtime".to_owned(),
            request: None,
        }
    }

    /// Whether `other` is the same author, whatever request either names.
    pub fn is_the_author(&self, other: &Self) -> bool {
        self.kind == other.kind && self.name == other.name
    }

    /// The e-mail a commit carries, which Git requires and which names the author's kind.
    #[cfg(feature = "history")]
    pub(crate) fn commit_email(&self) -> String {
        format!("{}@tatolab.invalid", self.kind.as_str())
    }
}

/// Where an import's bytes come from; they reach the asset's path once, never the transaction.
/// On the wire it is one string: an absolute path, or an upload's SHA-256 in 64 lowercase hex
/// digits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum ProjectAssetImportSource {
    /// A file on this machine, by absolute path.
    FileOnThisMachine(PathBuf),
    /// Bytes an upload put in the project's uploads, by their SHA-256, which the import moves
    /// to the asset's path.
    UploadedContent(String),
}

impl TryFrom<String> for ProjectAssetImportSource {
    type Error = ProjectRepositoryRefusal;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        if std::path::Path::new(&source).is_absolute() {
            return Ok(Self::FileOnThisMachine(PathBuf::from(source)));
        }
        let names_an_upload = source.len() == 64
            && source
                .bytes()
                .all(|digit| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit));
        if names_an_upload {
            return Ok(Self::UploadedContent(source));
        }
        Err(ProjectRepositoryRefusal::ImportSourceNeitherAPathNorAnUpload(source))
    }
}

impl From<ProjectAssetImportSource> for String {
    fn from(source: ProjectAssetImportSource) -> Self {
        match source {
            ProjectAssetImportSource::FileOnThisMachine(path) => {
                path.to_string_lossy().into_owned()
            }
            ProjectAssetImportSource::UploadedContent(content_sha256) => content_sha256,
        }
    }
}

/// One action as its caller sent it, of whichever family, each tagged by its `operation`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProjectAction {
    /// An action on the project's assets.
    Asset(ProjectAssetAction),
    /// An action on one of the project's comp graphs.
    CompGraph(crate::comp_graph_action::CompGraphAction),
    /// An action on how people see the project.
    Settings(ProjectSettingsAction),
}

/// One action on how people see a project, as every caller sends it and history records it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectSettingsAction {
    /// Name the project `name`.
    SetProjectName { name: String },
    /// Describe the project as `description`, `None` for none.
    SetProjectDescription { description: Option<String> },
    /// Make the media asset `cover` the project's cover, `None` for none.
    SetProjectCover { cover: Option<Uuid> },
    /// File the node type `node_type` under `group` in the project, or with `None` put it back
    /// under the group its author declared.
    SetNodeTypeGroup {
        node_type: String,
        group: Option<String>,
    },
    /// Take the project's color spaces, displays, views and looks from the OpenColorIO config
    /// `config`, a built-in one by its `ocio://` name or a file by its path inside the project,
    /// or with `None` from OCIO's ACES studio config.
    SetProjectOcio { ocio: Option<String> },
    /// Join a control to an input as `binding` says, in place of the binding of the same UUID when
    /// the project holds one.
    SetExternalControlBinding {
        binding: Box<ExternalControlBinding>,
    },
    /// Take away the binding `binding`.
    RemoveExternalControlBinding { binding: Uuid },
}

#[cfg(feature = "history")]
impl ProjectSettingsAction {
    /// The operation this action records against `project_file` as it is now.
    pub(crate) fn operation_against(
        &self,
        project_file: &TatolabProjectFile,
    ) -> ProjectSettingsOperation {
        match self.clone() {
            Self::SetProjectName { name } => ProjectSettingsOperation::SetProjectName {
                from: project_file.name.clone(),
                to: name,
            },
            Self::SetProjectDescription { description } => {
                ProjectSettingsOperation::SetProjectDescription {
                    from: project_file.description.clone(),
                    to: description,
                }
            }
            Self::SetProjectCover { cover } => ProjectSettingsOperation::SetProjectCover {
                from: project_file.cover,
                to: cover,
            },
            Self::SetNodeTypeGroup { node_type, group } => {
                ProjectSettingsOperation::SetNodeTypeGroup {
                    from: project_file.node_type_groups.get(&node_type).cloned(),
                    node_type,
                    to: group,
                }
            }
            Self::SetProjectOcio { ocio } => ProjectSettingsOperation::SetProjectOcio {
                from: project_file.ocio.clone(),
                to: ocio,
            },
            Self::SetExternalControlBinding { binding } => {
                the_change_of_an_external_control_binding(
                    project_file,
                    binding.binding,
                    Some(binding),
                )
            }
            Self::RemoveExternalControlBinding { binding } => {
                the_change_of_an_external_control_binding(project_file, binding, None)
            }
        }
    }
}

/// The change of the binding `binding` of `project_file` to `to`, `None` to take it away.
#[cfg(feature = "history")]
fn the_change_of_an_external_control_binding(
    project_file: &TatolabProjectFile,
    binding: Uuid,
    to: Option<Box<ExternalControlBinding>>,
) -> ProjectSettingsOperation {
    let held_at = project_file.place_of_the_external_control_binding(binding);
    ProjectSettingsOperation::ChangeExternalControlBinding {
        binding,
        place: held_at.unwrap_or(project_file.external_control_bindings.len()),
        from: held_at.map(|place| Box::new(project_file.external_control_bindings[place].clone())),
        to,
    }
}

/// One action on a project's assets, as every caller sends it and history records it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectAssetAction {
    /// Track new bytes as an asset at `asset_path`, of `kind` or the kind its extension implies;
    /// with no `asset_path`, at `file_name` (the source's own name when absent) in the kind's
    /// standard folder, numbered past a name already taken there.
    ImportAsset {
        source: ProjectAssetImportSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<ProjectAssetKind>,
        #[serde(default, skip_serializing_if = "Map::is_empty")]
        import_settings: Map<String, Value>,
    },
    /// Put an asset at another path of the project, its sidecar going with it.
    RelocateAsset { asset: Uuid, to_path: String },
    /// Stop tracking an asset; its file leaves the project and nothing keeps its bytes.
    DeleteAsset { asset: Uuid },
    /// Replace an asset's import settings.
    SetAssetSettings {
        asset: Uuid,
        import_settings: Map<String, Value>,
    },
    /// Put new bytes at an asset's path, the asset keeping its UUID.
    ReplaceAsset {
        asset: Uuid,
        source: ProjectAssetImportSource,
    },
    /// Write a new comp asset's graph document at `path`, holding no node, shown as
    /// `display_name`.
    CreateComp { path: String, display_name: String },
    /// Take a comp asset's graph document out of the project.
    DeleteComp { comp_asset: Uuid },
    /// Show a comp asset under `display_name`, written in its graph document.
    SetCompDisplayName {
        comp_asset: Uuid,
        display_name: String,
    },
}

/// One change a transaction made, recorded with everything its inverse needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProjectAssetOperation {
    /// The asset began to be tracked.
    ImportAsset { asset: ProjectAsset },
    /// The asset's path changed.
    RelocateAsset {
        asset: Uuid,
        from: ProjectRelativeAssetPath,
        to: ProjectRelativeAssetPath,
    },
    /// The asset stopped being tracked.
    DeleteAsset { asset: ProjectAsset },
    /// The asset's import settings changed, the asset then at `path`.
    SetAssetSettings {
        asset: Uuid,
        path: ProjectRelativeAssetPath,
        from: Map<String, Value>,
        to: Map<String, Value>,
    },
    /// The asset's bytes at `path` were replaced: its sidecar records `to` where it recorded
    /// `from`.
    ReplaceAssetContent {
        asset: Uuid,
        path: ProjectRelativeAssetPath,
        from: ProjectAssetContent,
        to: ProjectAssetContent,
    },
}

/// The bytes an asset's sidecar records: their SHA-256, lowercase hex, and their length.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAssetContent {
    /// The SHA-256 of the bytes, lowercase hex.
    pub content_sha256: String,
    /// The length of the bytes.
    pub content_byte_len: u64,
}

impl ProjectAssetOperation {
    /// The operation that undoes this one.
    pub fn inverse(&self) -> Self {
        match self {
            Self::ImportAsset { asset } => Self::DeleteAsset {
                asset: asset.clone(),
            },
            Self::DeleteAsset { asset } => Self::ImportAsset {
                asset: asset.clone(),
            },
            Self::RelocateAsset { asset, from, to } => Self::RelocateAsset {
                asset: *asset,
                from: to.clone(),
                to: from.clone(),
            },
            Self::SetAssetSettings {
                asset,
                path,
                from,
                to,
            } => Self::SetAssetSettings {
                asset: *asset,
                path: path.clone(),
                from: to.clone(),
                to: from.clone(),
            },
            Self::ReplaceAssetContent {
                asset,
                path,
                from,
                to,
            } => Self::ReplaceAssetContent {
                asset: *asset,
                path: path.clone(),
                from: to.clone(),
                to: from.clone(),
            },
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::ImportAsset { asset } => format!("import_asset {}", asset.path),
            Self::DeleteAsset { asset } => format!("delete_asset {}", asset.path),
            Self::RelocateAsset { from, to, .. } => format!("relocate_asset {from} -> {to}"),
            Self::SetAssetSettings { asset, .. } => format!("set_asset_settings {asset}"),
            Self::ReplaceAssetContent { path, .. } => format!("replace_asset {path}"),
        }
    }
}

/// Where the files an import places come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectImportFiles {
    /// A copy staged inside the project's runtime folder before the transaction, by its path
    /// relative to the project; the transaction moves it into place.
    StagedCopy { staged_at: String },
    /// The import's folder as the project's history recorded it at `commit`.
    RecordedAtCommit { commit: String },
}

/// Where the bytes a file write puts at its path come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFileContent {
    /// A copy staged inside the project's runtime folder before the transaction, by its path
    /// relative to the project; the transaction moves it into place.
    StagedCopy { staged_at: String },
    /// The file as the project's history recorded it at `commit`.
    RecordedAtCommit { commit: String },
}

/// One change to a file of the project that is no asset, recorded with what its inverse needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProjectFileOperation {
    /// The file at `path` was written with `content`, over a file there when
    /// `replaced_a_file`.
    WriteProjectFile {
        path: ProjectRelativeFilePath,
        content: ProjectFileContent,
        replaced_a_file: bool,
    },
    /// The file at `path` was taken out.
    RemoveProjectFile { path: ProjectRelativeFilePath },
}

impl ProjectFileOperation {
    /// The operation that undoes this one, applied when history is at `parent_commit`: the
    /// bytes it replaced or took out are read back from that commit.
    pub fn inverse_at(&self, parent_commit: &str) -> Self {
        let recorded_before = ProjectFileContent::RecordedAtCommit {
            commit: parent_commit.to_owned(),
        };
        match self.clone() {
            Self::WriteProjectFile {
                path,
                replaced_a_file: false,
                ..
            } => Self::RemoveProjectFile { path },
            Self::WriteProjectFile {
                path,
                replaced_a_file: true,
                ..
            } => Self::WriteProjectFile {
                path,
                content: recorded_before,
                replaced_a_file: true,
            },
            Self::RemoveProjectFile { path } => Self::WriteProjectFile {
                path,
                content: recorded_before,
                replaced_a_file: false,
            },
        }
    }

    /// The file the operation changes.
    pub fn path(&self) -> &ProjectRelativeFilePath {
        match self {
            Self::WriteProjectFile { path, .. } | Self::RemoveProjectFile { path } => path,
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::WriteProjectFile { path, .. } => format!("write_project_file {path}"),
            Self::RemoveProjectFile { path } => format!("remove_project_file {path}"),
        }
    }
}

/// One change to the projects this one imports, recorded with what its inverse needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProjectImportOperation {
    /// The import's folder was placed, replacing the import `replacing` when it names one.
    PlaceImport {
        import: ProjectImport,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replacing: Option<ProjectImport>,
        files: ProjectImportFiles,
    },
    /// The import's folder was taken out.
    RemoveImport { import: ProjectImport },
}

impl ProjectImportOperation {
    /// The operation that undoes this one, applied when history is at `parent_commit`: the
    /// files it took out are read back from that commit.
    pub fn inverse_at(&self, parent_commit: &str) -> Self {
        let recorded_before = ProjectImportFiles::RecordedAtCommit {
            commit: parent_commit.to_owned(),
        };
        match self.clone() {
            Self::PlaceImport {
                import,
                replacing: None,
                ..
            } => Self::RemoveImport { import },
            Self::PlaceImport {
                import,
                replacing: Some(replaced),
                ..
            } => Self::PlaceImport {
                import: replaced,
                replacing: Some(import),
                files: recorded_before,
            },
            Self::RemoveImport { import } => Self::PlaceImport {
                import,
                replacing: None,
                files: recorded_before,
            },
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::PlaceImport {
                import,
                replacing: None,
                ..
            } => format!("add_dependency imports/{}", import.folder),
            Self::PlaceImport { import, .. } => {
                format!("update_dependency imports/{}", import.folder)
            }
            Self::RemoveImport { import } => {
                format!("remove_dependency imports/{}", import.folder)
            }
        }
    }
}

/// One comp asset's graph document written into the project or taken out of it whole,
/// recorded with the document so its inverse can restore it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProjectCompDocumentOperation {
    /// The comp asset's graph document was written at `path`.
    CreateCompDocument {
        comp: Uuid,
        path: ProjectRelativeAssetPath,
        document: Value,
    },
    /// The comp asset's graph document at `path` was taken out.
    DeleteCompDocument {
        comp: Uuid,
        path: ProjectRelativeAssetPath,
        document: Value,
    },
    /// The name the comp asset is shown under changed in its graph document at `path`;
    /// `None` shows it under its file name.
    SetCompDisplayName {
        comp: Uuid,
        path: ProjectRelativeAssetPath,
        from: Option<String>,
        to: Option<String>,
    },
}

impl ProjectCompDocumentOperation {
    /// The operation that undoes this one.
    pub fn inverse(&self) -> Self {
        match self.clone() {
            Self::CreateCompDocument {
                comp,
                path,
                document,
            } => Self::DeleteCompDocument {
                comp,
                path,
                document,
            },
            Self::DeleteCompDocument {
                comp,
                path,
                document,
            } => Self::CreateCompDocument {
                comp,
                path,
                document,
            },
            Self::SetCompDisplayName {
                comp,
                path,
                from,
                to,
            } => Self::SetCompDisplayName {
                comp,
                path,
                from: to,
                to: from,
            },
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::CreateCompDocument { path, .. } => format!("create_comp_document {path}"),
            Self::DeleteCompDocument { path, .. } => format!("delete_comp_document {path}"),
            Self::SetCompDisplayName { path, .. } => format!("set_comp_display_name {path}"),
        }
    }
}

/// One change to how people see a project, a field of `tatolab-project.json`, recorded with
/// its value before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProjectSettingsOperation {
    /// The project's name went from `from` to `to`.
    SetProjectName { from: String, to: String },
    /// The project's description went from `from` to `to`, `None` for none.
    SetProjectDescription {
        from: Option<String>,
        to: Option<String>,
    },
    /// The project's cover went from the image asset `from` to `to`, `None` for none.
    SetProjectCover {
        from: Option<Uuid>,
        to: Option<Uuid>,
    },
    /// The group the project files `node_type` under went from `from` to `to`, `None` for the
    /// group its author declared.
    SetNodeTypeGroup {
        node_type: String,
        from: Option<String>,
        to: Option<String>,
    },
    /// The OpenColorIO config the project takes its color from went from `from` to `to`,
    /// `None` for OCIO's ACES studio config.
    SetProjectOcio {
        from: Option<String>,
        to: Option<String>,
    },
    /// The binding `binding` of a control to an input went from `from` to `to`, `None` for no
    /// such binding, at `place` in the project's list.
    ChangeExternalControlBinding {
        binding: Uuid,
        place: usize,
        from: Option<Box<ExternalControlBinding>>,
        to: Option<Box<ExternalControlBinding>>,
    },
}

impl ProjectSettingsOperation {
    /// The operation that undoes this one.
    pub fn inverse(&self) -> Self {
        match self.clone() {
            Self::SetProjectName { from, to } => Self::SetProjectName { from: to, to: from },
            Self::SetProjectDescription { from, to } => {
                Self::SetProjectDescription { from: to, to: from }
            }
            Self::SetProjectCover { from, to } => Self::SetProjectCover { from: to, to: from },
            Self::SetNodeTypeGroup {
                node_type,
                from,
                to,
            } => Self::SetNodeTypeGroup {
                node_type,
                from: to,
                to: from,
            },
            Self::SetProjectOcio { from, to } => Self::SetProjectOcio { from: to, to: from },
            Self::ChangeExternalControlBinding {
                binding,
                place,
                from,
                to,
            } => Self::ChangeExternalControlBinding {
                binding,
                place,
                from: to,
                to: from,
            },
        }
    }

    /// Set the field this operation changes in `project_file` to its value after.
    #[cfg(feature = "history")]
    pub(crate) fn write_into(&self, project_file: &mut TatolabProjectFile) {
        match self {
            Self::SetProjectName { to, .. } => project_file.name = to.clone(),
            Self::SetProjectDescription { to, .. } => project_file.description = to.clone(),
            Self::SetProjectCover { to, .. } => project_file.cover = *to,
            Self::SetNodeTypeGroup { node_type, to, .. } => match to {
                Some(group) => {
                    project_file
                        .node_type_groups
                        .insert(node_type.clone(), group.clone());
                }
                None => {
                    project_file.node_type_groups.remove(node_type);
                }
            },
            Self::SetProjectOcio { to, .. } => project_file.ocio = to.clone(),
            Self::ChangeExternalControlBinding {
                binding, place, to, ..
            } => {
                let held_at = project_file.place_of_the_external_control_binding(*binding);
                let bindings = &mut project_file.external_control_bindings;
                if let Some(held_at) = held_at {
                    bindings.remove(held_at);
                }
                if let Some(to) = to {
                    let place = held_at.unwrap_or(*place).min(bindings.len());
                    bindings.insert(place, to.as_ref().clone());
                }
            }
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::SetProjectName { to, .. } => format!("rename_project {to}"),
            Self::SetProjectDescription { .. } => "set_project_description".to_owned(),
            Self::SetProjectCover { .. } => "set_project_cover".to_owned(),
            Self::SetNodeTypeGroup { node_type, .. } => format!("set_node_type_group {node_type}"),
            Self::SetProjectOcio { .. } => "set_project_ocio".to_owned(),
            Self::ChangeExternalControlBinding {
                binding, to: None, ..
            } => format!("remove_external_control_binding {binding}"),
            Self::ChangeExternalControlBinding { binding, .. } => {
                format!("set_external_control_binding {binding}")
            }
        }
    }
}

/// One change to one comp's graph: the comp by its asset's UUID, and the operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphOperationOnAComp {
    /// The comp whose graph document the operation edits.
    pub comp: Uuid,
    /// What it changed.
    #[serde(flatten)]
    pub graph_operation: CompGraphOperation,
}

/// One change a transaction made to a project: to its assets, or to a comp's graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProjectOperation {
    /// A change to the project's assets.
    Asset(ProjectAssetOperation),
    /// A change to one comp's graph.
    CompGraph(GraphOperationOnAComp),
    /// A change to the projects this one imports.
    Import(ProjectImportOperation),
    /// A comp asset's graph document written or taken out whole.
    CompDocument(ProjectCompDocumentOperation),
    /// A file of the project that is no asset written or taken out.
    File(ProjectFileOperation),
    /// A change to how people see the project.
    ProjectSettings(ProjectSettingsOperation),
}

impl ProjectOperation {
    /// The operation that undoes this one, applied when history is at `parent_commit`.
    pub fn inverse_at(&self, parent_commit: &str) -> Self {
        match self {
            Self::Asset(asset_operation) => Self::Asset(asset_operation.inverse()),
            Self::CompGraph(GraphOperationOnAComp {
                comp,
                graph_operation,
            }) => Self::CompGraph(GraphOperationOnAComp {
                comp: *comp,
                graph_operation: graph_operation.inverse(),
            }),
            Self::Import(import_operation) => {
                Self::Import(import_operation.inverse_at(parent_commit))
            }
            Self::CompDocument(comp_document_operation) => {
                Self::CompDocument(comp_document_operation.inverse())
            }
            Self::File(file_operation) => Self::File(file_operation.inverse_at(parent_commit)),
            Self::ProjectSettings(project_settings_operation) => {
                Self::ProjectSettings(project_settings_operation.inverse())
            }
        }
    }

    /// The operation as a commit's summary line names it.
    #[cfg(feature = "history")]
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::Asset(asset_operation) => asset_operation.summary(),
            Self::CompGraph(on_a_project) => on_a_project.graph_operation.summary(),
            Self::Import(import_operation) => import_operation.summary(),
            Self::CompDocument(comp_document_operation) => comp_document_operation.summary(),
            Self::File(file_operation) => file_operation.summary(),
            Self::ProjectSettings(project_settings_operation) => {
                project_settings_operation.summary()
            }
        }
    }
}

/// What a transaction is to the ones before it, which undo and redo follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectTransactionLineage {
    /// A new edit, which clears what its author could redo.
    NewEdit,
    /// The undo of the transaction this names.
    UndoOf(Uuid),
    /// The redo of the transaction this names, itself an edit or a redo.
    RedoOf(Uuid),
    /// A new edit that undoes at once each transaction it names, whoever made them, oldest first.
    TakingBack(Vec<Uuid>),
    /// The acceptance of the change made for the request this names, which edits nothing.
    AcceptanceOf(String),
}

/// Where an edit stands with its author's undo and redo now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTransactionUndoState {
    /// Its change holds, and its author's undo can reverse it.
    Applied,
    /// Undone, and its author's redo can reapply it.
    UndoneRedoable,
    /// Undone, and an edit its author made since means no redo reapplies it.
    UndoneNotRedoable,
}

/// The operations an undo or a redo applies, and what it is to the transaction it reverses.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectTransactionReversal {
    /// What the undo or redo changes, in order.
    pub operations: Vec<ProjectOperation>,
    /// The undo or redo it is.
    pub lineage: ProjectTransactionLineage,
}

/// The transaction format this runtime writes; it reads and undoes every older one.
pub const PROJECT_TRANSACTION_FORMAT_VERSION: u32 = 5;

fn project_transaction_format_version_before_it_was_recorded() -> u32 {
    1
}

/// A key the caller mints once per user gesture, so an action it sends again applies once.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct ProjectActionIdempotencyKey(String);

impl TryFrom<String> for ProjectActionIdempotencyKey {
    type Error = ProjectRepositoryRefusal;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        Self::from_caller(key)
    }
}

impl From<ProjectActionIdempotencyKey> for String {
    fn from(key: ProjectActionIdempotencyKey) -> Self {
        key.0
    }
}

impl ProjectActionIdempotencyKey {
    /// The key `key` names, refused when it is blank.
    pub fn from_caller(key: impl Into<String>) -> Result<Self, ProjectRepositoryRefusal> {
        let key = key.into();
        if key.trim().is_empty() {
            return Err(ProjectRepositoryRefusal::BlankIdempotencyKey);
        }
        Ok(Self(key))
    }

    /// The key as the caller sent it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProjectActionIdempotencyKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The part of a recorded transaction every format shares, read before the rest so a record
/// in a newer format is refused by name rather than by what it holds.
#[cfg(feature = "history")]
#[derive(Deserialize)]
pub(crate) struct ProjectTransactionEnvelopeHeader {
    #[serde(default = "project_transaction_format_version_before_it_was_recorded")]
    pub(crate) format_version: u32,
    pub(crate) transaction: Uuid,
    #[serde(default)]
    pub(crate) idempotency_key: Option<ProjectActionIdempotencyKey>,
}

/// A batch of operations applied whole: the unit of undo and of history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectTransaction {
    /// The format the transaction was recorded in, `1` for one recorded before it was written.
    #[serde(default = "project_transaction_format_version_before_it_was_recorded")]
    pub format_version: u32,
    /// The transaction's UUID.
    pub transaction: Uuid,
    /// Who made it.
    pub author: ProjectTransactionAuthor,
    /// The commit history was at when it applied, `None` for a project's first.
    pub parent_commit: Option<String>,
    /// What it changed, in order.
    pub operations: Vec<ProjectOperation>,
    /// What undoes it, in order.
    pub inverse_operations: Vec<ProjectOperation>,
    /// The transaction this one undoes, when it is an undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<Uuid>,
    /// The transaction this one redoes, when it is a redo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redoes: Option<Uuid>,
    /// Each transaction this one undoes at once, oldest first, when it undoes a whole change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub takes_back: Vec<Uuid>,
    /// The id of the request whose change this one accepts, when it is an acceptance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts_change: Option<String>,
    /// The key the caller sent it under, when it sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<ProjectActionIdempotencyKey>,
    /// The actions its caller sent, exactly as sent; empty for an undo, a redo, or a change the
    /// runtime made itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ProjectAction>,
    /// Each input value its actions set that a link overrode as it applied, as their answer
    /// named it; an action sent again under its key is answered with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs_overridden_by_links: Vec<GraphTransactionInputOverriddenByALink>,
    /// Each node a `connect` of its actions inserted on its link, and why, as their answer named
    /// it; an action sent again under its key is answered with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes_inserted_on_links: Vec<ProjectTransactionNodeInsertedOnALink>,
    /// Each link its actions made without judging it, and why, as their answer named it; an
    /// action sent again under its key is answered with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links_made_unjudged: Vec<ProjectTransactionLinkMadeUnjudged>,
}

/// A link an action made without judging it, on the comp `comp` as that comp's
/// document holds it, and why, in the runtime's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTransactionLinkMadeUnjudged {
    /// The comp whose document holds the link.
    pub comp: Uuid,
    /// The link, as that document holds it.
    pub link: CompGraphDocumentLink,
    /// Why it was made without being judged.
    pub why: String,
}

/// A node a `connect` inserted on the link it asked for, by its UUID, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTransactionNodeInsertedOnALink {
    /// The node's UUID.
    pub node: Uuid,
    /// Why the `connect` inserted it.
    pub inserted_because: GraphTransactionNodeInsertedBecause,
}

/// What the caller of a transaction sent, and what the answer it was sent named beside the
/// operations it applied.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectTransactionAsSentAndAnswered {
    /// The actions, exactly as sent.
    pub actions_as_sent: Vec<ProjectAction>,
    /// Each input value they set that a link overrides.
    pub inputs_overridden_by_links: Vec<GraphTransactionInputOverriddenByALink>,
    /// Each node a `connect` of theirs inserted on its link, and why.
    pub nodes_inserted_on_links: Vec<ProjectTransactionNodeInsertedOnALink>,
    /// Each link they made without judging it, and why.
    pub links_made_unjudged: Vec<ProjectTransactionLinkMadeUnjudged>,
}

impl ProjectTransaction {
    /// What it changed, in a line, as the project's history words it.
    #[cfg(feature = "history")]
    pub fn summary(&self) -> String {
        match &self.accepts_change {
            Some(change) => format!("accept_change {change:?}"),
            None => self
                .operations
                .iter()
                .map(ProjectOperation::summary)
                .collect::<Vec<_>>()
                .join("; "),
        }
    }

    /// What this transaction is to the ones before it.
    pub fn lineage(&self) -> ProjectTransactionLineage {
        match (self.undoes, self.redoes, &self.accepts_change) {
            (Some(undone), _, _) => ProjectTransactionLineage::UndoOf(undone),
            (None, Some(redone), _) => ProjectTransactionLineage::RedoOf(redone),
            (None, None, Some(change)) => ProjectTransactionLineage::AcceptanceOf(change.clone()),
            (None, None, None) if !self.takes_back.is_empty() => {
                ProjectTransactionLineage::TakingBack(self.takes_back.clone())
            }
            (None, None, None) => ProjectTransactionLineage::NewEdit,
        }
    }
}

/// What applying an action did: applied it now, or found it applied before under its key.
#[derive(Clone, Debug, PartialEq)]
pub enum ProjectActionApplyOutcome {
    /// Applied and committed by this call.
    AppliedNow(AppliedProjectTransaction),
    /// Applied by an earlier call under the same idempotency key; this call changed nothing.
    AppliedBeforeUnderItsKey(AppliedProjectTransaction),
}

impl ProjectActionApplyOutcome {
    /// Whether this call applied the transaction, rather than an earlier one under its key.
    pub fn was_applied_now(&self) -> bool {
        matches!(self, Self::AppliedNow(_))
    }

    /// The transaction, whichever call applied it.
    pub fn applied_transaction(&self) -> &AppliedProjectTransaction {
        match self {
            Self::AppliedNow(applied) | Self::AppliedBeforeUnderItsKey(applied) => applied,
        }
    }

    /// The transaction, whichever call applied it.
    pub fn into_applied_transaction(self) -> AppliedProjectTransaction {
        match self {
            Self::AppliedNow(applied) | Self::AppliedBeforeUnderItsKey(applied) => applied,
        }
    }
}

/// A transaction the runtime applied and the commit that records it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppliedProjectTransaction {
    /// The transaction.
    pub transaction: ProjectTransaction,
    /// The commit on `main` that records it.
    pub commit: String,
    /// When the commit was made, in whole seconds since the Unix epoch, for display only.
    pub applied_at_unix_seconds: i64,
    /// When what it changed took effect; `None` for one read back from history.
    #[serde(skip)]
    pub took_effect_at: Option<Instant>,
}

/// The same transaction in the same commit, whether just applied or read back from history.
impl PartialEq for AppliedProjectTransaction {
    fn eq(&self, other: &Self) -> bool {
        self.transaction == other.transaction
            && self.commit == other.commit
            && self.applied_at_unix_seconds == other.applied_at_unix_seconds
    }
}
