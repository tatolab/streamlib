// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The seconds of a followed project's live performance a connection was not sent yet.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use streamlib::sdk::runtime::{
    LivePerformanceLastSent, OperationsOnTheProjectsLoadedInThisRuntime,
};
use streamlib_control_contract::LivePerformanceMeasured;
use tokio::sync::mpsc;

use super::send_a_notification;

/// Send every second measured of the loaded project `project_id` that `last_sent` says the
/// connection was not sent, and note it sent; nothing for a project no longer loaded.
pub(super) async fn send_the_live_performance_not_sent_yet(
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
