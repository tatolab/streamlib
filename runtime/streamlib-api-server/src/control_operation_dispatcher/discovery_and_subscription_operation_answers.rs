// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use serde_json::Value;
use streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime;
use streamlib_control_contract::{
    CONTROL_CONTRACT_REVISION, CONTROL_CONTRACT_VERSION, CONTROL_OPERATIONS, ControlOperation,
    DiscoverResult, GraphRequest, ListAudioCaptureDevices, ListVideoCaptureDevices,
    ReadNodeContentsRequest, ReadPastHourRequest, ReadProjectTickRequest,
    SubscribeFinishedPicturesResult, SubscribeGraphChangesResult, SubscribeInputValueChangesResult,
    SubscribeLivePerformanceResult, SubscribeProjectActionChangesResult,
    SubscribeProjectChangesResult, SubscribeProjectLogRecordsResult,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CONTROL_JSON_RPC_WEBSOCKET_REQUEST_TARGET, ListAudioCaptureDevicesToolResult,
    ListOpenProjectsToolResult, ListOpenProjectsToolResultProject,
    ListVideoCaptureDevicesToolResult, ReadNodeContentsToolResult, ReadPastHourToolResult,
    ReadProjectTickToolResult,
};
use streamlib_runtime_client_contract::project_log_records::project_log_cursor_at_its_end;
use uuid::Uuid;

use crate::control_subscriptions_of_one_connection::{
    ControlSubscriptionsOfOneConnection, ProjectLogAsSubscribedWithItsEnd,
    WhatAConnectionFollowsOfAProject,
};

use super::{
    ContractAClientNames, ControlOperationDispatcher, ControlOperationRefusal,
    ControlRequestOrigin, capture_device_on_the_wire, listed_project_state_on_the_wire,
    project_action_step_on_the_wire, project_location_on_the_wire,
    refuse_a_relative_project_directory,
};

impl ControlOperationDispatcher {
    pub(super) fn discover(
        &self,
        client: ContractAClientNames,
    ) -> Result<DiscoverResult, ControlOperationRefusal> {
        self.refuse_a_client_of_another_contract(client)
            .map_err(ControlOperationRefusal::ContractVersionMismatch)?;
        let this_runtime = self
            .operations_on_the_loaded_projects
            .describe_this_runtime();
        Ok(DiscoverResult {
            contract_version: CONTROL_CONTRACT_VERSION,
            contract_revision: CONTROL_CONTRACT_REVISION,
            runtime_version: this_runtime.version,
            build_id: this_runtime.build_id,
            operations: CONTROL_OPERATIONS
                .iter()
                .map(|declaration| declaration.method_name.to_owned())
                .collect(),
        })
    }

