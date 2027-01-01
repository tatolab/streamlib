// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One change to how people see a project: as its caller asks for it, and as history records it
//! with its inverse.

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::ExternalControlBinding;
use uuid::Uuid;

#[cfg(feature = "history")]
use crate::project_file::TatolabProjectFile;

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
