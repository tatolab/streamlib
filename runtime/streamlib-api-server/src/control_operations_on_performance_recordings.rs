// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The two operations that record what an open project's nodes did and when.

use streamlib_control_contract::{StartRecordingRequest, StopRecordingRequest};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};

use crate::control_operation_dispatcher::{ControlOperationDispatcher, ControlOperationRefusal};

impl ControlOperationDispatcher {
    pub(crate) async fn start_recording(
        &self,
        StartRecordingRequest {
            project_id,
            seconds,
        }: StartRecordingRequest,
    ) -> Result<StartRecordingToolResult, ControlOperationRefusal> {
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.start_recording(&project_id, seconds)
        })
        .await
    }

    pub(crate) async fn stop_recording(
        &self,
        StopRecordingRequest { recording_id }: StopRecordingRequest,
    ) -> Result<StopRecordingToolResult, ControlOperationRefusal> {
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.stop_recording(&recording_id)
        })
        .await
    }
}