    /// The machine's audio capture devices, read off the async runtime: the backend may wait on
    /// its audio server's answer.
    pub(super) async fn list_audio_capture_devices(
        &self,
    ) -> Result<ListAudioCaptureDevicesToolResult, ControlOperationRefusal> {
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || {
            operations_on_the_loaded_projects.list_audio_capture_devices()
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "listing the audio capture devices",
        ))?
        .map_err(|refusal| {
            ControlOperationRefusal::of_an_engine_error(
                ListAudioCaptureDevices::METHOD_NAME,
                &refusal,
            )
        })
    }

    /// The machine's cameras, read off the async runtime: the backend opens each device node to
    /// ask what it captures.
    pub(super) async fn list_video_capture_devices(
        &self,
    ) -> Result<ListVideoCaptureDevicesToolResult, ControlOperationRefusal> {
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || {
            operations_on_the_loaded_projects.list_video_capture_devices()
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "listing the video capture devices",
        ))?
        .map_err(|refusal| {
            ControlOperationRefusal::of_an_engine_error(
                ListVideoCaptureDevices::METHOD_NAME,
                &refusal,
            )
        })
    }

    pub(super) async fn list_open_projects(
        &self,
    ) -> Result<ListOpenProjectsToolResult, ControlOperationRefusal> {
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        let listings = tokio::task::spawn_blocking(move || {
            operations_on_the_loaded_projects.list_open_projects()
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "the project action",
        ))?;
        Ok(ListOpenProjectsToolResult {
            projects: listings
                .into_iter()
                .map(|listing| ListOpenProjectsToolResultProject {
                    project_id: listing.project_id,
                    display_name: listing.display_name,
                    location: listing.project_location.map(project_location_on_the_wire),
                    state: listed_project_state_on_the_wire(listing.state),
                    node_count: listing.node_count,
                    failed_because: listing.failed_because,
                    condition: Some(listing.condition),
                    capture_devices_whose_access_was_never_asked_for: listing
                        .capture_devices_whose_access_was_never_asked_for
                        .into_iter()
                        .map(capture_device_on_the_wire)
                        .collect(),
                    step: listing
                        .project_action_under_way
                        .as_ref()
                        .and_then(|working_on_it| working_on_it.step)
                        .map(project_action_step_on_the_wire),
                    action: listing
                        .project_action_under_way
                        .map(|working_on_it| working_on_it.action_id),
                    time_held: listing.project_time_held,
                })
                .collect(),
        })
    }

    pub(super) async fn graph(
        &self,
        GraphRequest {
            comp: loaded_project,
            without_contents,
        }: GraphRequest,
    ) -> Result<Value, ControlOperationRefusal> {
        match loaded_project {
            Some(loaded_project) => {
                let operations_on_the_loaded_projects =
                    Arc::clone(&self.operations_on_the_loaded_projects);
                let async_runtime = tokio::runtime::Handle::current();
                tokio::task::spawn_blocking(move || {
                    // A comp of an open project, named by its asset, answers its own level of
                    // the project's graph.
                    let listings = operations_on_the_loaded_projects.list_open_projects();
                    let projects_held = crate::comp_graph_transaction_executor::ProjectsTheRuntimeHolds::listed_in(&listings);
                    let named = streamlib_project_repository::GraphEditComp::parse(loaded_project.clone());
                    let (loaded_project, comp_and_its_level) =
                        match projects_held.the_comp_or_project_named(&named) {
                            Ok(found) => {
                                let comp = found.comp();
                                (found.project_id, comp.map(|comp| (comp, found.placements)))
                            }
                            Err(refusal) if refusal.names_more_than_one_comp() => {
                                return Err(refusal.of_the_call("graph"));
                            }
                            Err(_) => (loaded_project, None),
                        };
                    let loaded_projects = operations_on_the_loaded_projects
                        .the_projects_to_read_or_edit(std::slice::from_ref(&loaded_project))
                        .map_err(|refusal| {
                            ControlOperationRefusal::of_an_engine_error("graph", &refusal)
                        })?;
                    let mut comp_graph = loaded_projects
                        .runtime_operations_of(&loaded_project)
                        .and_then(|project_runtime_operations| {
                            async_runtime.block_on(if without_contents {
                                project_runtime_operations.to_json_async()
                            } else {
                                project_runtime_operations.to_json_with_what_each_node_holds_async()
                            })
                        })
                        .map_err(|refusal| {
                            ControlOperationRefusal::of_an_engine_error("graph export", &refusal)
                        })?;
                    crate::handlers::give_the_comp_graph_its_listed_condition(
                        &mut comp_graph,
                        &listings,
                    );
                    if let Some((comp, level)) = comp_and_its_level {
                        comp_graph =
                            crate::link_checked_before_it_is_made::the_own_level_of_a_comp_rendered_through(
                                &comp_graph,
                                comp,
                                &level,
                            );
                    }
                    Ok(comp_graph)
                })
                .await
                .map_err(ControlOperationRefusal::the_task_did_not_finish(
                    "the graph read",
                ))?
            }
            None => crate::handlers::machine_wide_graph_json(
                &self.operations_on_the_loaded_projects,
                without_contents,
            )
            .await
            .map_err(|refusal| {
                ControlOperationRefusal::of_an_engine_error("graph export", &refusal)
            }),
        }
    }
}

/// The subscriptions of the connection a subscription by `method_name` arrived on, refused for a
/// connection that does not stay open.
pub(crate) fn the_subscriptions_of_the_connection_a_subscription_arrived_on<'origin>(
    method_name: &str,
    request_origin: &'origin ControlRequestOrigin,
) -> Result<&'origin Arc<ControlSubscriptionsOfOneConnection>, ControlOperationRefusal> {
    request_origin.subscriptions.as_ref().ok_or_else(|| {
        ControlOperationRefusal::failed(format!(
            "{method_name} failed: it is served only on a connection that stays open to be sent \
             notifications, `{CONTROL_JSON_RPC_WEBSOCKET_REQUEST_TARGET}`"
        ))
    })
}

