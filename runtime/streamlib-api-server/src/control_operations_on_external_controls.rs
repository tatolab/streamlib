// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on what a person moves or presses outside a project.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use streamlib_control_contract::{
    ControlOperation, DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR,
    LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR, LearnExternalControl, LearnExternalControlRequest,
    ListExternalControls, ListExternalControlsRequest, RemoveExternalControlBinding,
    RemoveExternalControlBindingRequest, ReportExternalControlMoveRequest,
    SetExternalControlBinding, SetExternalControlBindingRequest, SetOscListeningRequest,
    SetRemoteEvents, SetRemoteEventsRequest,
};
use streamlib_external_control_devices::{ExternalControlMove, the_midi_devices_connected};
use streamlib_project_repository::{
    AppliedProjectTransaction, ProjectOperation, ProjectSettingsAction, ProjectSettingsOperation,
    ProjectTransactionAuthor, TatolabProjectFile,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBinding, ExternalControlBindingListed,
    ExternalControlBindingTransactionToolResult, LearnExternalControlToolResult,
    ListExternalControlsToolResult, ReportExternalControlMoveToolResult, SetOscListeningToolResult,
    SetRemoteEventsToolResult,
};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change,
};
use crate::external_controls_of_this_runtime::{OscListeningAsked, RemoteEventsAsked};

impl ControlOperationDispatcher {
    pub(crate) async fn list_external_controls(
        &self,
        ListExternalControlsRequest { project_directory }: ListExternalControlsRequest,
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
        let osc = self.external_controls.osc_listening().await;
        let is_heard = |control: &ExternalControl| match control {
            ExternalControl::Midi { device, .. } => midi_devices.iter().any(|held| {
                held.sends && device.as_ref().is_none_or(|device| *device == held.name)
            }),
            ExternalControl::Osc { .. } => osc.listening && osc.not_listening_because.is_none(),
            ExternalControl::Key { .. } | ExternalControl::Event { .. } => true,
        };
        let (project, saved) = match project_directory {
            None => (None, Vec::new()),
            Some(project_directory) => {
                let (project, saved) = self
                    .the_external_control_bindings_saved_in(project_directory)
                    .await?;
                (Some(project), saved)
            }
        };
        let remote_events = match project {
            None => None,
            Some(project) => Some(self.external_controls.remote_events_of(project).await),
        };
        let bindings = saved
            .into_iter()
            .map(
                |(saved, input_does_not_follow_because)| ExternalControlBindingListed {
                    control_is_heard: is_heard(&saved.control),
                    saved,
                    input_does_not_follow_because,
                },
            )
            .collect();
        Ok(ListExternalControlsToolResult {
            midi_devices,
            midi_unavailable_because,
            osc,
            remote_events,
            bindings,
        })
    }

    /// The project in `project_directory`, with each binding it saves and why its input does not follow.
    async fn the_external_control_bindings_saved_in(
        &self,
        project_directory: PathBuf,
    ) -> Result<(Uuid, Vec<(ExternalControlBinding, Option<String>)>), ControlOperationRefusal>
    {
        let (project, saved) = self
            .a_project_repository_call_off_the_async_runtime(
                ListExternalControls::METHOD_NAME,
                project_directory,
                |project_repository| {
                    let project_file = project_repository.project_file();
                    Ok((
                        project_file.project,
                        project_file.external_control_bindings.clone(),
                    ))
                },
            )
            .await?;
        let mut why_by_binding = self
            .external_controls
            .why_each_input_does_not_follow(project)
            .await;
        let saved = saved
            .into_iter()
            .map(|saved| {
                let why = why_by_binding
                    .remove(&saved.binding)
                    .unwrap_or_else(|| Some("the project is not open".to_owned()));
                (saved, why)
            })
            .collect();
        Ok((project, saved))
    }

