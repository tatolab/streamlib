// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The OpenColorIO config a project takes its colour from: named, as one transaction on its
//! history, and listed, as the project's own interpreter reads it.

use streamlib::sdk::runtime::list_a_projects_colour_config;
use streamlib_control_contract::{
    ControlOperation, ListColourSpaces, OneProjectByItsDirectoryRequest, SetProjectOcio,
    SetProjectOcioRequest,
};
use streamlib_project_repository::ProjectSettingsAction;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ListColourSpacesToolResult, ProjectSettingsTransactionToolResult,
};

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change,
};

impl ControlOperationDispatcher {
    pub(crate) async fn set_project_ocio(
        &self,
        SetProjectOcioRequest {
            project_directory,
            ocio,
            author,
            idempotency_key,
        }: SetProjectOcioRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ProjectSettingsTransactionToolResult, ControlOperationRefusal> {
        let ocio = ocio
            .map(|ocio| ocio.trim().to_owned())
            .filter(|ocio| !ocio.is_empty());
        self.one_project_settings_change_as_a_transaction(
            SetProjectOcio::METHOD_NAME,
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            ProjectSettingsAction::SetProjectOcio { ocio },
        )
        .await
    }

    pub(crate) async fn list_colour_spaces(
        &self,
        OneProjectByItsDirectoryRequest { project_directory }: OneProjectByItsDirectoryRequest,
    ) -> Result<ListColourSpacesToolResult, ControlOperationRefusal> {
        let method_name = ListColourSpaces::METHOD_NAME;
        let project_directory = self
            .a_project_repository_call_off_the_async_runtime(
                method_name,
                project_directory,
                |project_repository| Ok(project_repository.project_directory().to_path_buf()),
            )
            .await?;
        tokio::task::spawn_blocking(move || list_a_projects_colour_config(&project_directory))
            .await
            .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
                "{method_name} failed: the listing"
            )))?
            .map_err(|refusal| {
                ControlOperationRefusal::failed(format!("{method_name} failed: {refusal}"))
            })
    }
}
