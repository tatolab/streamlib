// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The tasks a loaded project keeps, each ended once it is let go.

use std::sync::{Arc, Weak};

use super::LoadedProjectInThisRuntime;
use crate::core::context::RuntimeContext;
use crate::core::logging::polled_in_a_project_log_route_entry;

/// A task ended once it is let go.
pub(super) struct EndedWhenLetGo(pub(super) tokio::task::JoinHandle<()>);

impl EndedWhenLetGo {
    /// `task` started on `runtime_context`'s async runtime, logging to its project's log.
    pub(super) fn started_on(
        runtime_context: &RuntimeContext,
        task: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        let log_route = Arc::clone(runtime_context.this_projects_log_route());
        Self(
            runtime_context
                .tokio_handle()
                .spawn(polled_in_a_project_log_route_entry(log_route, task)),
        )
    }
}

impl Drop for EndedWhenLetGo {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What `asks` answers of `project`, off the async threads, where a commit under way may hold its
/// graph; `None` once the project is let go.
pub(super) async fn asked_off_the_async_threads<Answer: Send + 'static>(
    project: &Weak<LoadedProjectInThisRuntime>,
    asks: impl FnOnce(&LoadedProjectInThisRuntime) -> Answer + Send + 'static,
) -> Result<Option<Answer>, tokio::task::JoinError> {
    let project = Weak::clone(project);
    tokio::task::spawn_blocking(move || project.upgrade().map(|project| asks(&project))).await
}
