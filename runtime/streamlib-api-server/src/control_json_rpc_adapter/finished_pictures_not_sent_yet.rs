// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a control connection is sent of the pictures the nodes it follows finish.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use streamlib::sdk::runtime::{
    FinishedPicturesLastSent, OperationsOnTheProjectsLoadedInThisRuntime,
};
use streamlib_control_contract::PicturesFinished;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use super::send_a_notification;

const SENT_EVERY: Duration = Duration::from_millis(250);

/// The node of a project whose pictures a connection is sent, and how far it was sent them.
struct NodeFollowed {
    node: Uuid,
    last_sent: Option<FinishedPicturesLastSent>,
}

/// The node of each project whose pictures a connection is sent, by project id.
pub(super) struct FinishedPicturesFollowed {
    by_project: BTreeMap<String, NodeFollowed>,
    due: tokio::time::Interval,
}

impl FinishedPicturesFollowed {
    pub(super) fn none_yet() -> Self {
        let mut due = tokio::time::interval(SENT_EVERY);
        due.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            by_project: BTreeMap::new(),
            due,
        }
    }

    /// Follow `node` of the project `project_id` from its first picture kept, in place of any other
    /// node of it, its first batch due now.
    pub(super) fn follow(&mut self, project_id: String, node: Uuid) {
        self.by_project.insert(
            project_id,
            NodeFollowed {
                node,
                last_sent: None,
            },
        );
        self.due.reset_immediately();
    }

    /// Wait until the next batch is due; forever while nothing is followed.
    pub(super) async fn next_batch_due(&mut self) {
        if self.by_project.is_empty() {
            std::future::pending::<()>().await;
        }
        self.due.tick().await;
    }

    /// Send the connection the pictures finished since the batch before of each node followed.
    /// A project not loaded, as between two loads of it, has none.
    pub(super) async fn send_what_is_new(
        &mut self,
        operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
        outgoing_message_sender: &mpsc::Sender<Value>,
    ) -> Result<(), ()> {
        for (project_id, followed) in &mut self.by_project {
            let operations_on_the_loaded_projects = Arc::clone(operations_on_the_loaded_projects);
            let asked_for = project_id.clone();
            let node = followed.node;
            let last_sent = followed.last_sent;
            let finished = tokio::task::spawn_blocking(move || {
                operations_on_the_loaded_projects
                    .pictures_finished_since(&asked_for, node, last_sent)
            })
            .await;
            match finished {
                Ok(Ok(Some((finished, now_last_sent)))) => {
                    followed.last_sent = Some(now_last_sent);
                    send_a_notification::<PicturesFinished>(outgoing_message_sender, finished)
                        .await?;
                }
                Ok(Ok(None)) => {}
                Ok(Err(not_loaded)) => {
                    tracing::trace!(%not_loaded, project_id, "a followed node's pictures");
                }
                Err(not_read) => {
                    tracing::warn!(%not_read, project_id, "a followed node's pictures");
                }
            }
        }
        Ok(())
    }
}
