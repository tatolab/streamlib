// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The OpenColorIO config a project takes its colour from: named, as one transaction on its
//! history, and listed, as the project's own interpreter reads it.

use std::path::PathBuf;

use streamlib::sdk::runtime::list_a_projects_colour_config;
use streamlib_control_contract::{
    ControlOperation, ListColourConfig, OneProjectByItsDirectoryRequest, SetProjectColourConfig,
    SetProjectColourConfigRequest,
};
use streamlib_project_repository::ProjectSettingsAction;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ListColourConfigToolResult, ProjectSettingsTransactionToolResult,
};

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change,
};

/// The start of the name of each of OCIO's built-in configs.
const BUILT_IN_COLOUR_CONFIG_SCHEME: &str = "ocio://";

impl ControlOperationDispatcher {
    pub(crate) async fn set_project_colour_config(
        &self,
        SetProjectColourConfigRequest {
            project_directory,
            config,
            author,
            idempotency_key,
        }: SetProjectColourConfigRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ProjectSettingsTransactionToolResult, ControlOperationRefusal> {
        let method_name = SetProjectColourConfig::METHOD_NAME;
        let config = config
            .map(|config| config.trim().to_owned())
            .filter(|config| !config.is_empty());
        if let Some(config) = &config
            && !config.starts_with(BUILT_IN_COLOUR_CONFIG_SCHEME)
        {
            let project_directory = self
                .the_projects_directory(method_name, project_directory.clone())
                .await?;
            if !project_directory.join(config).is_file() {
                return Err(ControlOperationRefusal::failed(format!(
                    "{method_name} failed: there is no OpenColorIO config at `{config}` in the \
                     project `{}`",
                    project_directory.display()
                )));
            }
        }
        self.one_project_settings_change_as_a_transaction(
            method_name,
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            ProjectSettingsAction::SetProjectColourConfig { config },
        )
        .await
    }

    pub(crate) async fn list_colour_config(
        &self,
        OneProjectByItsDirectoryRequest { project_directory }: OneProjectByItsDirectoryRequest,
    ) -> Result<ListColourConfigToolResult, ControlOperationRefusal> {
        let method_name = ListColourConfig::METHOD_NAME;
        let project_directory = self
            .the_projects_directory(method_name, project_directory)
            .await?;
        let (config, listing) =
            tokio::task::spawn_blocking(move || list_a_projects_colour_config(&project_directory))
                .await
                .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
                    "{method_name} failed: the listing"
                )))?
                .map_err(|refusal| {
                    ControlOperationRefusal::failed(format!("{method_name} failed: {refusal}"))
                })?;
        let mut listing = listing;
        if let Some(fields) = listing.as_object_mut() {
            fields.insert("config".to_owned(), serde_json::Value::String(config));
        }
        serde_json::from_value(listing).map_err(|not_a_listing| {
            ControlOperationRefusal::failed(format!(
                "{method_name} failed: the project's interpreter listed a config this runtime \
                 does not read ({not_a_listing}); its `tatolab-stream` may differ from the \
                 runtime's"
            ))
        })
    }

    /// The directory of the project at `project_directory`, as its repository holds it.
    async fn the_projects_directory(
        &self,
        method_name: &'static str,
        project_directory: PathBuf,
    ) -> Result<PathBuf, ControlOperationRefusal> {
        self.a_project_repository_call_off_the_async_runtime(
            method_name,
            project_directory,
            |project_repository| Ok(project_repository.project_directory().to_path_buf()),
        )
        .await
    }
}
