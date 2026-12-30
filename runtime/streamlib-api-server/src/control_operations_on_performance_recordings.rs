// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations that record what an open project's nodes did and when, and those on the
//! recordings saved.

use streamlib::sdk::runtime::SavedPerformanceRecordings;
use streamlib_control_contract::{
    ChangeRecordingLimitsRequest, ChangeRecordingRequest, DeleteRecordingRequest,
    ExportRecordingRequest, ListRecordingsRequest, StartRecordingRequest, StopRecordingRequest,
    SubscribeRecordingChangesRequest, SubscribeRecordingChangesResult,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ChangeRecordingLimitsToolResult, ChangeRecordingToolResult, DeleteRecordingToolResult,
    ExportRecordingToolResult, ListRecordingsToolResult, RecordingLimits, StartRecordingToolResult,
    StopRecordingToolResult,
};

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_subscriptions_of_the_connection_a_subscription_arrived_on,
};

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

    pub(crate) async fn list_recordings(
        &self,
        ListRecordingsRequest {}: ListRecordingsRequest,
    ) -> Result<ListRecordingsToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(|saved| saved.list()).await
    }

    pub(crate) async fn change_recording(
        &self,
        ChangeRecordingRequest {
            recording_id,
            name,
            is_kept,
        }: ChangeRecordingRequest,
    ) -> Result<ChangeRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.change(&recording_id, name.as_deref(), is_kept)
        })
        .await
    }

    pub(crate) async fn export_recording(
        &self,
        ExportRecordingRequest { recording_id, to }: ExportRecordingRequest,
    ) -> Result<ExportRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| saved.export(&recording_id, &to))
            .await
    }

    pub(crate) async fn delete_recording(
        &self,
        DeleteRecordingRequest { recording_id }: DeleteRecordingRequest,
    ) -> Result<DeleteRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| saved.delete(&recording_id))
            .await
    }

    pub(crate) async fn change_recording_limits(
        &self,
        ChangeRecordingLimitsRequest {
            most_bytes_in_all,
            longest_seconds,
            least_free_bytes,
        }: ChangeRecordingLimitsRequest,
    ) -> Result<ChangeRecordingLimitsToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.change_the_limits(|before| RecordingLimits {
                most_bytes_in_all: most_bytes_in_all.unwrap_or(before.most_bytes_in_all),
                longest_seconds: longest_seconds.unwrap_or(before.longest_seconds),
                least_free_bytes: least_free_bytes.unwrap_or(before.least_free_bytes),
            })
        })
        .await
    }

    pub(crate) fn subscribe_to_recording_changes(
        &self,
        SubscribeRecordingChangesRequest {}: SubscribeRecordingChangesRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeRecordingChangesResult, ControlOperationRefusal> {
        the_subscriptions_of_the_connection_a_subscription_arrived_on(
            "subscribe_recording_changes",
            request_origin,
        )?
        .subscribe_to_recordings();
        Ok(SubscribeRecordingChangesResult {})
    }

    async fn on_the_saved_recordings<Outcome: Send + 'static>(
        &self,
        operation: impl FnOnce(&SavedPerformanceRecordings) -> streamlib::sdk::error::Result<Outcome>
        + Send
        + 'static,
    ) -> Result<Outcome, ControlOperationRefusal> {
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operation(
                operations_on_the_loaded_projects
                    .saved_performance_recordings()?
                    .as_ref(),
            )
        })
        .await
    }
}
