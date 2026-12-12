// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on a project's imports of other projects: added, updated, listed and removed,
//! and an imported project's stream placed in a graph.

use std::path::PathBuf;
use std::sync::Arc;

use streamlib::sdk::runtime::ProjectLifecycleActionState;
use tokio::sync::broadcast::error::RecvError;

use streamlib_control_contract::{
    AddDependencyRequest, ListDependenciesRequest, RemoveDependencyRequest,
    UpdateDependencyRequest, UseDependencyCompRequest,
};
use streamlib_project_repository::{
    AppliedProjectTransaction, ModuleArchiveImport, PYPROJECT_FILE_NAME, ProjectActionApplyOutcome,
    ProjectImport, ProjectImportOperation, ProjectOperation, ProjectRepositoriesOpenInThisRuntime,
    ProjectRepository, ProjectRepositoryOneWriterAtATime, ProjectRepositoryRefusal,
    ProjectTransactionAuthor, StreamGraphAction,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DependencyTransactionToolResult, ListDependenciesToolResult, ListedProjectDependencyOnTheWire,
    ProjectDependencyOnTheWire, UpdateDependencyToolResult,
};
use uuid::Uuid;

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change,
};
use crate::control_operations_on_project_assets::the_idempotency_key_a_caller_sent;
use crate::module_archive_releases_up_to_this_runtime::{
    the_module_archives_the_project_takes_at_this_runtime,
    the_newest_module_archives_up_to_this_runtime,
};
use crate::stream_graph_transaction_executor::StreamGraphTransactionExecutor;
use streamlib_control_contract::GraphEditMode;

impl ControlOperationDispatcher {
    pub(crate) async fn add_dependency(
        &self,
        AddDependencyRequest {
            project_directory,
            source,
            folder,
            author,
            idempotency_key,
        }: AddDependencyRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<DependencyTransactionToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        let project_repositories = Arc::clone(&self.project_repositories);
        let answered = tokio::task::spawn_blocking(move || {
            let project_repository =
                the_project_repository_open_at(&project_repositories, &project_directory)?;
            let mut project_repository_held = project_repository.lock();
            let idempotency_key = the_idempotency_key_a_caller_sent(idempotency_key)?;
            let outcome = project_repository_held.add_dependency(
                &author,
                idempotency_key.as_ref(),
                &source,
                folder.as_deref(),
            )?;
            project_repositories
                .announce_the_transaction_if_applied_now(&project_repository_held, &outcome);
            let venv_to_make_current =
                VenvToMakeCurrent::once_applied_now(&project_repository_held, &outcome);
            let applied = outcome.into_applied_transaction();
            let added = the_import_the_transaction_placed(&applied)?;
            Ok::<_, ControlOperationRefusal>((
                DependencyTransactionToolResult {
                    dependency: the_dependency_on_the_wire(&added),
                    transaction: applied.transaction.transaction.to_string(),
                    commit: applied.commit,
                },
                venv_to_make_current,
            ))
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "add_dependency failed: the call",
        ))?
        .map_err(|refusal| refusal.with_its_words_after("add_dependency failed"))?;
        let (answered, venv_to_make_current) = answered;
        self.make_the_venv_current_and_announce_it(venv_to_make_current);
        Ok(answered)
    }

