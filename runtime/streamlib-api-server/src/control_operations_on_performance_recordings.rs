// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations that record what an open project's nodes did and when, and those on the
//! recordings saved.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as STANDARD_BASE64;
use streamlib::sdk::runtime::{
    BlockOfARecordingAskedFor, GraphicsWorkToCount, PicturesOfARecording,
    SavedPerformanceRecordings, StretchAskedFor, StretchOfARecording, WhichBlockFound,
};
use streamlib_control_contract::{
    AddRecordingMarkerRequest, ChangeRecordingLimitsRequest, ChangeRecordingRequest,
    CompareRecordingsRequest, DeleteRecordingRequest, ExportRecordingRequest,
    FindRecordedBlockRequest, ImportRecordingRequest, ListLatePicturesRequest,
    ListRecordedLogLinesRequest, ListRecordedRunsRequest, ListRecordingsRequest,
    QueryRecordingRequest, ReadRecordedBlockRequest, ReadRecordingPicturesRequest,
    ReadRecordingStretchRequest, StartRecordingRequest, StopRecordingRequest,
    SubscribeRecordingChangesRequest, SubscribeRecordingChangesResult, TotalRecordedBlocksRequest,
    TotalRecordedMeshesRequest, TotalRecordedRunsByNodeRequest, TotalRecordedShaderNumbersRequest,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AddRecordingMarkerToolResult, ChangeRecordingLimitsToolResult, ChangeRecordingToolResult,
    CompareRecordingsToolResult, DeleteRecordingToolResult, ExportRecordingToolResult,
    FindRecordedBlockToolResult, ImportRecordingToolResult, ListLatePicturesToolResult,
    ListRecordedLogLinesToolResult, ListRecordedRunsToolResult, ListRecordingsToolResult,
    QueryRecordingToolResult, ReadRecordedBlockToolResult, ReadRecordingPicturesToolResult,
    ReadRecordingStretchToolResult, RecordingLimits, StartRecordingToolResult,
    StopRecordingToolResult, TotalRecordedBlocksToolResult, TotalRecordedMeshesToolResult,
    TotalRecordedRunsByNodeToolResult, TotalRecordedShaderNumbersToolResult,
};

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change, the_subscriptions_of_the_connection_a_subscription_arrived_on,
};

