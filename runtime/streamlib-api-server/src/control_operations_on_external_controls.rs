// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on what a person moves or presses outside a project.

use std::sync::Arc;
use std::time::Duration;

use streamlib_control_contract::{
    DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR, LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR,
    LearnExternalControlRequest, ListExternalControlsRequest, SetOscListeningRequest,
};
use streamlib_external_control_devices::the_midi_devices_connected;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LearnExternalControlToolResult, ListExternalControlsToolResult, SetOscListeningToolResult,
};

use crate::control_operation_dispatcher::{ControlOperationDispatcher, ControlOperationRefusal};
use crate::external_controls_of_this_runtime::OscListeningAsked;

impl ControlOperationDispatcher {
    pub(crate) async fn list_external_controls(
        &self,
        ListExternalControlsRequest {}: ListExternalControlsRequest,
    ) -> Result<ListExternalControlsToolResult, ControlOperationRefusal> {
        let connected = tokio::task::spawn_blocking(the_midi_devices_connected)
            .await
            .map_err(ControlOperationRefusal::the_task_did_not_finish(
                "listing the MIDI devices",
            ))?;
        let (midi_devices, midi_unavailable_because) = match connected {
            Ok(midi_devices) => (midi_devices, None),
            Err(unavailable) => (Vec::new(), Some(unavailable.to_string())),
        };
        Ok(ListExternalControlsToolResult {
            midi_devices,
            midi_unavailable_because,
            osc: self.external_controls.osc_listening().await,
        })
    }

    pub(crate) async fn learn_external_control(
        &self,
        LearnExternalControlRequest { seconds }: LearnExternalControlRequest,
    ) -> Result<LearnExternalControlToolResult, ControlOperationRefusal> {
        let seconds = seconds.unwrap_or(DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR);
        if !(1..=LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR).contains(&seconds) {
            return Err(ControlOperationRefusal::failed(format!(
                "`seconds` is {seconds}, and a control is waited for from 1 to \
                 {LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR} seconds"
            )));
        }
        self.external_controls
            .learn_a_control(Duration::from_secs(seconds.into()))
            .await
            .map_err(|no_control_can_be_heard| {
                ControlOperationRefusal::failed(no_control_can_be_heard.to_string())
            })
    }

    pub(crate) async fn set_osc_listening(
        &self,
        SetOscListeningRequest {
            listening,
            port,
            from_other_machines,
        }: SetOscListeningRequest,
    ) -> Result<SetOscListeningToolResult, ControlOperationRefusal> {
        let external_controls = Arc::clone(&self.external_controls);
        // On a task of its own, so a caller that hangs up midway leaves no port half changed.
        tokio::spawn(async move {
            external_controls
                .set_osc_listening(OscListeningAsked {
                    listening,
                    port,
                    from_other_machines,
                })
                .await
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "the change of OSC listening",
        ))?
        .map(|osc| SetOscListeningToolResult { osc })
        .map_err(|not_listened_for| ControlOperationRefusal::failed(not_listened_for.to_string()))
    }
}