    pub(crate) async fn update_dependency(
        &self,
        UpdateDependencyRequest {
            project_directory,
            project,
            source,
            overwrite_edited_files,
            author,
            idempotency_key,
        }: UpdateDependencyRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<UpdateDependencyToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        let project = the_import_named(&project)
            .map_err(|refusal| format!("update_dependency failed: {refusal}"))?;
        let overwrite_edited_files = overwrite_edited_files.unwrap_or(false);
        let operations_on_the_loaded_streams = Arc::clone(&self.operations_on_the_loaded_streams);
        let project_repositories = Arc::clone(&self.project_repositories);
        let async_runtime = tokio::runtime::Handle::current();
        let answered = tokio::task::spawn_blocking(move || {
            let project_repository =
                the_project_repository_open_at(&project_repositories, &project_directory)?;
            let mut project_repository_held = project_repository.lock();
            let idempotency_key = the_idempotency_key_a_caller_sent(idempotency_key)?;
            let files_the_update_overwrites = match project_repository_held.import(project) {
                Ok(held) if overwrite_edited_files => {
                    project_repository_held.files_edited_in_the_import(&held)?
                }
                _ => Vec::new(),
            };
            let outcome = match project_repository_held.update_dependency(
                &author,
                idempotency_key.as_ref(),
                project,
                source.as_deref(),
                overwrite_edited_files,
            ) {
                Ok(outcome) => outcome,
                Err(ProjectRepositoryRefusal::ImportEditedSinceItsCopy {
                    edited_files, ..
                }) => {
                    let held = project_repository_held.import(project)?;
                    return Ok::<_, ControlOperationRefusal>((
                        UpdateDependencyToolResult {
                            dependency: the_dependency_on_the_wire(&held),
                            edited_files,
                            overwrite_confirmation_needed: true,
                            transaction: None,
                            commit: None,
                        },
                        None,
                    ));
                }
                Err(refusal) => return Err(refusal.into()),
            };
            project_repositories
                .announce_the_transaction_if_applied_now(&project_repository_held, &outcome);
            let venv_to_make_current =
                VenvToMakeCurrent::once_applied_now(&project_repository_held, &outcome);
            let applied_now = outcome.was_applied_now();
            let applied = outcome.into_applied_transaction();
            let updated = the_import_the_transaction_placed(&applied)?;
            let importing_project_directory =
                project_repository_held.project_directory().to_path_buf();
            drop(project_repository_held);
            if applied_now {
                StreamGraphTransactionExecutor {
                    operations_on_the_loaded_streams: operations_on_the_loaded_streams.as_ref(),
                    project_repositories: &project_repositories,
                    async_runtime: &async_runtime,
                }
                .reconcile_each_loaded_stream_holding_a_stream_fragment(
                    &importing_project_directory,
                );
            }
            Ok((
                UpdateDependencyToolResult {
                    dependency: the_dependency_on_the_wire(&updated),
                    edited_files: files_the_update_overwrites,
                    overwrite_confirmation_needed: false,
                    transaction: Some(applied.transaction.transaction.to_string()),
                    commit: Some(applied.commit),
                },
                venv_to_make_current,
            ))
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "update_dependency failed: the call",
        ))?
        .map_err(|refusal| refusal.with_its_words_after("update_dependency failed"))?;
        let (answered, venv_to_make_current) = answered;
        self.make_the_venv_current_and_announce_it(venv_to_make_current);
        Ok(answered)
    }

