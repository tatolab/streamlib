// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::compiler::compiler_ops::node_interpreter_describe::{
    LAUNCH_DESCRIBE_BOUND, a_node_interpreter_describes,
    describe_and_register_node_types_in_a_node_interpreter,
    describe_the_node_types_of_the_projects_launch_within,
    register_the_node_types_described_at_the_projects_launch,
};
use crate::core::compiler::compiler_ops::node_interpreter_saved_value_cast::{
    WhereAConversionRunsOutOfProject, the_saved_value_cast_of_a_function_node_conversion,
};
use crate::core::compiler::compiler_ops::node_interpreter_spawn_host::LoadedProjectAHelperProcessBelongsTo;
use crate::core::descriptors::{NodeClassImportPath, PinConversion};
use crate::core::error::{Error, Result};
use crate::core::nodes::NodeTypesOneProjectResolves;
use crate::core::pubsub::{LoadedProjectIdentity, RuntimeEvent};

use crate::core::runtime::ProjectEnvironment;

pub(crate) struct NodeInterpreterLaunchRecordOfOneProject {
    project_identity: LoadedProjectIdentity,
    project_directory: Arc<Path>,
    project_environment: Option<ProjectEnvironment>,
    node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,
    the_project_its_helpers_belong_to: LoadedProjectAHelperProcessBelongsTo,
    runs_out_of_project_interrupted_by_the_host: Arc<AtomicBool>,
    its_installed_modules_could_not_be_read: AtomicBool,
}

impl NodeInterpreterLaunchRecordOfOneProject {
    pub(crate) fn new(
        project_identity: LoadedProjectIdentity,
        project_directory: Arc<Path>,
        project_environment: Option<ProjectEnvironment>,
        node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,
        the_project_its_helpers_belong_to: LoadedProjectAHelperProcessBelongsTo,
    ) -> Self {
        let launch_record = Self {
            project_identity,
            project_directory,
            project_environment,
            node_types_this_project_resolves,
            the_project_its_helpers_belong_to,
            runs_out_of_project_interrupted_by_the_host: Arc::new(AtomicBool::new(false)),
            its_installed_modules_could_not_be_read: AtomicBool::new(false),
        };
        launch_record.resolve_the_views_the_comps_project_brings_as_they_are_on_disk();
        launch_record
    }

    /// Resolve each view the comp's project and its imports bring, as their `views/` are on
    /// disk now, as a node type of this comp. A comp whose directory holds no project brings
    /// none; one whose views cannot be listed is warned about and brings none.
    pub(crate) fn resolve_the_views_the_comps_project_brings_as_they_are_on_disk(&self) {
        let views = match streamlib_project_repository::every_view_a_project_and_its_imports_bring(
            &self.project_directory,
        ) {
            Ok(views) => views,
            Err(streamlib_project_repository::ProjectRepositoryRefusal::NotAProject { .. }) => {
                Vec::new()
            }
            Err(refusal) => {
                tracing::warn!(
                    project_directory = %self.project_directory.display(),
                    %refusal,
                    "the project's project views are no node types: they could not be listed"
                );
                Vec::new()
            }
        };
        self.node_types_this_project_resolves
            .replace_the_view_types_this_comps_project_brings(&views);
    }

    /// The node types this project resolves, which a live add checks its
    /// config's references against.
    pub(crate) fn node_types_this_project_resolves(&self) -> &NodeTypesOneProjectResolves {
        &self.node_types_this_project_resolves
    }

    /// Whether the describe of its launch failed, so which installed module declares a node type is
    /// not known.
    pub(crate) fn its_installed_modules_could_not_be_read(&self) -> bool {
        self.its_installed_modules_could_not_be_read
            .load(Ordering::SeqCst)
    }

    pub(crate) fn project_environment(&self) -> Option<&ProjectEnvironment> {
        self.project_environment.as_ref()
    }

    pub(crate) fn interrupt_every_run_out_of_project(&self) {
        self.runs_out_of_project_interrupted_by_the_host
            .store(true, Ordering::SeqCst);
    }

