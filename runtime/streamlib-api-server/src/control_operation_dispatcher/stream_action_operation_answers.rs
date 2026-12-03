// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_control_contract::OneStreamActionRequest;
use streamlib_runtime_client_contract::local_api_wire_contract::CancelStreamActionToolResult;

use crate::mcp::{describe_stream_action_tool_result_of, stream_action_state_on_the_wire};

use super::{ControlOperationAnswer, ControlOperationDispatcher, ControlOperationRefusal};

impl ControlOperationDispatcher {
    pub(super) async fn answer_describe_stream_action(
        &self,
        describe_stream_action_request: OneStreamActionRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneStreamActionRequest { action } = describe_stream_action_request;
        self.a_stream_action_off_the_async_runtime(move |operations_on_the_loaded_streams| {
            operations_on_the_loaded_streams.describe_stream_action(&action)
        })
        .await
        .map(|stream_action| {
            ControlOperationAnswer::DescribeStreamAction(describe_stream_action_tool_result_of(
                stream_action,
            ))
        })
    }

    pub(super) async fn answer_cancel_stream_action(
        &self,
        cancel_stream_action_request: OneStreamActionRequest,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        let OneStreamActionRequest { action } = cancel_stream_action_request;
        self.a_stream_action_off_the_async_runtime(move |operations_on_the_loaded_streams| {
            operations_on_the_loaded_streams.cancel_stream_action(&action)
        })
        .await
        .map(|stream_action| {
            ControlOperationAnswer::CancelStreamAction(CancelStreamActionToolResult {
                action: stream_action.action_id,
                state: stream_action_state_on_the_wire(stream_action.state),
            })
        })
    }
}
