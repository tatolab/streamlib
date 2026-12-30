// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The control operations over JSON-RPC 2.0 on the local API socket: one request per `POST
//! /control`, or one message per text frame both ways on a WebSocket opened at `/control/ws`,
//! which also carries the notifications a subscription asks for. The adapter parses, calls the
//! dispatcher and renders; it holds no operation logic.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use streamlib::sdk::runtime::{
    ChangeOfTheSavedRecordings, LivePerformanceLastSent, OperationsOnTheProjectsLoadedInThisRuntime,
};
use streamlib_control_contract::{
    ControlNotification, ControlOperation as _, GraphChangeKindOnTheWire, GraphChanged,
    GraphChangedNotificationParams, InputValueChanged, InputValueChangedNotificationParams,
    JSON_RPC_INVALID_REQUEST_ERROR_CODE, JSON_RPC_PARSE_ERROR_CODE, LivePerformanceMeasured,
    PROJECT_LOG_RECORDS_PER_NOTIFICATION, ProjectActionChangeKindOnTheWire, ProjectActionChanged,
    ProjectActionChangedNotificationParams, ProjectChangeKindOnTheWire, ProjectChanged,
    ProjectChangedNotificationParams, ProjectLogRecordsWritten,
    ProjectLogRecordsWrittenNotificationParams, RecordingChangeKindOnTheWire, RecordingsChanged,
    RecordingsChangedNotificationParams, ReportPresentation,
};
use streamlib_project_repository::{
    ProjectChangeFeedAnnouncement, ProjectChangeOnTheFeed, ProjectRepositoriesOpenInThisRuntime,
};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeTypeOfOneProjectSource;
use streamlib_runtime_client_contract::project_log_records::{
    ProjectLogRecordsPage, project_log_records_after,
};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::comp_graph_drops_raises_and_link_states::{
    COMP_GRAPH_DROPS_RAISES_AND_LINK_STATES_SAMPLED_EVERY,
    CompGraphDropsRaisesAndLinkStatesLastSampled, the_drops_raises_and_link_states_of_a_comp_graph,
};
use crate::control_operation_dispatcher::{ControlOperationDispatcher, ControlRequestOrigin};
use crate::control_subscriptions_of_one_connection::{
    ControlSubscriptionsOfOneConnection, HeardOfAFollowedProject, ProjectLogNextPush,
    WhatAConnectionFollowsOfAProject,
};
use crate::mcp_project_change_feed::project_transaction_on_the_wire;
use crate::notifications_sent_at_most_once_each_interval::{
    A_VALUE_CHANGE_TOLD_AS_EDITED_AT_MOST_EVERY, NotificationsSentAtMostOnceEachInterval,
    ONE_INPUT_VALUE_CHANGE_SENT_AT_MOST_EVERY,
};
use crate::one_control_call_answered::{
    ControlCallError, the_client_name_a_request_sent, the_contract_a_request_names,
    the_origin_of_a_request_answered_once, the_outcome_of_one_control_call,
};

const JSON_RPC_VERSION: &str = "2.0";

/// How many answers and notifications one WebSocket may have waiting to be written.
const CONTROL_WEBSOCKET_OUTGOING_MESSAGE_CAPACITY: usize = 256;

/// How many project graph and input value changes heard for one WebSocket may wait to become
/// notifications; past it, its `PUBSUB` listeners wait, and their queues lose events.
const CONTROL_WEBSOCKET_PROJECT_CHANGES_HEARD_CAPACITY: usize = 64;

/// `POST /control`'s route: each request body is one JSON-RPC message, answered in the response.
pub(crate) fn control_json_rpc_route<S>(dispatcher: ControlOperationDispatcher) -> MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    post(move |request_headers: HeaderMap, request_body: Bytes| {
        answer_one_control_json_rpc_post(dispatcher.clone(), request_headers, request_body)
    })
}

/// `/control/ws`'s route: each WebSocket is served until it closes or `local_api_stopping_token`
/// is canceled.
pub(crate) fn control_json_rpc_websocket_route<S>(
    dispatcher: ControlOperationDispatcher,
    project_repositories: Arc<ProjectRepositoriesOpenInThisRuntime>,
    local_api_stopping_token: CancellationToken,
) -> MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    get(
        move |websocket_upgrade: WebSocketUpgrade, request_headers: HeaderMap| {
            answer_the_control_json_rpc_websocket_upgrade(
                dispatcher.clone(),
                Arc::clone(&project_repositories),
                local_api_stopping_token.clone(),
                websocket_upgrade,
                request_headers,
            )
        },
    )
}