    /// Bring each import the project in `project_directory` records to this runtime, as a load
    /// from scratch asks before it is queued. First its modules, as one transaction by the
    /// runtime: each `tatolab-*` module its `pyproject.toml` requires from an index becomes an
    /// import of that module's archive, which takes the requirement out, and each import of a
    /// module archive Tatolab publishes moves to the newest release of its module up to this
    /// runtime's version; a module with no such archive is left as the project holds it, and a
    /// refused transaction is named in the log. Then each import that transaction did not just
    /// copy is copied again from the
    /// source it was copied from, each as one transaction by the runtime. An import edited
    /// since its copy, or one whose source does not copy, is left as it is and named in the
    /// log, and a directory holding no project is left for the load to fail. Nothing is copied
    /// unless the project is open as `the_load_is_of_an_open_project` says, since the load is
    /// then refused: an open of a project already open, or a reload of one that is not.
    pub(crate) async fn copy_each_recorded_import_of_the_project_again(
        &self,
        project_directory: PathBuf,
        the_load_is_of_an_open_project: bool,
    ) {
        let project_repositories = Arc::clone(&self.project_repositories);
        let operations_on_the_loaded_streams = Arc::clone(&self.operations_on_the_loaded_streams);
        let copied = tokio::task::spawn_blocking(move || {
            if operations_on_the_loaded_streams
                .the_project_is_open_once_its_queued_actions_run(&project_directory)
                != the_load_is_of_an_open_project
            {
                return;
            }
            let Ok(project_repository) =
                the_project_repository_open_at(&project_repositories, &project_directory)
            else {
                return;
            };
            let author = ProjectTransactionAuthor::the_runtime();
            let imports_as_copied: Vec<ProjectImport> = {
                let project_repository_held = project_repository.lock();
                project_repository_held
                    .project_file()
                    .dependencies
                    .iter()
                    .filter(|import| {
                        project_repository_held
                            .files_edited_in_the_import(import)
                            .is_ok_and(|edited_files| edited_files.is_empty())
                    })
                    .cloned()
                    .collect()
            };
            let module_archives = the_module_archives_the_project_takes_at_this_runtime(
                &project_directory,
                &imports_as_copied,
                &the_newest_module_archives_up_to_this_runtime(),
            );
            let mut project_repository_held = project_repository.lock();
            let mut sources_imported_now = Vec::new();
            if !module_archives.is_empty() {
                match project_repository_held.import_module_archives(
                    &author,
                    None,
                    &module_archives,
                ) {
                    Ok(outcome) => {
                        project_repositories.announce_the_transaction_if_applied_now(
                            &project_repository_held,
                            &outcome,
                        );
                        sources_imported_now.extend(module_archives.iter().map(|module_archive| {
                            match module_archive {
                                ModuleArchiveImport::Added { source }
                                | ModuleArchiveImport::Moved { source, .. } => source.clone(),
                            }
                        }));
                    }
                    Err(not_imported) => tracing::warn!(
                        project_directory = %project_directory.display(),
                        %not_imported,
                        "the project's modules were not brought to this runtime as imports"
                    ),
                }
            }
            for import in project_repository_held.project_file().dependencies.clone() {
                if sources_imported_now.contains(&import.source) {
                    continue;
                }
                match project_repository_held.update_dependency(
                    &author,
                    None,
                    import.project,
                    None,
                    false,
                ) {
                    Ok(outcome) => project_repositories.announce_the_transaction_if_applied_now(
                        &project_repository_held,
                        &outcome,
                    ),
                    Err(not_copied) => tracing::warn!(
                        project_directory = %project_directory.display(),
                        import_folder = %import.folder,
                        %not_copied,
                        "an import was not copied again for the project's load from scratch"
                    ),
                }
            }
        })
        .await;
        if let Err(not_finished) = copied {
            tracing::warn!(
                %not_finished,
                "the imports were not copied again for a project's load from scratch"
            );
        }
    }

    pub(crate) async fn list_dependencies(
        &self,
        ListDependenciesRequest {
            project_directory,
            check_for_newer,
        }: ListDependenciesRequest,
    ) -> Result<ListDependenciesToolResult, ControlOperationRefusal> {
        let project_repositories = Arc::clone(&self.project_repositories);
        let answered = tokio::task::spawn_blocking(move || {
            let project_repository =
                the_project_repository_open_at(&project_repositories, &project_directory)?;
            let listing = project_repository
                .lock()
                .import_listing(check_for_newer.unwrap_or(false));
            Ok::<_, ControlOperationRefusal>(ListDependenciesToolResult {
                dependencies: listing
                    .into_iter()
                    .map(|listed| {
                        let mut check_refused_because = Vec::new();
                        let edited_files = listed.edited_files.unwrap_or_else(|why| {
                            check_refused_because.push(why);
                            Vec::new()
                        });
                        let version_on_the_source = match listed.version_on_the_source {
                            None => None,
                            Some(Ok(version)) => Some(version),
                            Some(Err(why)) => {
                                check_refused_because.push(why);
                                None
                            }
                        };
                        ListedProjectDependencyOnTheWire {
                            newer_version_exists: version_on_the_source
                                .as_ref()
                                .map(|version| *version != listed.import.version),
                            version_on_the_source,
                            edited_files,
                            check_refused_because: (!check_refused_because.is_empty())
                                .then(|| check_refused_because.join("; ")),
                            dependency: the_dependency_on_the_wire(&listed.import),
                        }
                    })
                    .collect(),
            })
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "list_dependencies failed: the call",
        ))?
        .map_err(|refusal| refusal.with_its_words_after("list_dependencies failed"))?;
        Ok(answered)
    }