    pub(crate) async fn set_external_control_binding(
        &self,
        SetExternalControlBindingRequest {
            project_directory,
            binding,
            control,
            target,
            behavior,
            low,
            high,
            control_low,
            control_high,
            author,
            idempotency_key,
        }: SetExternalControlBindingRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ExternalControlBindingTransactionToolResult, ControlOperationRefusal> {
        let binding = ExternalControlBinding {
            binding: binding.unwrap_or_else(Uuid::new_v4),
            control,
            target,
            behavior,
            low,
            high,
            control_low,
            control_high,
        };
        self.one_change_of_an_external_control_binding(
            SetExternalControlBinding::METHOD_NAME,
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            ProjectSettingsAction::SetExternalControlBinding {
                binding: Box::new(binding),
            },
        )
        .await
    }

    pub(crate) async fn remove_external_control_binding(
        &self,
        RemoveExternalControlBindingRequest {
            project_directory,
            binding,
            author,
            idempotency_key,
        }: RemoveExternalControlBindingRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ExternalControlBindingTransactionToolResult, ControlOperationRefusal> {
        self.one_change_of_an_external_control_binding(
            RemoveExternalControlBinding::METHOD_NAME,
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            ProjectSettingsAction::RemoveExternalControlBinding { binding },
        )
        .await
    }

    async fn one_change_of_an_external_control_binding(
        &self,
        method_name: &'static str,
        project_directory: PathBuf,
        author: ProjectTransactionAuthor,
        idempotency_key: Option<String>,
        action: ProjectSettingsAction,
    ) -> Result<ExternalControlBindingTransactionToolResult, ControlOperationRefusal> {
        let (project, answer) = self
            .one_project_settings_change_answered_by(
                method_name,
                project_directory,
                author,
                idempotency_key,
                action,
                |project_file,
                 AppliedProjectTransaction {
                     transaction,
                     commit,
                     ..
                 }| {
                    let binding =
                        transaction
                            .operations
                            .iter()
                            .find_map(|operation| match operation {
                                ProjectOperation::ProjectSettings(
                                    ProjectSettingsOperation::ChangeExternalControlBinding {
                                        to,
                                        ..
                                    },
                                ) => to.as_deref().cloned(),
                                _ => None,
                            });
                    let answer = ExternalControlBindingTransactionToolResult {
                        binding,
                        transaction: transaction.transaction.to_string(),
                        commit,
                    };
                    (project_file.project, answer)
                },
            )
            .await?;
        self.external_controls.read_the_bindings_of(project);
        Ok(answer)
    }

    pub(crate) async fn learn_external_control(
        &self,
        LearnExternalControlRequest {
            seconds,
            project_directory,
        }: LearnExternalControlRequest,
    ) -> Result<LearnExternalControlToolResult, ControlOperationRefusal> {
        let seconds = seconds.unwrap_or(DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR);
        if !(1..=LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR).contains(&seconds) {
            return Err(ControlOperationRefusal::failed(format!(
                "`seconds` is {seconds}, and a control is waited for from 1 to \
                 {LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR} seconds"
            )));
        }
        let in_project = match project_directory {
            Some(project_directory) => Some(
                self.a_project_repository_call_off_the_async_runtime(
                    LearnExternalControl::METHOD_NAME,
                    project_directory,
                    |project_repository| Ok(project_repository.project_file().project),
                )
                .await?,
            ),
            None => None,
        };
        Ok(self
            .external_controls
            .learn_a_control(in_project, Duration::from_secs(seconds.into()))
            .await)
    }

    pub(crate) fn report_external_control_move(
        &self,
        ReportExternalControlMoveRequest {
            project_id,
            control,
            position,
            source,
        }: ReportExternalControlMoveRequest,
    ) -> Result<ReportExternalControlMoveToolResult, ControlOperationRefusal> {
        let is_a_press_with_no_release = match &control {
            ExternalControl::Key { .. } => false,
            ExternalControl::Event { .. } => true,
            ExternalControl::Midi { .. } | ExternalControl::Osc { .. } => {
                return Err(ControlOperationRefusal::failed(
                    "the runtime hears MIDI controls and OSC messages itself, so only a `key` or an \
                     `event` is reported"
                        .to_owned(),
                ));
            }
        };
        let position = position.unwrap_or(1.0);
        if !(0.0..=1.0).contains(&position) {
            return Err(ControlOperationRefusal::failed(format!(
                "`position` is {position}, and it is from 0 to 1"
            )));
        }
        let project = self
            .operations_on_the_loaded_projects
            .list_open_projects()
            .into_iter()
            .find(|open| open.project_id == project_id)
            .and_then(|open| open.project_location)
            .ok_or_else(|| {
                ControlOperationRefusal::failed(format!("no project `{project_id}` is open"))
            })?
            .project;
        self.external_controls.take_a_move(
            ExternalControlMove {
                control,
                position,
                is_a_press_with_no_release,
                source,
            },
            Some(project),
        );
        Ok(ReportExternalControlMoveToolResult { project_id })
    }

    pub(crate) async fn set_remote_events(
        &self,
        SetRemoteEventsRequest {
            project_directory,
            taking,
            port,
            from_other_machines,
            replace_token,
        }: SetRemoteEventsRequest,
    ) -> Result<SetRemoteEventsToolResult, ControlOperationRefusal> {
        let found = self
            .a_project_repository_call_off_the_async_runtime(
                SetRemoteEvents::METHOD_NAME,
                project_directory.clone(),
                |project_repository| Ok(project_repository.project_file().project),
            )
            .await;
        let project = match found {
            Ok(project) => project,
            Err(refusal) if taking => return Err(refusal),
            // One that is gone or does not read is turned off all the same.
            Err(refusal) => self
                .the_project_whose_remote_events_end_with(&project_directory)
                .await
                .ok_or(refusal)?,
        };
        let external_controls = Arc::clone(&self.external_controls);
        // On a task of its own, so a caller that hangs up midway leaves no port half changed.
        tokio::spawn(async move {
            if !taking {
                return external_controls.turn_remote_events_off(project).await;
            }
            let asked = RemoteEventsAsked {
                port,
                from_other_machines,
                replace_token,
            };
            external_controls
                .turn_remote_events_on(project, project_directory, asked)
                .await
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "the change of who sends events",
        ))?
        .map_err(|not_taken| ControlOperationRefusal::failed(not_taken.to_string()))
    }

    /// The project that takes remote events at `project_directory`, by its project file, or by
    /// where it was once that file is gone. Asked before the project is removed or deleted.
    pub(crate) async fn the_project_whose_remote_events_end_with(
        &self,
        project_directory: &Path,
    ) -> Option<Uuid> {
        let read_from = project_directory.to_path_buf();
        let (resolved, project) = tokio::task::spawn_blocking(move || {
            let project = TatolabProjectFile::read_from_project_directory(&read_from)
                .ok()
                .map(|project_file| project_file.project);
            (
                resolve_every_link_in(&read_from).unwrap_or(read_from),
                project,
            )
        })
        .await
        .ok()?;
        match project {
            Some(project) => Some(project),
            None => {
                self.external_controls
                    .the_project_of_remote_events_at(&resolved)
                    .await
            }
        }
    }

    /// Take no event of `project` once the sender answered is told that it is removed or deleted,
    /// on a task of its own, so a caller that hangs up midway leaves none taken.
    pub(crate) fn end_the_remote_events_once_gone(
        &self,
        project: Option<Uuid>,
    ) -> (oneshot::Sender<()>, JoinHandle<()>) {
        let (is_gone, told) = oneshot::channel();
        let external_controls = Arc::clone(&self.external_controls);
        let ending = tokio::spawn(async move {
            if told.await.is_ok()
                && let Some(project) = project
                && let Err(not_kept) = external_controls.turn_remote_events_off(project).await
            {
                tracing::warn!(
                    "a project that is gone takes events again once the runtime restarts: {not_kept}"
                );
            }
        });
        (is_gone, ending)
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
