// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib::sdk::runtime::{
    OperationsOnTheProjectsLoadedInThisRuntime, ProjectActionQueued, ProjectLoadedFromScratch,
    ProjectOpenOrReloadRequest,
};
use streamlib_control_contract::{OneProjectByItsDirectoryRequest, OpenOrReloadProjectRequest};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ProjectActionQueuedToolResult, RemoveProjectToolResult,
};

use super::{ControlOperationAnswer, ControlOperationDispatcher, ControlOperationRefusal};

impl ControlOperationDispatcher {
    pub(super) async fn answer_open_project(
        &self,
        open_project_request: OpenOrReloadProjectRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        self.answer_an_open_or_a_reload_of_a_project(
            open_project_request,
            false,
            |operations_on_the_loaded_projects, request| {
                operations_on_the_loaded_projects.open_project(request)
            },
        )
        .await
    }

    pub(super) async fn answer_reload_project(
        &self,
        reload_project_request: OpenOrReloadProjectRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        self.answer_an_open_or_a_reload_of_a_project(
            reload_project_request,
            true,
            |operations_on_the_loaded_projects, request| {
                operations_on_the_loaded_projects.reload_project(request)
            },
        )
        .await
    }

    /// Queue the open or the reload `queue_it` makes of the project `request` names, from
    /// scratch when `request` says so, each import the project records copied again before
    /// that load is queued unless the project is not open as `the_load_is_of_an_open_project`
    /// says, which `queue_it` refuses, and answer the action it queued. Refused for
    /// `remove_unrecorded_import_folders` without `from_scratch`.
    async fn answer_an_open_or_a_reload_of_a_project(
        &self,
        request: OpenOrReloadProjectRequest,
        the_load_is_of_an_open_project: bool,
        queue_it: impl FnOnce(
            &dyn OperationsOnTheProjectsLoadedInThisRuntime,
            ProjectOpenOrReloadRequest,
        ) -> streamlib::sdk::error::Result<ProjectActionQueued>
        + Send
        + 'static,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OpenOrReloadProjectRequest {
            project_directory,
            from_scratch,
            remove_unrecorded_import_folders,
        } = request;
        if remove_unrecorded_import_folders == Some(true) && from_scratch != Some(true) {
            return Err(ControlOperationRefusal::failed(
                "`remove_unrecorded_import_folders` removes folders only as part of a \
                 from-scratch load; send `from_scratch` with it",
            ));
        }
        let from_scratch = from_scratch
            .unwrap_or(false)
            .then_some(ProjectLoadedFromScratch {
                removes_unrecorded_import_folders: remove_unrecorded_import_folders
                    .unwrap_or(false),
            });
        if from_scratch.is_some() && project_directory.is_absolute() {
            self.copy_each_recorded_import_of_the_project_again(
                project_directory.clone(),
                the_load_is_of_an_open_project,
            )
            .await;
        }
        self.a_project_action_queued_by(
            project_directory,
            move |operations_on_the_loaded_projects, project_directory| {
                queue_it(
                    operations_on_the_loaded_projects,
                    ProjectOpenOrReloadRequest {
                        project_directory,
                        from_scratch,
                    },
                )
            },
        )
        .await
        .map(|queued| {
            ControlOperationAnswer::ProjectProjectActionQueued(ProjectActionQueuedToolResult {
                action: queued.action_id,
                project_directory: queued.project_directory,
            })
        })
    }

    pub(super) async fn answer_close_project(
        &self,
        close_project_request: OneProjectByItsDirectoryRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneProjectByItsDirectoryRequest { project_directory } = close_project_request;
        self.a_project_action_queued_by(
            project_directory,
            |operations_on_the_loaded_projects, project_directory| {
                operations_on_the_loaded_projects.close_project(&project_directory)
            },
        )
        .await
        .map(|queued| {
            ControlOperationAnswer::ProjectProjectActionQueued(ProjectActionQueuedToolResult {
                action: queued.action_id,
                project_directory: queued.project_directory,
            })
        })
    }

    pub(super) async fn answer_remove_project(
        &self,
        remove_project_request: OneProjectByItsDirectoryRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneProjectByItsDirectoryRequest { project_directory } = remove_project_request;
        let queued = self
            .a_project_action_queued_by(
                project_directory,
                |operations_on_the_loaded_projects, project_directory| {
                    operations_on_the_loaded_projects.remove_project(&project_directory)
                },
            )
            .await?;
        let external_controls = &self.external_controls;
        if let Some(project) = external_controls
            .the_project_of_remote_events_at(&queued.project_directory)
            .await
            && let Err(not_kept) = external_controls.turn_remote_events_off(project).await
        {
            tracing::warn!(
                "a project removed takes events again once the runtime restarts: {not_kept}"
            );
        }
        Ok(ControlOperationAnswer::RemoveProject(
            RemoveProjectToolResult {
                action: queued.action_id,
                project_directory: queued.project_directory,
            },
        ))
    }
}