    pub(crate) fn describe_and_register_every_type_a_load_names<'a>(
        &self,
        node_types: impl IntoIterator<Item = &'a NodeClassImportPath>,
        lend_directory: Option<&Path>,
    ) -> Result<()> {
        self.resolve_the_views_the_comps_project_brings_as_they_are_on_disk();
        let mut node_types_to_describe: Vec<NodeClassImportPath> = Vec::new();
        for node_type in node_types {
            if a_node_interpreter_describes(node_type)
                && !self
                    .node_types_this_project_resolves
                    .is_a_natively_compiled_node_type(node_type)
                && !self
                    .node_types_this_project_resolves
                    .is_a_view_type_of_this_comps_project(node_type)
                && !node_types_to_describe.contains(node_type)
            {
                node_types_to_describe.push(node_type.clone());
            }
        }
        self.describe_and_register(&node_types_to_describe, lend_directory)
    }

    pub(crate) fn a_live_add_must_describe(&self, node_type: &NodeClassImportPath) -> bool {
        if !a_node_interpreter_describes(node_type)
            || self
                .node_types_this_project_resolves
                .descriptor(node_type)
                .is_some()
        {
            return false;
        }
        self.resolve_the_views_the_comps_project_brings_as_they_are_on_disk();
        self.node_types_this_project_resolves
            .descriptor(node_type)
            .is_none()
    }

    /// Describe and register `node_type` into this project for a live add.
    pub(crate) fn describe_and_register_a_type_a_live_add_names(
        &self,
        node_type: &NodeClassImportPath,
        lend_directory: Option<&Path>,
    ) -> Result<()> {
        self.describe_and_register(std::slice::from_ref(node_type), lend_directory)
    }

    /// Describe every class installed distributions declare in `tatolab.nodes`,
    /// and every class the project's own code declares, and register each into
    /// this comp, so its catalog and its bundle menu list them before a graph
    /// names one. A project with no environment or no lend directory has
    /// no interpreter to read them in; a describe that fails is warned about
    /// and leaves the comp as it was, since no graph depends on it.
    pub(crate) fn describe_and_register_the_node_types_of_the_projects_launch(
        &self,
        lend_directory: Option<&Path>,
    ) {
        let (Some(project_environment), Some(lend_directory)) =
            (self.project_environment.as_ref(), lend_directory)
        else {
            return;
        };
        self.install_once_the_cast_of_each_python_function_node_conversion(
            project_environment,
            lend_directory,
        );
        let described = describe_the_node_types_of_the_projects_launch_within(
            project_environment,
            lend_directory,
            LAUNCH_DESCRIBE_BOUND,
            &self.the_project_its_helpers_belong_to,
            &|| {
                self.runs_out_of_project_interrupted_by_the_host
                    .load(Ordering::SeqCst)
            },
        );
        let described = match described {
            Ok(described) => described,
            Err(refusal) => {
                tracing::warn!(
                    %refusal,
                    "the comp's installed modules and its project's own code were not \
                     described, so its node catalog lists none of their node types until a \
                     graph names one"
                );
                self.its_installed_modules_could_not_be_read
                    .store(true, Ordering::SeqCst);
                return;
            }
        };
        let registered = register_the_node_types_described_at_the_projects_launch(
            &self.node_types_this_project_resolves,
            described,
            project_environment,
            lend_directory,
            &self.the_project_its_helpers_belong_to,
        );
        for node_type in registered {
            self.project_identity.publish_on_this_projects_topic(
                RuntimeEvent::RuntimeDidRegisterNodeType { node_type },
            );
        }
    }

    /// Install, the first time only, the cast of a saved value through each Python function
    /// node conversion this project registers: its body run once in `project_environment`'s
    /// interpreter, which the host's interrupt kills as it kills a describe.
    fn install_once_the_cast_of_each_python_function_node_conversion(
        &self,
        project_environment: &ProjectEnvironment,
        lend_directory: &Path,
    ) {
        self.node_types_this_project_resolves
            .install_once_the_saved_value_cast_of_each_function_node_conversion(|| {
                let where_a_conversion_runs_out_of_project = WhereAConversionRunsOutOfProject {
                    project_environment: project_environment.clone(),
                    lend_directory: Arc::new(lend_directory.to_path_buf()),
                    the_project_it_belongs_to: self.the_project_its_helpers_belong_to.clone(),
                    interrupted_by_the_host: Arc::clone(
                        &self.runs_out_of_project_interrupted_by_the_host,
                    ),
                };
                move |conversion: &PinConversion| {
                    the_saved_value_cast_of_a_function_node_conversion(
                        conversion.node_type.clone(),
                        conversion.input_port_name.clone(),
                        where_a_conversion_runs_out_of_project.clone(),
                    )
                }
            });
    }

    /// Describe and register `node_types`, each view no node takes left out of the describe and
    /// refused by name with why, so one such view refuses no other type.
    fn describe_and_register(
        &self,
        node_types: &[NodeClassImportPath],
        lend_directory: Option<&Path>,
    ) -> Result<()> {
        let mut views_no_node_takes: Vec<(NodeClassImportPath, String)> = Vec::new();
        let mut node_types_of_node_code: Vec<NodeClassImportPath> = Vec::new();
        for node_type in node_types {
            match self
                .node_types_this_project_resolves
                .why_no_node_takes_the_view(node_type)
            {
                Some(why_no_node_takes_it) => {
                    views_no_node_takes.push((node_type.clone(), why_no_node_takes_it));
                }
                None => node_types_of_node_code.push(node_type.clone()),
            }
        }
        let described = self.describe_and_register_in_the_projects_interpreter(
            &node_types_of_node_code,
            lend_directory,
        );
        if views_no_node_takes.is_empty() {
            return described;
        }
        let refusal_of_each_view = views_no_node_takes
            .into_iter()
            .map(|(view_type, why_no_node_takes_it)| (vec![view_type], why_no_node_takes_it));
        match described {
            Ok(()) => Err(node_types_not_described_each_with_its_refusal(
                refusal_of_each_view.collect(),
            )),
            Err(Error::NodeTypesNotDescribed {
                node_types,
                refusal,
            }) => Err(node_types_not_described_each_with_its_refusal(
                std::iter::once((node_types, refusal))
                    .chain(refusal_of_each_view)
                    .collect(),
            )),
            Err(refusal) => Err(refusal),
        }
    }

    fn describe_and_register_in_the_projects_interpreter(
        &self,
        node_types: &[NodeClassImportPath],
        lend_directory: Option<&Path>,
    ) -> Result<()> {
        if node_types.is_empty() {
            return Ok(());
        }
        let Some(project_environment) = self.project_environment.as_ref() else {
            return Err(Error::NodeTypesNotDescribed {
                node_types: node_types.to_vec(),
                refusal: "a type that is not a built-in is described in the project's own \
                          interpreter, and this project was loaded with no project environment — \
                          load the comp with its project directory and interpreter"
                    .to_string(),
            });
        };
        let Some(lend_directory) = lend_directory else {
            return Err(Error::NodeTypesNotDescribed {
                node_types: node_types.to_vec(),
                refusal: "a type that is not a built-in is described in the project's own \
                          interpreter, and this runtime's host gave it no lend directory to \
                          start one from"
                    .to_string(),
            });
        };
        self.install_once_the_cast_of_each_python_function_node_conversion(
            project_environment,
            lend_directory,
        );
        // Each folder is described whatever another refused, so a type one interpreter
        // refuses leaves every other type registered and only its own node held.
        let mut refusal_of_each_folder: Vec<(Vec<NodeClassImportPath>, String)> = Vec::new();
        for node_types_of_one_import_folder in
            node_types_grouped_by_the_import_folder_holding_their_code(node_types)
        {
            match describe_and_register_node_types_in_a_node_interpreter(
                &self.node_types_this_project_resolves,
                &node_types_of_one_import_folder,
                project_environment,
                lend_directory,
                &self.the_project_its_helpers_belong_to,
                &|| {
                    self.runs_out_of_project_interrupted_by_the_host
                        .load(Ordering::SeqCst)
                },
            ) {
                Ok(()) => {}
                Err(Error::NodeTypesNotDescribed {
                    node_types,
                    refusal,
                }) => refusal_of_each_folder.push((node_types, refusal)),
                Err(refusal) => return Err(refusal),
            }
        }
        let not_described: HashSet<&NodeClassImportPath> = refusal_of_each_folder
            .iter()
            .flat_map(|(node_types, _)| node_types)
            .collect();
        for node_type in node_types {
            if !not_described.contains(&node_type) {
                self.project_identity.publish_on_this_projects_topic(
                    RuntimeEvent::RuntimeDidRegisterNodeType {
                        node_type: node_type.clone(),
                    },
                );
            }
        }
        if refusal_of_each_folder.is_empty() {
            Ok(())
        } else {
            Err(node_types_not_described_each_with_its_refusal(
                refusal_of_each_folder,
            ))
        }
    }
}