impl ControlOperationDispatcher {
    pub(crate) async fn start_recording(
        &self,
        StartRecordingRequest {
            project_id,
            seconds,
            count_graphics_work,
            count_each_mesh,
            count_shader_numbers,
        }: StartRecordingRequest,
    ) -> Result<StartRecordingToolResult, ControlOperationRefusal> {
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.start_recording(
                &project_id,
                seconds,
                GraphicsWorkToCount::asked_for(
                    count_graphics_work,
                    count_each_mesh,
                    count_shader_numbers,
                ),
            )
        })
        .await
    }

    pub(crate) async fn add_recording_marker(
        &self,
        AddRecordingMarkerRequest {
            recording_id,
            name,
            author,
        }: AddRecordingMarkerRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<AddRecordingMarkerToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            operations_on_the_loaded_projects.add_a_marker_to_the_recording(
                &recording_id,
                &name,
                &author,
            )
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

    pub(crate) async fn import_recording(
        &self,
        ImportRecordingRequest { from, name }: ImportRecordingRequest,
    ) -> Result<ImportRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| saved.import(&from, name.as_deref()))
            .await
    }

    pub(crate) async fn delete_recording(
        &self,
        DeleteRecordingRequest { recording_id }: DeleteRecordingRequest,
    ) -> Result<DeleteRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| saved.delete(&recording_id))
            .await
    }

    pub(crate) async fn list_recorded_runs(
        &self,
        ListRecordedRunsRequest {
            recording_id,
            node,
            tick,
            at_most,
        }: ListRecordedRunsRequest,
    ) -> Result<ListRecordedRunsToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.runs_recorded(&recording_id, node.as_deref(), tick, at_most)
        })
        .await
    }

    pub(crate) async fn total_recorded_runs_by_node(
        &self,
        TotalRecordedRunsByNodeRequest {
            recording_id,
            at_most,
        }: TotalRecordedRunsByNodeRequest,
    ) -> Result<TotalRecordedRunsByNodeToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.total_runs_of_each_node(&recording_id, at_most)
        })
        .await
    }

    pub(crate) async fn total_recorded_blocks(
        &self,
        TotalRecordedBlocksRequest {
            recording_id,
            from_ns,
            to_ns,
            at_most,
        }: TotalRecordedBlocksRequest,
    ) -> Result<TotalRecordedBlocksToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.totals_of_blocks(&recording_id, from_ns, to_ns, at_most)
        })
        .await
    }

    pub(crate) async fn total_recorded_meshes(
        &self,
        TotalRecordedMeshesRequest {
            recording_id,
            node,
            pass,
            at_most,
        }: TotalRecordedMeshesRequest,
    ) -> Result<TotalRecordedMeshesToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.totals_of_meshes(&recording_id, node.as_deref(), pass.as_deref(), at_most)
        })
        .await
    }

    pub(crate) async fn total_recorded_shader_numbers(
        &self,
        TotalRecordedShaderNumbersRequest {
            recording_id,
            node,
            pass,
            at_most,
        }: TotalRecordedShaderNumbersRequest,
    ) -> Result<TotalRecordedShaderNumbersToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.totals_of_shader_numbers(&recording_id, node.as_deref(), pass.as_deref(), at_most)
        })
        .await
    }

    pub(crate) async fn compare_recordings(
        &self,
        CompareRecordingsRequest {
            recording_id_a,
            recording_id_b,
            at_most,
        }: CompareRecordingsRequest,
    ) -> Result<CompareRecordingsToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.comparison_of(&recording_id_a, &recording_id_b, at_most)
        })
        .await
    }

    pub(crate) async fn find_recorded_block(
        &self,
        FindRecordedBlockRequest {
            recording_id,
            words,
            number,
            from_ns,
        }: FindRecordedBlockRequest,
    ) -> Result<FindRecordedBlockToolResult, ControlOperationRefusal> {
        let which = match number {
            Some(number) => WhichBlockFound::OfTheNumber(number),
            None => WhichBlockFound::FromTheMoment(from_ns.unwrap_or(0)),
        };
        self.on_the_saved_recordings(move |saved| {
            saved.block_named_in(&recording_id, &words, which)
        })
        .await
    }

    pub(crate) async fn list_recorded_log_lines(
        &self,
        ListRecordedLogLinesRequest {
            recording_id,
            from_ns,
            to_ns,
            at_most,
        }: ListRecordedLogLinesRequest,
    ) -> Result<ListRecordedLogLinesToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.log_lines_recorded(&recording_id, from_ns, to_ns, at_most)
        })
        .await
    }

    pub(crate) async fn query_recording(
        &self,
        QueryRecordingRequest {
            recording_id,
            sql,
            at_most,
        }: QueryRecordingRequest,
    ) -> Result<QueryRecordingToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| saved.query(&recording_id, &sql, at_most))
            .await
    }

    pub(crate) async fn read_recording_stretch(
        &self,
        ReadRecordingStretchRequest {
            recording_id,
            from_ns,
            to_ns,
            tick,
            pixels,
        }: ReadRecordingStretchRequest,
    ) -> Result<ReadRecordingStretchToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            let StretchOfARecording {
                recording_lasted_ns,
                from_ns,
                to_ns,
                rows,
                names,
                block_count,
                blocks,
                line_count,
                lines,
            } = saved.stretch_of(
                &recording_id,
                StretchAskedFor {
                    from_ns,
                    to_ns,
                    tick,
                    pixels,
                },
            )?;
            Ok(ReadRecordingStretchToolResult {
                recording_lasted_ns,
                from_ns,
                to_ns,
                rows,
                names,
                block_count,
                blocks_base64: STANDARD_BASE64.encode(blocks),
                line_count,
                lines_base64: STANDARD_BASE64.encode(lines),
            })
        })
        .await
    }

    pub(crate) async fn read_recorded_block(
        &self,
        ReadRecordedBlockRequest {
            recording_id,
            row,
            depth,
            from_ns,
            to_ns,
        }: ReadRecordedBlockRequest,
    ) -> Result<ReadRecordedBlockToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            let read = saved.block_of(
                &recording_id,
                BlockOfARecordingAskedFor {
                    row,
                    depth,
                    began_after_ns: from_ns..=to_ns,
                },
            )?;
            Ok(ReadRecordedBlockToolResult {
                name: read.name,
                began_after_ns: read.began_after_ns,
                lasted_ns: read.lasted_ns,
                tick: read.tick,
                tick_counts: read.tick_counts,
                beat_epoch: read.beat_epoch,
                began_after_its_tick_ns: read.began_after_its_tick_ns,
                processor_time_ns: read.processor_time_ns,
                core_it_began_on: read.core_it_began_on,
                core_it_ended_on: read.core_it_ended_on,
                graphics_work: read.graphics_work,
                median_lasted_ns: read.median_lasted_ns,
                of_its_name_count: read.of_its_name_count,
                of_its_name_base64: STANDARD_BASE64.encode(read.of_its_name),
                running_at_the_same_time: read.running_at_the_same_time,
                read_messages_of: read.read_messages_of,
                sent_messages_to: read.sent_messages_to,
            })
        })
        .await
    }

    pub(crate) async fn read_recording_pictures(
        &self,
        ReadRecordingPicturesRequest { recording_id, row }: ReadRecordingPicturesRequest,
    ) -> Result<ReadRecordingPicturesToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            let PicturesOfARecording {
                row,
                picture_count,
                pictures,
                tick_count,
                ticks,
            } = saved.pictures_of(&recording_id, row)?;
            Ok(ReadRecordingPicturesToolResult {
                row,
                picture_count,
                pictures_base64: STANDARD_BASE64.encode(pictures),
                tick_count,
                ticks_base64: STANDARD_BASE64.encode(ticks),
            })
        })
        .await
    }

    pub(crate) async fn list_late_pictures(
        &self,
        ListLatePicturesRequest {
            recording_id,
            row,
            late_after_ns,
            at_most,
        }: ListLatePicturesRequest,
    ) -> Result<ListLatePicturesToolResult, ControlOperationRefusal> {
        self.on_the_saved_recordings(move |saved| {
            saved.late_pictures_of(&recording_id, row, late_after_ns, at_most)
        })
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