pub(super) fn subscribe_to_project_log_records(
    project_directories: Vec<std::path::PathBuf>,
    request_origin: &ControlRequestOrigin,
) -> Result<SubscribeProjectLogRecordsResult, ControlOperationRefusal> {
    let subscriptions = the_subscriptions_of_the_connection_a_subscription_arrived_on(
        "subscribe_project_log_records",
        request_origin,
    )?;
    if project_directories.is_empty() {
        return Err(ControlOperationRefusal::failed(
            "subscribe_project_log_records failed: `project_directories` names no project"
                .to_owned(),
        ));
    }
    for project_directory in &project_directories {
        refuse_a_relative_project_directory(project_directory).map_err(|why| {
            ControlOperationRefusal::failed(format!("subscribe_project_log_records failed: {why}"))
        })?;
    }
    let project_logs_as_subscribed_with_symlinks_resolved_and_their_end = project_directories
        .into_iter()
        .map(|project_directory| {
            let project_directory_with_symlinks_resolved = resolve_every_link_in(
                &project_directory,
            )
            .map_err(|not_resolved| {
                ControlOperationRefusal::failed(format!(
                    "subscribe_project_log_records failed: `{}` is not a folder on this machine: \
                     {not_resolved}",
                    project_directory.display()
                ))
            })?;
            let cursor_at_the_logs_end = project_log_cursor_at_its_end(
                &project_directory_with_symlinks_resolved,
            )
            .map_err(|not_read| {
                ControlOperationRefusal::failed(format!(
                    "subscribe_project_log_records failed: {not_read}"
                ))
            })?;
            Ok(ProjectLogAsSubscribedWithItsEnd {
                project_directory_as_subscribed: project_directory,
                project_directory_with_symlinks_resolved,
                cursor_at_the_logs_end,
            })
        })
        .collect::<Result<Vec<_>, ControlOperationRefusal>>()?;
    Ok(SubscribeProjectLogRecordsResult {
        project_directories: subscriptions.subscribe_to_the_project_logs(
            project_logs_as_subscribed_with_symlinks_resolved_and_their_end,
        ),
    })
}

impl ControlOperationDispatcher {
    pub(super) fn subscribe_to_project_changes(
        &self,
        projects: Vec<Uuid>,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeProjectChangesResult, ControlOperationRefusal> {
        let subscriptions = the_subscriptions_of_the_connection_a_subscription_arrived_on(
            "subscribe_project_changes",
            request_origin,
        )?;
        if projects.is_empty() {
            return Err(ControlOperationRefusal::failed(
                "subscribe_project_changes failed: `projects` names no project".to_owned(),
            ));
        }
        Ok(SubscribeProjectChangesResult {
            projects: subscriptions.subscribe_to_the_projects(projects, |project| {
                self.project_repositories.watch_the_files_of(project)
            }),
        })
    }

    pub(super) async fn subscribe_to_comp_graph_changes(
        &self,
        loaded_projects: Vec<String>,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeGraphChangesResult, ControlOperationRefusal> {
        self.follow_the_projects(
            "subscribe_graph_changes",
            loaded_projects,
            WhatAConnectionFollowsOfAProject::Graph,
            request_origin,
        )
        .await
        .map(|loaded_projects| SubscribeGraphChangesResult {
            projects: loaded_projects,
        })
    }

    pub(super) async fn subscribe_to_input_value_changes(
        &self,
        loaded_projects: Vec<String>,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeInputValueChangesResult, ControlOperationRefusal> {
        self.follow_the_projects(
            "subscribe_input_value_changes",
            loaded_projects,
            WhatAConnectionFollowsOfAProject::InputValues,
            request_origin,
        )
        .await
        .map(|loaded_projects| SubscribeInputValueChangesResult {
            projects: loaded_projects,
        })
    }

    pub(super) async fn subscribe_to_live_performance(
        &self,
        loaded_projects: Vec<String>,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeLivePerformanceResult, ControlOperationRefusal> {
        let method_name = "subscribe_live_performance";
        let projects = self
            .follow_the_projects(
                method_name,
                loaded_projects.clone(),
                WhatAConnectionFollowsOfAProject::LivePerformance,
                request_origin,
            )
            .await?;
        the_subscriptions_of_the_connection_a_subscription_arrived_on(method_name, request_origin)?
            .send_the_live_performance_measured_so_far_of(&loaded_projects)
            .await;
        Ok(SubscribeLivePerformanceResult { projects })
    }

    pub(super) async fn subscribe_to_finished_pictures(
        &self,
        project_id: String,
        node: Uuid,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeFinishedPicturesResult, ControlOperationRefusal> {
        let method_name = "subscribe_finished_pictures";
        let subscriptions = the_subscriptions_of_the_connection_a_subscription_arrived_on(
            method_name,
            request_origin,
        )?;
        let asked_for = project_id.clone();
        self.of_the_loaded_projects(method_name, move |loaded_projects| {
            loaded_projects.loaded_project_identity_of_the_project_a_call_names(&asked_for)
        })
        .await?;
        subscriptions
            .send_the_pictures_finished_by(project_id.clone(), node)
            .await;
        Ok(SubscribeFinishedPicturesResult { project_id, node })
    }

    pub(super) async fn read_project_tick(
        &self,
        ReadProjectTickRequest {
            project_id,
            tick,
            beat_epoch,
        }: ReadProjectTickRequest,
    ) -> Result<ReadProjectTickToolResult, ControlOperationRefusal> {
        self.of_the_loaded_projects("read_project_tick", move |loaded_projects| {
            loaded_projects.what_ran_in_the_tick(&project_id, tick, beat_epoch)
        })
        .await
    }

    pub(super) async fn read_node_contents(
        &self,
        ReadNodeContentsRequest { project_id, node }: ReadNodeContentsRequest,
    ) -> Result<ReadNodeContentsToolResult, ControlOperationRefusal> {
        self.of_the_loaded_projects("read_node_contents", move |loaded_projects| {
            loaded_projects.contents_of_a_node(&project_id, node)
        })
        .await
    }

    pub(super) async fn read_past_hour(
        &self,
        ReadPastHourRequest {
            project_id,
            nodes,
            wires,
        }: ReadPastHourRequest,
    ) -> Result<ReadPastHourToolResult, ControlOperationRefusal> {
        self.of_the_loaded_projects("read_past_hour", move |loaded_projects| {
            loaded_projects.past_hour_of_a_project(&project_id, &nodes, &wires)
        })
        .await
    }

    /// What `asks` answers of the loaded projects, off the async threads, for the operation
    /// `method_name`.
    async fn of_the_loaded_projects<Answer: Send + 'static>(
        &self,
        method_name: &'static str,
        asks: impl FnOnce(
            &dyn OperationsOnTheProjectsLoadedInThisRuntime,
        ) -> streamlib::sdk::error::Result<Answer>
        + Send
        + 'static,
    ) -> Result<Answer, ControlOperationRefusal> {
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || asks(operations_on_the_loaded_projects.as_ref()))
            .await
            .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
                "{method_name} failed: the reading"
            )))?
            .map_err(|refusal| ControlOperationRefusal::of_an_engine_error(method_name, &refusal))
    }