/// One refusal of every type `refusals` names, in its order: the only refusal's words alone, or
/// each refusal on a line of its own after the types it refuses, as the interpreter's refusal of
/// several types reads.
fn node_types_not_described_each_with_its_refusal(
    refusals: Vec<(Vec<NodeClassImportPath>, String)>,
) -> Error {
    let refusal = match refusals.as_slice() {
        [(_, the_only_refusal)] => the_only_refusal.clone(),
        several_refusals => several_refusals
            .iter()
            .map(|(node_types, refusal)| {
                let node_types_refused = node_types
                    .iter()
                    .map(|node_type| format!("`{}`", node_type.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{node_types_refused}: {refusal}")
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    Error::NodeTypesNotDescribed {
        node_types: refusals
            .into_iter()
            .flat_map(|(node_types, _)| node_types)
            .collect(),
        refusal,
    }
}

/// `node_types` split by the import folder whose node code defines each, the project's own and
/// its venv's first, in their order: one interpreter imports one module per top-level name, so
/// each folder's types are described in an interpreter of their own.
fn node_types_grouped_by_the_import_folder_holding_their_code(
    node_types: &[NodeClassImportPath],
) -> Vec<Vec<NodeClassImportPath>> {
    let mut node_types_by_import_folder: std::collections::BTreeMap<
        Option<&str>,
        Vec<NodeClassImportPath>,
    > = std::collections::BTreeMap::new();
    for node_type in node_types {
        node_types_by_import_folder
            .entry(
                node_type
                    .import_folder_and_class_import_path()
                    .map(|(import_folder, _)| import_folder),
            )
            .or_default()
            .push(node_type.clone());
    }
    node_types_by_import_folder.into_values().collect()
}

pub(crate) struct RuntimeUnitPathTheHostHandsTheEngineOnce {
    what_the_path_is: &'static str,
    held: std::sync::OnceLock<PathBuf>,
}

impl RuntimeUnitPathTheHostHandsTheEngineOnce {
    /// None held yet, refusals naming the path as `what_the_path_is`.
    pub(crate) const fn naming(what_the_path_is: &'static str) -> Self {
        Self {
            what_the_path_is,
            held: std::sync::OnceLock::new(),
        }
    }

    /// Hold `path`, refusing a second one: what the engine already started
    /// uses the first.
    pub(crate) fn set(&self, path: PathBuf) -> Result<()> {
        self.held.set(path).map_err(|refused_path| {
            Error::Runtime(format!(
                "this runtime was already handed {} {}, so {} was refused",
                self.what_the_path_is,
                self.held
                    .get()
                    .map(|held| held.display().to_string())
                    .unwrap_or_default(),
                refused_path.display()
            ))
        })
    }

    pub(crate) fn get(&self) -> Option<&Path> {
        self.held.get().map(PathBuf::as_path)
    }
}

#[cfg(test)]
mod tests;
