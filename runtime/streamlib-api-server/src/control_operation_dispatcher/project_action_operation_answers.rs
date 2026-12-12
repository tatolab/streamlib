// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_control_contract::OneProjectActionRequest;
use streamlib_runtime_client_contract::local_api_wire_contract::CancelProjectActionToolResult;

use crate::mcp::{describe_project_action_tool_result_of, project_action_state_on_the_wire};

use super::{ControlOperationAnswer, ControlOperationDispatcher, ControlOperationRefusal};

impl ControlOperationDispatcher {
    pub(super) async fn answer_describe_project_action(
        &self,
        describe_project_action_request: OneProjectActionRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneProjectActionRequest { action } = describe_project_action_request;
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.describe_project_action(&action)
        })
        .await
        .map(|project_action| {
            ControlOperationAnswer::DescribeProjectAction(describe_project_action_tool_result_of(
                project_action,
            ))
        })
    }

    pub(super) async fn answer_cancel_project_action(
        &self,
        cancel_project_action_request: OneProjectActionRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneProjectActionRequest { action } = cancel_project_action_request;
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.cancel_project_action(&action)
        })
        .await
        .map(|project_action| {
            ControlOperationAnswer::CancelProjectAction(CancelProjectActionToolResult {
                action: project_action.action_id,
                state: project_action_state_on_the_wire(project_action.state),
            })
        })
    }
}