    /// Follow `what` of each of `projects`, by project id, on the connection `request_origin`
    /// arrived on, for the subscription `method_name`, answering every project it follows that of.
    async fn follow_the_projects(
        &self,
        method_name: &'static str,
        loaded_projects: Vec<String>,
        what: WhatAConnectionFollowsOfAProject,
        request_origin: &ControlRequestOrigin,
    ) -> Result<Vec<String>, ControlOperationRefusal> {
        let subscriptions = Arc::clone(
            the_subscriptions_of_the_connection_a_subscription_arrived_on(
                method_name,
                request_origin,
            )?,
        );
        if loaded_projects.is_empty() {
            return Err(ControlOperationRefusal::failed(format!(
                "{method_name} failed: `projects` names no project"
            )));
        }
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || {
            let projects_as_loaded_now = loaded_projects
                .iter()
                .map(|loaded_project| {
                    operations_on_the_loaded_projects
                        .loaded_project_identity_of_the_project_a_call_names(loaded_project)
                })
                .collect::<streamlib::sdk::error::Result<Vec<_>>>()
                .map_err(|refusal| {
                    ControlOperationRefusal::of_an_engine_error(method_name, &refusal)
                })?;
            subscriptions
                .follow_the_projects(projects_as_loaded_now, what)
                .map_err(|not_subscribed| {
                    ControlOperationRefusal::failed(format!(
                        "{method_name} failed: {not_subscribed}"
                    ))
                })
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
            "{method_name} failed: the subscription"
        )))?
    }

    pub(super) async fn subscribe_to_project_action_changes(
        &self,
        request_origin: &ControlRequestOrigin,
    ) -> Result<SubscribeProjectActionChangesResult, ControlOperationRefusal> {
        let subscriptions = the_subscriptions_of_the_connection_a_subscription_arrived_on(
            "subscribe_project_action_changes",
            request_origin,
        )?;
        subscriptions.subscribe_to_project_actions();
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || SubscribeProjectActionChangesResult {
            actions_under_way: operations_on_the_loaded_projects
                .project_actions_under_way()
                .into_iter()
                .map(|action| action.action_id)
                .collect(),
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(
            "subscribe_project_action_changes failed: the subscription",
        ))
    }
}