async fn answer_one_control_json_rpc_post(
    dispatcher: ControlOperationDispatcher,
    request_headers: HeaderMap,
    request_body: Bytes,
) -> Response {
    let answer = match the_origin_of_a_request_answered_once(&dispatcher, &request_headers) {
        Err(why) => Some(a_json_rpc_error(Value::Null, why)),
        Ok(request_origin) => match serde_json::from_slice::<Value>(&request_body) {
            Ok(message) => {
                the_answer_to_one_json_rpc_message(&dispatcher, &request_origin, message).await
            }
            Err(not_json) => Some(a_json_rpc_error(
                Value::Null,
                ControlCallError::of_a_body_that_is_not_json(&not_json),
            )),
        },
    };
    match answer {
        Some(answer) => (StatusCode::OK, axum::Json(answer)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn answer_the_control_json_rpc_websocket_upgrade(
    dispatcher: ControlOperationDispatcher,
    project_repositories: Arc<ProjectRepositoriesOpenInThisRuntime>,
    local_api_stopping_token: CancellationToken,
    websocket_upgrade: WebSocketUpgrade,
    request_headers: HeaderMap,
) -> Response {
    let client_contract = match the_contract_a_request_names(&request_headers) {
        Ok(client_contract) => client_contract,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    if let Err(mismatch) = dispatcher.refuse_a_client_of_another_contract(client_contract) {
        return (StatusCode::CONFLICT, axum::Json(mismatch)).into_response();
    }
    let (project_changes_to_the_connection, project_changes_heard) =
        mpsc::channel(CONTROL_WEBSOCKET_PROJECT_CHANGES_HEARD_CAPACITY);
    let request_origin = ControlRequestOrigin {
        client_name: the_client_name_a_request_sent(&request_headers),
        subscriptions: Some(Arc::new(ControlSubscriptionsOfOneConnection::new(
            project_changes_to_the_connection,
        ))),
        viewers_held_open: Some(Arc::default()),
    };
    websocket_upgrade.on_upgrade(move |websocket| {
        serve_control_json_rpc_over_a_websocket(
            dispatcher,
            project_repositories,
            request_origin,
            project_changes_heard,
            websocket,
            local_api_stopping_token,
        )
    })
}

/// Serve one WebSocket: answer each request as it completes, send each change of a subscribed
/// project, project graph and project action, and end once the client closes and every answer is
/// written, or the local API stops.
async fn serve_control_json_rpc_over_a_websocket(
    dispatcher: ControlOperationDispatcher,
    project_repositories: Arc<ProjectRepositoriesOpenInThisRuntime>,
    request_origin: ControlRequestOrigin,
    project_changes_heard: mpsc::Receiver<HeardOfAFollowedProject>,
    websocket: WebSocket,
    local_api_stopping_token: CancellationToken,
) {
    let Some(subscriptions) = request_origin.subscriptions.clone() else {
        tracing::error!("a control WebSocket was served with no subscriptions of its own");
        return;
    };
    let (mut messages_to_the_client, messages_from_the_client) = websocket.split();
    let (outgoing_message_sender, mut outgoing_messages) =
        mpsc::channel::<Value>(CONTROL_WEBSOCKET_OUTGOING_MESSAGE_CAPACITY);
    let connection_ended = CancellationToken::new();
    tokio::spawn(send_project_changes_until_the_connection_ends(
        project_repositories.subscribe_to_the_change_feed(),
        Arc::clone(&subscriptions),
        outgoing_message_sender.clone(),
        connection_ended.clone(),
    ));
    tokio::spawn(send_project_log_writes_until_the_connection_ends(
        streamlib::sdk::logging::listen_for_each_project_log_written(),
        Arc::clone(&subscriptions),
        outgoing_message_sender.clone(),
        connection_ended.clone(),
    ));
    // Listened to before a request can subscribe, so no change after its answer goes unheard. A
    // runtime that saves no recording announces no change of one.
    let recording_changes = dispatcher
        .operations_on_the_loaded_projects
        .saved_performance_recordings()
        .ok()
        .map(|saved| saved.listen_for_each_change());
    tokio::spawn(
        send_comp_graph_and_action_changes_until_the_connection_ends(
            Arc::clone(&dispatcher.operations_on_the_loaded_projects),
            subscriptions,
            project_changes_heard,
            recording_changes,
            outgoing_message_sender.clone(),
            connection_ended.clone(),
        ),
    );
    let reading_requests = tokio::spawn(read_and_answer_requests_until_the_client_closes(
        dispatcher,
        request_origin,
        messages_from_the_client,
        outgoing_message_sender,
        local_api_stopping_token.clone(),
        connection_ended.clone(),
    ));
    loop {
        let outgoing_message = tokio::select! {
            () = local_api_stopping_token.cancelled() => break,
            outgoing_message = outgoing_messages.recv() => outgoing_message,
        };
        let Some(outgoing_message) = outgoing_message else {
            break;
        };
        if let Err(not_written) = messages_to_the_client
            .send(Message::Text(outgoing_message.to_string().into()))
            .await
        {
            tracing::debug!(%not_written, "a control WebSocket closed before an answer was written");
            break;
        }
    }
    connection_ended.cancel();
    reading_requests.abort();
    if let Err(not_closed) = messages_to_the_client.close().await {
        tracing::debug!(%not_closed, "a control WebSocket did not close cleanly");
    }
}

/// The calls of one connection that are taken in the order they were read, though each is answered
/// on a task of its own.
#[derive(Default)]
struct CallsTakenInTheOrderRead {
    /// Resolves once the call read last is taken, as its sender is dropped then.
    the_last_is_taken: Option<oneshot::Receiver<()>>,
}

/// One call's turn among those of its connection taken in order; the next has its turn once this
/// is dropped.
struct TurnInTheOrderRead {
    the_one_before_is_taken: Option<oneshot::Receiver<()>>,
    _taken_once_dropped: oneshot::Sender<()>,
}

impl CallsTakenInTheOrderRead {
    /// The turn of the call read now, after that of every call read before it.
    fn the_turn_of_the_next(&mut self) -> TurnInTheOrderRead {
        let (taken_once_dropped, this_one_is_taken) = oneshot::channel();
        TurnInTheOrderRead {
            the_one_before_is_taken: self.the_last_is_taken.replace(this_one_is_taken),
            _taken_once_dropped: taken_once_dropped,
        }
    }
}

impl TurnInTheOrderRead {
    /// Wait until the call read before is taken.
    async fn comes(&mut self) {
        if let Some(the_one_before_is_taken) = self.the_one_before_is_taken.take() {
            // Nothing is ever sent: the sender dropped is what says it was taken.
            let _ = the_one_before_is_taken.await;
        }
    }
}

/// Whether `message` is a call taken in the order read: a presentation reported out of its turn
/// is dropped as older than the one after it, and its tick counted as skipped.
fn is_taken_in_the_order_read(message: &Value) -> bool {
    message.get("method").and_then(Value::as_str) == Some(ReportPresentation::METHOD_NAME)
}

/// Read requests, one per text frame, until the client closes, answering each on its own task,
/// a presentation's report once the one before it is taken,
/// then cancel `requests_answered` once every answer is queued, which ends the change
/// notifications and, once the queue drains, the writer.
async fn read_and_answer_requests_until_the_client_closes(
    dispatcher: ControlOperationDispatcher,
    request_origin: ControlRequestOrigin,
    mut messages_from_the_client: SplitStream<WebSocket>,
    outgoing_message_sender: mpsc::Sender<Value>,
    local_api_stopping_token: CancellationToken,
    requests_answered: CancellationToken,
) {
    let request_origin = Arc::new(request_origin);
    let mut answers_in_flight = tokio::task::JoinSet::new();
    let mut calls_in_order = CallsTakenInTheOrderRead::default();
    loop {
        let received = tokio::select! {
            () = local_api_stopping_token.cancelled() => break,
            received = messages_from_the_client.next() => received,
        };
        let parsed: Result<Value, String> = match received {
            None | Some(Ok(Message::Close(_))) => break,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Text(request_text))) => serde_json::from_str(request_text.as_str())
                .map_err(|not_json| format!("the message is not JSON: {not_json}")),
            Some(Ok(Message::Binary(_))) => Err(
                "a control message is one JSON-RPC message in a text frame, never a binary one"
                    .to_owned(),
            ),
            Some(Err(not_read)) => {
                tracing::debug!(%not_read, "a control WebSocket could not be read");
                break;
            }
        };
        let dispatcher = dispatcher.clone();
        let request_origin = Arc::clone(&request_origin);
        let outgoing_message_sender = outgoing_message_sender.clone();
        let mut turn = parsed
            .as_ref()
            .is_ok_and(is_taken_in_the_order_read)
            .then(|| calls_in_order.the_turn_of_the_next());
        answers_in_flight.spawn(async move {
            if let Some(turn) = &mut turn {
                turn.comes().await;
            }
            let answer = match parsed {
                Ok(message) => {
                    the_answer_to_one_json_rpc_message(&dispatcher, &request_origin, message).await
                }
                Err(why_not_a_message) => Some(a_json_rpc_error(
                    Value::Null,
                    ControlCallError::new(JSON_RPC_PARSE_ERROR_CODE, why_not_a_message, None),
                )),
            };
            drop(turn);
            if let Some(answer) = answer {
                drop(outgoing_message_sender.send(answer).await);
            }
        });
    }
    while answers_in_flight.join_next().await.is_some() {}
    requests_answered.cancel();
}

/// Send each change on a subscribed project's feed as a `project_changed` notification until the
/// connection ends.
async fn send_project_changes_until_the_connection_ends(
    mut change_feed: tokio::sync::broadcast::Receiver<ProjectChangeFeedAnnouncement>,
    subscriptions: Arc<ControlSubscriptionsOfOneConnection>,
    outgoing_message_sender: mpsc::Sender<Value>,
    connection_ended: CancellationToken,
) {
    loop {
        let received = tokio::select! {
            () = connection_ended.cancelled() => return,
            received = change_feed.recv() => received,
        };
        let notifications: Vec<ProjectChangedNotificationParams> = match received {
            Ok(announcement) if subscriptions.holds_the_project(announcement.project) => {
                vec![the_notification_of_an_announcement(announcement)]
            }
            Ok(_) => Vec::new(),
            Err(RecvError::Lagged(missed_announcement_count)) => {
                tracing::debug!(
                    missed_announcement_count,
                    "a control comp fell behind the change feed; every subscribed project is sent `missed`"
                );
                subscriptions
                    .every_subscribed_project()
                    .into_iter()
                    .map(|project| ProjectChangedNotificationParams {
                        project,
                        change: ProjectChangeKindOnTheWire::Missed,
                        transaction: None,
                        files: None,
                        node_types: None,
                    })
                    .collect()
            }
            Err(RecvError::Closed) => return,
        };
        for params in notifications {
            if send_a_notification::<ProjectChanged>(&outgoing_message_sender, params)
                .await
                .is_err()
            {
                return;
            }
        }
    }
}

/// Send the new records of each subscribed project's log as `project_log_records_written`
/// notifications, read on from the connection's cursor each time the log is written, until the
/// connection ends. A connection that fell behind the writes reads every subscribed project's log
/// on from its cursor.
async fn send_project_log_writes_until_the_connection_ends(
    mut project_log_writes: tokio::sync::broadcast::Receiver<std::path::PathBuf>,
    subscriptions: Arc<ControlSubscriptionsOfOneConnection>,
    outgoing_message_sender: mpsc::Sender<Value>,
    connection_ended: CancellationToken,
) {
    loop {
        let received = tokio::select! {
            () = connection_ended.cancelled() => return,
            received = project_log_writes.recv() => received,
        };
        let project_logs_written_with_symlinks_resolved = match received {
            Ok(project_directory_with_symlinks_resolved) => {
                vec![project_directory_with_symlinks_resolved]
            }
            Err(RecvError::Lagged(missed_project_log_write_count)) => {
                tracing::debug!(
                    missed_project_log_write_count,
                    "a control WebSocket fell behind the project log writes; every subscribed project's log is read on from its cursor"
                );
                subscriptions.every_subscribed_project_log_with_symlinks_resolved()
            }
            Err(RecvError::Closed) => return,
        };
        for project_directory_with_symlinks_resolved in project_logs_written_with_symlinks_resolved
        {
            if send_the_new_records_of_a_project_log(
                &project_directory_with_symlinks_resolved,
                &subscriptions,
                &outgoing_message_sender,
            )
            .await
            .is_err()
            {
                return;
            }
        }
    }
}

/// Send the records of the log of the project in `project_directory_with_symlinks_resolved` after
/// the connection's cursor, at most [`PROJECT_LOG_RECORDS_PER_NOTIFICATION`] to a notification,
/// once for each directory the connection subscribed to it as; nothing when it did not subscribe
/// to it. An error once the connection has ended.
async fn send_the_new_records_of_a_project_log(
    project_directory_with_symlinks_resolved: &std::path::Path,
    subscriptions: &ControlSubscriptionsOfOneConnection,
    outgoing_message_sender: &mpsc::Sender<Value>,
) -> Result<(), ()> {
    loop {
        let Some(ProjectLogNextPush {
            directories_as_subscribed,
            cursor_the_next_push_follows,
        }) = subscriptions
            .the_next_push_of_the_project_log(project_directory_with_symlinks_resolved)
        else {
            return Ok(());
        };
        let read_project_directory = project_directory_with_symlinks_resolved.to_path_buf();
        let read_after = cursor_the_next_push_follows.clone();
        let page = tokio::task::spawn_blocking(move || {
            project_log_records_after(
                &read_project_directory,
                None,
                None,
                Some(&read_after),
                PROJECT_LOG_RECORDS_PER_NOTIFICATION,
            )
        })
        .await;
        let ProjectLogRecordsPage {
            records,
            next_after,
            records_no_longer_held,
        } = match page {
            Ok(Ok(page)) => page,
            Ok(Err(not_read)) => {
                tracing::warn!(
                    %not_read,
                    project_directory = %project_directory_with_symlinks_resolved.display(),
                    "a control WebSocket could not read a subscribed project's new log records"
                );
                return Ok(());
            }
            Err(not_finished) => {
                tracing::warn!(
                    %not_finished,
                    project_directory = %project_directory_with_symlinks_resolved.display(),
                    "a control WebSocket's read of a subscribed project's new log records did not finish"
                );
                return Ok(());
            }
        };
        let the_page_was_full = records.len() >= PROJECT_LOG_RECORDS_PER_NOTIFICATION;
        subscriptions.move_the_project_log_cursor_past_a_push(
            project_directory_with_symlinks_resolved,
            &cursor_the_next_push_follows,
            next_after.clone(),
        );
        if records.is_empty() {
            return Ok(());
        }
        for project_directory in directories_as_subscribed {
            send_a_notification::<ProjectLogRecordsWritten>(
                outgoing_message_sender,
                ProjectLogRecordsWrittenNotificationParams {
                    project_directory,
                    records: records.clone(),
                    after: cursor_the_next_push_follows.clone(),
                    next_after: next_after.clone(),
                    records_no_longer_held,
                },
            )
            .await?;
        }
        if !the_page_was_full {
            return Ok(());
        }
    }
}

/// Send `Notification` with each of `each_params` to the client, in order; an error once the
/// connection has ended.
async fn send_each_notification<Notification: ControlNotification>(
    outgoing_message_sender: &mpsc::Sender<Value>,
    each_params: impl IntoIterator<Item = Notification::Params>,
) -> Result<(), ()> {
    for params in each_params {
        send_a_notification::<Notification>(outgoing_message_sender, params).await?;
    }
    Ok(())
}

/// Send `Notification` with `params` to the client; an error once the connection has ended.
async fn send_a_notification<Notification: ControlNotification>(
    outgoing_message_sender: &mpsc::Sender<Value>,
    params: Notification::Params,
) -> Result<(), ()> {
    outgoing_message_sender
        .send(json!({
            "jsonrpc": JSON_RPC_VERSION,
            "method": Notification::METHOD_NAME,
            "params": params,
        }))
        .await
        .map_err(drop)
}

/// Send each change heard in a followed comp's graph as a `graph_changed`
/// notification, each followed project whose drops, raises or link states changed since the last
/// sample as one too, each input value change of a project whose input values the connection
/// follows as an `input_value_changed`, at most once each
/// [`ONE_INPUT_VALUE_CHANGE_SENT_AT_MOST_EVERY`] for one input, and one of a comp whose graph
/// alone it follows as `edited`, at most once each [`A_VALUE_CHANGE_TOLD_AS_EDITED_AT_MOST_EVERY`]
/// for the comp, and each project action change as a `project_action_changed` and each change of a
/// performance recording as a `recordings_changed` once the connection subscribed to them, until
/// the connection ends. Each project action change also moves each followed comp to the load it
/// has now, sending `missed` for one whose load changed.
async fn send_comp_graph_and_action_changes_until_the_connection_ends(
    operations_on_the_loaded_projects: Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    subscriptions: Arc<ControlSubscriptionsOfOneConnection>,
    mut project_changes_heard: mpsc::Receiver<HeardOfAFollowedProject>,
    mut recording_changes: Option<tokio::sync::broadcast::Receiver<ChangeOfTheSavedRecordings>>,
    outgoing_message_sender: mpsc::Sender<Value>,
    connection_ended: CancellationToken,
) {
    let mut project_action_changes =
        operations_on_the_loaded_projects.listen_for_each_project_action_change();
    let mut drops_raises_and_link_states_sampling =
        tokio::time::interval(COMP_GRAPH_DROPS_RAISES_AND_LINK_STATES_SAMPLED_EVERY);
    drops_raises_and_link_states_sampling
        .set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut drops_raises_and_link_states_last_sampled =
        CompGraphDropsRaisesAndLinkStatesLastSampled::default();
    let mut input_value_changes = NotificationsSentAtMostOnceEachInterval::<
        OneInputOfAProject,
        InputValueChangedNotificationParams,
    >::new(ONE_INPUT_VALUE_CHANGE_SENT_AT_MOST_EVERY);
    let mut value_changes_told_as_edited = NotificationsSentAtMostOnceEachInterval::<
        String,
        GraphChangedNotificationParams,
    >::new(A_VALUE_CHANGE_TOLD_AS_EDITED_AT_MOST_EVERY);
    let mut live_performance_last_sent = BTreeMap::new();
    loop {
        let next_held_change_due_at = [
            input_value_changes.next_due_at(),
            value_changes_told_as_edited.next_due_at(),
        ]
        .into_iter()
        .flatten()
        .min();
        tokio::select! {
            () = connection_ended.cancelled() => return,
            () = sleep_until_due(next_held_change_due_at) => {
                let now = std::time::Instant::now();
                if send_each_notification::<InputValueChanged>(
                    &outgoing_message_sender,
                    input_value_changes.take_the_due(now),
                )
                .await
                .is_err()
                    || send_each_notification::<GraphChanged>(
                        &outgoing_message_sender,
                        value_changes_told_as_edited.take_the_due(now),
                    )
                    .await
                    .is_err()
                {
                    return;
                }
            }
            _ = drops_raises_and_link_states_sampling.tick() => {
                let sampled_by_project = the_drops_raises_and_link_states_of_each_followed_project(
                    operations_on_the_loaded_projects.as_ref(),
                    &subscriptions,
                )
                .await;
                for project in drops_raises_and_link_states_last_sampled
                    .projects_whose_sample_changed(sampled_by_project)
                {
                    let changed = GraphChangedNotificationParams {
                        project_id: project,
                        change: GraphChangeKindOnTheWire::DropsRaisesOrLinkStatesChanged,
                        node: None,
                        node_state: None,
                    };
                    if send_a_notification::<GraphChanged>(&outgoing_message_sender, changed)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
            project_change = project_changes_heard.recv() => {
                let sent = match project_change {
                    None => return,
                    Some(HeardOfAFollowedProject::GraphChanged(comp_graph_change)) => {
                        if !subscriptions.is_sent_the_graph_change(&comp_graph_change) {
                            continue;
                        }
                        send_a_notification::<GraphChanged>(
                            &outgoing_message_sender,
                            comp_graph_change,
                        )
                        .await
                    }
                    Some(HeardOfAFollowedProject::InputValueChanged(input_value_change)) => {
                        let now = std::time::Instant::now();
                        let project = input_value_change.project_id.clone();
                        if subscriptions.follows(&project, WhatAConnectionFollowsOfAProject::InputValues) {
                            let key = OneInputOfAProject {
                                project,
                                node: input_value_change.node.clone(),
                                input: input_value_change.input.clone(),
                                member: input_value_change.member.clone(),
                            };
                            send_each_notification::<InputValueChanged>(
                                &outgoing_message_sender,
                                input_value_changes.heard(key, input_value_change, now),
                            )
                            .await
                        } else if subscriptions.follows(&project, WhatAConnectionFollowsOfAProject::Graph) {
                            let edited = GraphChangedNotificationParams {
                                project_id: project.clone(),
                                change: GraphChangeKindOnTheWire::Edited,
                                node: None,
                                node_state: None,
                            };
                            send_each_notification::<GraphChanged>(
                                &outgoing_message_sender,
                                value_changes_told_as_edited.heard(project, edited, now),
                            )
                            .await
                        } else {
                            Ok(())
                        }
                    }
                    Some(HeardOfAFollowedProject::LivePerformanceAskedFor(project)) => {
                        live_performance_last_sent.remove(&project);
                        send_the_live_performance_not_sent_yet(
                            &operations_on_the_loaded_projects,
                            project,
                            &mut live_performance_last_sent,
                            &outgoing_message_sender,
                        )
                        .await
                    }
                    Some(HeardOfAFollowedProject::LivePerformanceMeasured(project)) => {
                        if !subscriptions
                            .follows(&project, WhatAConnectionFollowsOfAProject::LivePerformance)
                        {
                            continue;
                        }
                        send_the_live_performance_not_sent_yet(
                            &operations_on_the_loaded_projects,
                            project,
                            &mut live_performance_last_sent,
                            &outgoing_message_sender,
                        )
                        .await
                    }
                };
                if sent.is_err() {
                    return;
                }
            }
            recordings_changed = the_next_change_of_the_recordings(&mut recording_changes) => {
                if subscriptions.is_subscribed_to_recordings()
                    && send_a_notification::<RecordingsChanged>(
                        &outgoing_message_sender,
                        recordings_changed,
                    )
                    .await
                    .is_err()
                {
                    return;
                }
            }
            project_action_change = project_action_changes.recv() => {
                let project_action_notification = match project_action_change {
                    Ok(action) => ProjectActionChangedNotificationParams {
                        change: ProjectActionChangeKindOnTheWire::Changed,
                        action: Some(action),
                    },
                    Err(RecvError::Lagged(missed_project_action_change_count)) => {
                        tracing::debug!(
                            missed_project_action_change_count,
                            "a control WebSocket fell behind the project actions; it is sent `missed`"
                        );
                        ProjectActionChangedNotificationParams {
                            change: ProjectActionChangeKindOnTheWire::Missed,
                            action: None,
                        }
                    }
                    Err(RecvError::Closed) => return,
                };
                if subscriptions.is_subscribed_to_project_actions()
                    && send_a_notification::<ProjectActionChanged>(
                        &outgoing_message_sender,
                        project_action_notification,
                    )
                    .await
                    .is_err()
                {
                    return;
                }
                let operations_on_the_loaded_projects = Arc::clone(&operations_on_the_loaded_projects);
                let subscriptions = Arc::clone(&subscriptions);
                let Ok(projects_whose_load_changed) = tokio::task::spawn_blocking(move || {
                    subscriptions.follow_each_comp_graph_to_its_current_load(
                        operations_on_the_loaded_projects.as_ref(),
                    )
                })
                .await
                else {
                    return;
                };
                for project in projects_whose_load_changed {
                    let missed = GraphChangedNotificationParams {
                        project_id: project,
                        change: GraphChangeKindOnTheWire::Missed,
                        node: None,
                        node_state: None,
                    };
                    if send_a_notification::<GraphChanged>(&outgoing_message_sender, missed)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    }
}

/// Send every second measured of the loaded project `project_id` that `last_sent` says the
/// connection was not sent, and note it sent; nothing for a project no longer loaded.
async fn send_the_live_performance_not_sent_yet(
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    project_id: String,
    last_sent: &mut BTreeMap<String, LivePerformanceLastSent>,
    outgoing_message_sender: &mpsc::Sender<Value>,
) -> Result<(), ()> {
    let operations_on_the_loaded_projects = Arc::clone(operations_on_the_loaded_projects);
    let project_last_sent = last_sent.get(&project_id).copied();
    let asked_for = project_id.clone();
    let measured = tokio::task::spawn_blocking(move || {
        operations_on_the_loaded_projects
            .live_performance_of_the_project_since(&asked_for, project_last_sent)
    })
    .await;
    match measured {
        Ok(Ok(Some((measured, now_last_sent)))) => {
            last_sent.insert(project_id, now_last_sent);
            send_a_notification::<LivePerformanceMeasured>(outgoing_message_sender, measured).await
        }
        Ok(Ok(None)) => Ok(()),
        Ok(Err(not_loaded)) => {
            tracing::debug!(%not_loaded, project_id, "a followed project's live performance");
            Ok(())
        }
        Err(not_read) => {
            tracing::warn!(%not_read, project_id, "a followed project's live performance");
            Ok(())
        }
    }
}

/// Wait for the next change `recording_changes` hears of, or for ever when it hears no more.
async fn the_next_change_of_the_recordings(
    recording_changes: &mut Option<tokio::sync::broadcast::Receiver<ChangeOfTheSavedRecordings>>,
) -> RecordingsChangedNotificationParams {
    let Some(heard) = recording_changes else {
        return std::future::pending().await;
    };
    match heard.recv().await {
        Ok(change) => RecordingsChangedNotificationParams {
            change: RecordingChangeKindOnTheWire::Changed,
            recording_id: match change {
                ChangeOfTheSavedRecordings::Recording(recording_id) => Some(recording_id),
                ChangeOfTheSavedRecordings::Limits => None,
            },
        },
        Err(RecvError::Lagged(_)) => RecordingsChangedNotificationParams {
            change: RecordingChangeKindOnTheWire::Missed,
            recording_id: None,
        },
        Err(RecvError::Closed) => {
            *recording_changes = None;
            std::future::pending().await
        }
    }
}

/// One input of a project, or one member of a bundle input, which changes of its value are sent at
/// most once each interval for: the comp, by comp id, the node, by its graph `id`, the input,
/// by name, and the member, by name, when it is a bundle input's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct OneInputOfAProject {
    project: String,
    node: String,
    input: String,
    member: Option<String>,
}

/// Wait until `due_at`, or for ever when nothing is due.
async fn sleep_until_due(due_at: Option<std::time::Instant>) {
    match due_at {
        Some(due_at) => tokio::time::sleep_until(tokio::time::Instant::from_std(due_at)).await,
        None => std::future::pending().await,
    }
}

/// The drops, raises and link states of each comp graph the connection follows that is loaded
/// now, `None` for one whose graph did not export.
async fn the_drops_raises_and_link_states_of_each_followed_project(
    operations_on_the_loaded_projects: &dyn OperationsOnTheProjectsLoadedInThisRuntime,
    subscriptions: &ControlSubscriptionsOfOneConnection,
) -> BTreeMap<String, Option<Value>> {
    let mut sampled_by_project = BTreeMap::new();
    for project in subscriptions.every_followed_comp_graph_loaded_now() {
        let Ok(runtime_operations) = operations_on_the_loaded_projects
            .runtime_operations_of_the_project_a_call_names(&project)
        else {
            continue;
        };
        let sampled = match runtime_operations.to_json_async().await {
            Ok(comp_graph) => Some(the_drops_raises_and_link_states_of_a_comp_graph(
                &comp_graph,
            )),
            Err(not_exported) => {
                tracing::debug!(
                    %not_exported,
                    project,
                    "a followed project's graph did not export for its drops, raises and link states"
                );
                None
            }
        };
        sampled_by_project.insert(project, sampled);
    }
    sampled_by_project
}

fn the_notification_of_an_announcement(
    announcement: ProjectChangeFeedAnnouncement,
) -> ProjectChangedNotificationParams {
    let project: Uuid = announcement.project;
    match announcement.change {
        ProjectChangeOnTheFeed::Applied(applied) => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::Applied,
            transaction: Some(project_transaction_on_the_wire(
                *applied,
                &Default::default(),
            )),
            files: None,
            node_types: None,
        },
        ProjectChangeOnTheFeed::Refused => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::Refused,
            transaction: None,
            files: None,
            node_types: None,
        },
        ProjectChangeOnTheFeed::MediaFactsRead => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::MediaFactsRead,
            transaction: None,
            files: None,
            node_types: None,
        },
        ProjectChangeOnTheFeed::FilesChanged(files) => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::FilesChanged,
            transaction: None,
            files: Some(files),
            node_types: None,
        },
        ProjectChangeOnTheFeed::VenvMadeCurrent => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::VenvMadeCurrent,
            transaction: None,
            files: None,
            node_types: None,
        },
        ProjectChangeOnTheFeed::NodeTypesAdded(node_types) => the_notification_naming_node_types(
            project,
            ProjectChangeKindOnTheWire::NodeTypesAdded,
            node_types,
        ),
        ProjectChangeOnTheFeed::NodeTypesRemoved(node_types) => the_notification_naming_node_types(
            project,
            ProjectChangeKindOnTheWire::NodeTypesRemoved,
            node_types,
        ),
        ProjectChangeOnTheFeed::NodeTypesUpdated(node_types) => the_notification_naming_node_types(
            project,
            ProjectChangeKindOnTheWire::NodeTypesUpdated,
            node_types,
        ),
        ProjectChangeOnTheFeed::FilesChangedUnnamed => ProjectChangedNotificationParams {
            project,
            change: ProjectChangeKindOnTheWire::Missed,
            transaction: None,
            files: None,
            node_types: None,
        },
    }
}

fn the_notification_naming_node_types(
    project: Uuid,
    change: ProjectChangeKindOnTheWire,
    node_types: Vec<NodeTypeOfOneProjectSource>,
) -> ProjectChangedNotificationParams {
    ProjectChangedNotificationParams {
        project,
        change,
        transaction: None,
        files: None,
        node_types: Some(node_types),
    }
}

/// The answer to one JSON-RPC message, or none for a notification.
async fn the_answer_to_one_json_rpc_message(
    dispatcher: &ControlOperationDispatcher,
    request_origin: &ControlRequestOrigin,
    message: Value,
) -> Option<Value> {
    let an_invalid_request = |why: &str| {
        ControlCallError::new(JSON_RPC_INVALID_REQUEST_ERROR_CODE, why.to_owned(), None)
    };
    let Value::Object(mut message) = message else {
        return Some(a_json_rpc_error(
            Value::Null,
            an_invalid_request("a request is one JSON-RPC 2.0 object; batches are not served"),
        ));
    };
    let request_id = message.remove("id");
    let id_to_answer = request_id.clone().unwrap_or(Value::Null);
    if message.get("jsonrpc").and_then(Value::as_str) != Some(JSON_RPC_VERSION) {
        return Some(a_json_rpc_error(
            id_to_answer,
            an_invalid_request("`jsonrpc` must be \"2.0\""),
        ));
    }
    let Some(Value::String(method_name)) = message.remove("method") else {
        return Some(a_json_rpc_error(
            id_to_answer,
            an_invalid_request("`method` must be a string"),
        ));
    };
    let answer = match the_outcome_of_one_control_call(
        dispatcher,
        request_origin,
        &method_name,
        message.remove("params"),
    )
    .await
    {
        Err(why) => a_json_rpc_error(id_to_answer, why),
        Ok(result) => json!({
            "jsonrpc": JSON_RPC_VERSION,
            "id": id_to_answer,
            "result": result,
        }),
    };
    request_id.map(|_| answer)
}

fn a_json_rpc_error(request_id: Value, error: ControlCallError) -> Value {
    json!({ "jsonrpc": JSON_RPC_VERSION, "id": request_id, "error": error.into_json() })
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod contract_mismatch_tests;