    pub(crate) async fn remove_dependency(
        &self,
        RemoveDependencyRequest {
            project_directory,
            project,
            author,
            idempotency_key,
        }: RemoveDependencyRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<DependencyTransactionToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        let project = the_import_named(&project)
            .map_err(|refusal| format!("remove_dependency failed: {refusal}"))?;
        let project_repositories = Arc::clone(&self.project_repositories);
        let answered = tokio::task::spawn_blocking(move || {
            let project_repository =
                the_project_repository_open_at(&project_repositories, &project_directory)?;
            let mut project_repository_held = project_repository.lock();
            let idempotency_key = the_idempotency_key_a_caller_sent(idempotency_key)?;
            let outcome = project_repository_held.remove_dependency(
                &author,
                idempotency_key.as_ref(),
                project,
            )?;
            project_repositories
                .announce_the_transaction_if_applied_now(&project_repository_held, &outcome);
            let venv_to_make_current =
                VenvToMakeCurrent::once_applied_now(&project_repository_held, &outcome);
            let applied = outcome.into_applied_transaction();
            let removed = the_import_the_transaction_removed(&applied)?;
            Ok::<_, ControlOperationRefusal>((
                DependencyTransactionToolResult {
                    dependency: the_dependency_on_the_wire(&removed),
                    transaction: applied.transaction.transaction.to_string(),
                    commit: applied.commit,
                },
                venv_to_make_current,
            ))
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "remove_dependency failed: the call",
        ))?
        .map_err(|refusal| refusal.with_its_words_after("remove_dependency failed"))?;
        let (answered, venv_to_make_current) = answered;
        self.make_the_venv_current_and_announce_it(venv_to_make_current);
        Ok(answered)
    }

    pub(crate) async fn use_dependency_comp(
        &self,
        UseDependencyCompRequest {
            comp: stream,
            project,
            dependency_comp: dependency_stream,
            name,
            author,
            idempotency_key,
        }: UseDependencyCompRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::GraphTransactionToolResult,
        ControlOperationRefusal,
    > {
        let operation = StreamGraphAction::UseDependencyComp {
            comp: stream,
            level: Vec::new(),
            project,
            dependency_comp: dependency_stream,
            name,
            label: None,
        };
        self.apply_a_graph_transaction(
            "use_dependency_comp",
            vec![operation],
            Some(GraphEditMode::Commit),
            author,
            idempotency_key,
            request_origin,
        )
        .await
    }
}

/// The project whose venv an import transaction applied now leaves behind what its
/// `pyproject.toml` declares.
struct VenvToMakeCurrent {
    project_directory: PathBuf,
    project: Uuid,
}

impl VenvToMakeCurrent {
    /// The venv of the project `project_repository_held` holds, when `outcome` applied now and
    /// the project declares its Python in a `pyproject.toml`.
    fn once_applied_now(
        project_repository_held: &ProjectRepository,
        outcome: &ProjectActionApplyOutcome,
    ) -> Option<Self> {
        let project_directory = project_repository_held.project_directory().to_path_buf();
        (outcome.was_applied_now() && project_directory.join(PYPROJECT_FILE_NAME).is_file()).then(
            || Self {
                project_directory,
                project: project_repository_held.project_file().project,
            },
        )
    }
}

impl ControlOperationDispatcher {
    /// Queue the making current of `venv_to_make_current`'s venv, off the answer, and announce
    /// it on its project's change feed once the action is done, so a client lists the node types
    /// the import's installed distributions declare.
    fn make_the_venv_current_and_announce_it(
        &self,
        venv_to_make_current: Option<VenvToMakeCurrent>,
    ) {
        let Some(VenvToMakeCurrent {
            project_directory,
            project,
        }) = venv_to_make_current
        else {
            return;
        };
        let mut project_action_changes = self
            .operations_on_the_loaded_streams
            .listen_for_each_project_action_change();
        let queued = match self
            .operations_on_the_loaded_streams
            .make_the_projects_venv_current(&project_directory)
        {
            Ok(queued) => queued,
            Err(not_queued) => {
                tracing::warn!(
                    project_directory = %project_directory.display(),
                    %not_queued,
                    "the venv was not made current after the project's imports changed"
                );
                return;
            }
        };
        let operations_on_the_loaded_streams = Arc::clone(&self.operations_on_the_loaded_streams);
        let project_repositories = Arc::clone(&self.project_repositories);
        tokio::spawn(async move {
            loop {
                match project_action_changes.recv().await {
                    Ok(changed_action_id) if changed_action_id != queued.action_id => continue,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
                let Ok(action) =
                    operations_on_the_loaded_streams.describe_project_action(&queued.action_id)
                else {
                    return;
                };
                match action.state {
                    ProjectLifecycleActionState::Done => {
                        project_repositories.announce_the_venv_made_current(project);
                        return;
                    }
                    ProjectLifecycleActionState::Failed | ProjectLifecycleActionState::Canceled => {
                        tracing::warn!(
                            project_directory = %project_directory.display(),
                            failed_because = action.failed_because.as_deref().unwrap_or(""),
                            "the venv was not made current after the project's imports changed"
                        );
                        return;
                    }
                    ProjectLifecycleActionState::Queued
                    | ProjectLifecycleActionState::InProgress => {}
                }
            }
        });
    }
}

fn the_import_named(project: &str) -> Result<Uuid, String> {
    Uuid::parse_str(project).map_err(|_| {
        format!("`{project}` is no project's UUID; `tatolab-project.json` lists each import's")
    })
}

fn the_project_repository_open_at(
    project_repositories: &ProjectRepositoriesOpenInThisRuntime,
    project_directory: &std::path::Path,
) -> Result<ProjectRepositoryOneWriterAtATime, ControlOperationRefusal> {
    if !project_directory.is_absolute() {
        return Err(ControlOperationRefusal::failed(format!(
            "`project_directory` must be an absolute path; got `{}`",
            project_directory.display()
        )));
    }
    Ok(project_repositories.the_project_repository_at(project_directory)?)
}

fn the_import_the_transaction_placed(
    applied: &AppliedProjectTransaction,
) -> Result<ProjectImport, String> {
    applied
        .transaction
        .operations
        .iter()
        .find_map(|operation| match operation {
            ProjectOperation::Import(ProjectImportOperation::PlaceImport { import, .. }) => {
                Some(import.clone())
            }
            _ => None,
        })
        .ok_or_else(|| "the transaction recorded no import".to_owned())
}

fn the_import_the_transaction_removed(
    applied: &AppliedProjectTransaction,
) -> Result<ProjectImport, String> {
    applied
        .transaction
        .operations
        .iter()
        .find_map(|operation| match operation {
            ProjectOperation::Import(ProjectImportOperation::RemoveImport { import }) => {
                Some(import.clone())
            }
            _ => None,
        })
        .ok_or_else(|| "the transaction recorded no import it removed".to_owned())
}

fn the_dependency_on_the_wire(import: &ProjectImport) -> ProjectDependencyOnTheWire {
    ProjectDependencyOnTheWire {
        project: import.project.to_string(),
        folder: import.folder.clone(),
        source: import.source.clone(),
        version: import.version.clone(),
    }
}
