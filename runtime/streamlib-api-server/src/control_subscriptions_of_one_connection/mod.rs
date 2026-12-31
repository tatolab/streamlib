// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What one open control connection subscribed to: projects' change feeds, loaded comps' live
//! graphs, input values and live performance, heard of from `PUBSUB` on each comp's topic, the project actions and the
//! performance recordings.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use streamlib::sdk::error::Result as StreamlibResult;
use streamlib::sdk::pubsub::{
    Event, EventListener, LoadedProjectIdentity, PUBSUB, RuntimeEvent, topics,
};
use streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime;
use streamlib_control_contract::{
    GraphChangeKindOnTheWire, GraphChangedNotificationParams, InputValueChangedNotificationParams,
    NodeStateOnTheWire,
};
use streamlib_project_repository::ProjectFilesWatchedWhileHeld;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The subscriptions of one connection that stays open to be sent notifications.
pub(crate) struct ControlSubscriptionsOfOneConnection {
    subscribed_projects_with_their_folders_watched:
        Mutex<BTreeMap<Uuid, ProjectFilesWatchedWhileHeld>>,
    subscribed_project_logs_by_directory_with_symlinks_resolved:
        Mutex<BTreeMap<PathBuf, ProjectLogSubscribed>>,
    followed_projects: Mutex<BTreeMap<String, ProjectFollowed>>,
    heard_of_the_followed_projects: mpsc::Sender<HeardOfAFollowedProject>,
    its_client_may_read_a_graph_before_it_follows_it: bool,
    subscribed_to_project_actions: AtomicBool,
    subscribed_to_recordings: AtomicBool,
}

impl std::fmt::Debug for ControlSubscriptionsOfOneConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ControlSubscriptionsOfOneConnection")
            .field(
                "subscribed_projects_with_their_folders_watched",
                &*self.subscribed_projects_with_their_folders_watched.lock(),
            )
            .field(
                "subscribed_project_logs_by_directory_with_symlinks_resolved",
                &*self
                    .subscribed_project_logs_by_directory_with_symlinks_resolved
                    .lock(),
            )
            .field(
                "followed_projects",
                &self.followed_projects.lock().keys().collect::<Vec<_>>(),
            )
            .field(
                "subscribed_to_project_actions",
                &self.subscribed_to_project_actions.load(Ordering::Relaxed),
            )
            .field(
                "subscribed_to_recordings",
                &self.subscribed_to_recordings.load(Ordering::Relaxed),
            )
            .finish()
    }
}

/// A project log a subscription names: its directory as the connection spelled it and with
/// symlinks resolved, and the cursor at its end as the subscription arrived.
pub(crate) struct ProjectLogAsSubscribedWithItsEnd {
    pub(crate) project_directory_as_subscribed: PathBuf,
    pub(crate) project_directory_with_symlinks_resolved: PathBuf,
    pub(crate) cursor_at_the_logs_end: String,
}

/// One project log the connection subscribed to.
#[derive(Debug)]
struct ProjectLogSubscribed {
    directories_as_subscribed: BTreeSet<std::ffi::OsString>,
    cursor_the_next_push_follows: String,
}

/// Where a subscribed project log's next push starts, and each directory it is sent as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectLogNextPush {
    /// Each directory the connection subscribed to the project's log as.
    pub(crate) directories_as_subscribed: Vec<PathBuf>,
    /// The cursor the next push's records follow.
    pub(crate) cursor_the_next_push_follows: String,
}

/// What a connection follows of a loaded project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WhatAConnectionFollowsOfAProject {
    /// Its live graph's changes, sent as `graph_changed`.
    Graph,
    /// Its input values' changes, sent as `input_value_changed`.
    InputValues,
    /// What it does in each second, sent as `live_performance_measured`.
    LivePerformance,
}

/// What a connection heard on the topic of a project it follows.
#[derive(Debug)]
pub(crate) enum HeardOfAFollowedProject {
    /// A change of the comp's live graph.
    GraphChanged(GraphChangedNotificationParams),
    /// A change of the value one of its inputs reads.
    InputValueChanged(InputValueChangedNotificationParams),
    /// What the project, by project id, did in another second was measured.
    LivePerformanceMeasured(String),
    /// The connection asked to be sent what the project, by project id, does from the first second
    /// kept.
    LivePerformanceAskedFor(String),
    /// The connection asked to be sent the pictures `node` of the project `project_id` finishes, in
    /// place of those of any other node of it.
    PicturesAskedFor { project_id: String, node: Uuid },
}

/// One comp the connection follows: whether it follows its graph, its input values and its live
/// performance, and the project as it is loaded now, `None` while it is not loaded.
#[derive(Default)]
struct ProjectFollowed {
    follows_its_graph: bool,
    follows_its_input_values: bool,
    follows_its_live_performance: bool,
    load: Option<ProjectFollowedOnOneLoad>,
}

impl ProjectFollowed {
    fn follows(&self, what: WhatAConnectionFollowsOfAProject) -> bool {
        match what {
            WhatAConnectionFollowsOfAProject::Graph => self.follows_its_graph,
            WhatAConnectionFollowsOfAProject::InputValues => self.follows_its_input_values,
            WhatAConnectionFollowsOfAProject::LivePerformance => self.follows_its_live_performance,
        }
    }

    /// Follow `what` of the project from now on.
    fn follow(&mut self, what: WhatAConnectionFollowsOfAProject) {
        match what {
            WhatAConnectionFollowsOfAProject::Graph => self.follows_its_graph = true,
            WhatAConnectionFollowsOfAProject::InputValues => self.follows_its_input_values = true,
            WhatAConnectionFollowsOfAProject::LivePerformance => {
                self.follows_its_live_performance = true;
            }
        }
    }

    /// Whether a change of kind `change` of the comp's live graph is sent: every kind to a
    /// connection following its graph, and `missed` to one following its input values alone too,
    /// so it reads again the values it may have missed.
    fn is_sent_the_graph_change(&self, change: GraphChangeKindOnTheWire) -> bool {
        self.follows_its_graph
            || (self.follows_its_input_values && change == GraphChangeKindOnTheWire::Missed)
    }
}

/// One followed project as it is loaded now, and the listener that keeps its topic subscribed.
struct ProjectFollowedOnOneLoad {
    loaded_project: LoadedProjectIdentity,
    _listener_kept_subscribed: Arc<Mutex<dyn EventListener>>,
}

impl ControlSubscriptionsOfOneConnection {
    /// No subscription yet; what is heard of a followed project goes to
    /// `heard_of_the_followed_projects`.
    pub(crate) fn new(
        heard_of_the_followed_projects: mpsc::Sender<HeardOfAFollowedProject>,
        its_client_may_read_a_graph_before_it_follows_it: bool,
    ) -> Self {
        Self {
            subscribed_projects_with_their_folders_watched: Mutex::new(BTreeMap::new()),
            subscribed_project_logs_by_directory_with_symlinks_resolved: Mutex::new(BTreeMap::new()),
            followed_projects: Mutex::new(BTreeMap::new()),
            heard_of_the_followed_projects,
            its_client_may_read_a_graph_before_it_follows_it,
            subscribed_to_project_actions: AtomicBool::new(false),
            subscribed_to_recordings: AtomicBool::new(false),
        }
    }

    /// Whether the connection subscribed to `project`'s change feed.
    pub(crate) fn holds_the_project(&self, project: Uuid) -> bool {
        self.subscribed_projects_with_their_folders_watched
            .lock()
            .contains_key(&project)
    }

    /// Every project whose change feed the connection subscribed to.
    pub(crate) fn every_subscribed_project(&self) -> Vec<Uuid> {
        self.subscribed_projects_with_their_folders_watched
            .lock()
            .keys()
            .copied()
            .collect()
    }

    /// Subscribe to `projects`' change feeds, holding the watch `watch_the_files_of` gives on
    /// each one's folder for as long as the connection stays open, and answering every project
    /// subscribed to.
    pub(crate) fn subscribe_to_the_projects(
        &self,
        projects: Vec<Uuid>,
        watch_the_files_of: impl Fn(Uuid) -> ProjectFilesWatchedWhileHeld,
    ) -> Vec<Uuid> {
        let mut subscribed_projects = self.subscribed_projects_with_their_folders_watched.lock();
        for project in projects {
            subscribed_projects
                .entry(project)
                .or_insert_with(|| watch_the_files_of(project));
        }
        subscribed_projects.keys().copied().collect()
    }

    /// Where the next push of the log of the project in `project_directory_with_symlinks_resolved`
    /// starts; none when the connection did not subscribe to it.
    pub(crate) fn the_next_push_of_the_project_log(
        &self,
        project_directory_with_symlinks_resolved: &Path,
    ) -> Option<ProjectLogNextPush> {
        self.subscribed_project_logs_by_directory_with_symlinks_resolved
            .lock()
            .get(project_directory_with_symlinks_resolved)
            .map(|subscribed| ProjectLogNextPush {
                directories_as_subscribed: subscribed
                    .directories_as_subscribed
                    .iter()
                    .cloned()
                    .map(PathBuf::from)
                    .collect(),
                cursor_the_next_push_follows: subscribed.cursor_the_next_push_follows.clone(),
            })
    }

    /// Every project whose log the connection subscribed to, by its directory with symlinks
    /// resolved.
    pub(crate) fn every_subscribed_project_log_with_symlinks_resolved(&self) -> Vec<PathBuf> {
        self.subscribed_project_logs_by_directory_with_symlinks_resolved
            .lock()
            .keys()
            .cloned()
            .collect()
    }

    /// Start the next push of the log of the project in `project_directory_with_symlinks_resolved`
    /// at `cursor_after_the_push`, if a push from `cursor_the_push_followed` was the last one.
    pub(crate) fn move_the_project_log_cursor_past_a_push(
        &self,
        project_directory_with_symlinks_resolved: &Path,
        cursor_the_push_followed: &str,
        cursor_after_the_push: String,
    ) {
        if let Some(subscribed) = self
            .subscribed_project_logs_by_directory_with_symlinks_resolved
            .lock()
            .get_mut(project_directory_with_symlinks_resolved)
            .filter(|subscribed| {
                subscribed.cursor_the_next_push_follows == cursor_the_push_followed
            })
        {
            subscribed.cursor_the_next_push_follows = cursor_after_the_push;
        }
    }

    /// Subscribe to the log of each project, keyed by its directory as subscribed, spelled exactly
    /// as the connection spelled it, and with symlinks resolved, its first push starting at the
    /// cursor at its log's end, answering every directory a project log is subscribed to as. A
    /// project already subscribed keeps the cursor its next push follows.
    pub(crate) fn subscribe_to_the_project_logs(
        &self,
        project_logs_as_subscribed_with_symlinks_resolved_and_their_end: Vec<
            ProjectLogAsSubscribedWithItsEnd,
        >,
    ) -> Vec<PathBuf> {
        let mut subscribed_project_logs = self
            .subscribed_project_logs_by_directory_with_symlinks_resolved
            .lock();
        for ProjectLogAsSubscribedWithItsEnd {
            project_directory_as_subscribed,
            project_directory_with_symlinks_resolved,
            cursor_at_the_logs_end,
        } in project_logs_as_subscribed_with_symlinks_resolved_and_their_end
        {
            subscribed_project_logs
                .entry(project_directory_with_symlinks_resolved)
                .or_insert_with(|| ProjectLogSubscribed {
                    directories_as_subscribed: BTreeSet::new(),
                    cursor_the_next_push_follows: cursor_at_the_logs_end,
                })
                .directories_as_subscribed
                .insert(project_directory_as_subscribed.into_os_string());
        }
        subscribed_project_logs
            .values()
            .flat_map(|subscribed| subscribed.directories_as_subscribed.iter().cloned())
            .map(PathBuf::from)
            .collect()
    }

    /// Follow `what` of each project, as it is loaded now, answering every project whose `what`
    /// the connection follows.
    pub(crate) fn follow_the_projects(
        &self,
        projects_as_loaded_now: Vec<LoadedProjectIdentity>,
        what: WhatAConnectionFollowsOfAProject,
    ) -> StreamlibResult<Vec<String>> {
        let mut followed_projects = self.followed_projects.lock();
        for loaded_project in projects_as_loaded_now {
            let followed = followed_projects
                .entry(loaded_project.project_id.clone())
                .or_default();
            let already_followed_on_this_load = followed
                .load
                .as_ref()
                .is_some_and(|load| load.loaded_project == loaded_project);
            if !already_followed_on_this_load {
                followed.load = Some(self.follow_one_load(loaded_project)?);
            }
            followed.follow(what);
        }
        Ok(followed_projects
            .iter()
            .filter(|(_, followed)| followed.follows(what))
            .map(|(project_id, _)| project_id.clone())
            .collect())
    }

    /// Have a client that may have read the graph of each of `projects` before it followed it read
    /// each again, for a change between the two; any other is told of nothing.
    pub(crate) async fn have_a_graph_read_before_it_was_followed_read_again(
        &self,
        projects: &[String],
    ) {
        if !self.its_client_may_read_a_graph_before_it_follows_it {
            return;
        }
        for project in projects {
            let read_again =
                HeardOfAFollowedProject::GraphChanged(GraphChangedNotificationParams {
                    project_id: project.clone(),
                    change: GraphChangeKindOnTheWire::DropsRaisesOrLinkStatesChanged,
                    node: None,
                    node_state: None,
                });
            if self
                .heard_of_the_followed_projects
                .send(read_again)
                .await
                .is_err()
            {
                tracing::debug!("a control connection ended as it subscribed");
                return;
            }
        }
    }

    /// Have the connection sent every second measured so far of each of `projects`.
    pub(crate) async fn send_the_live_performance_measured_so_far_of(&self, projects: &[String]) {
        for project in projects {
            if self
                .heard_of_the_followed_projects
                .send(HeardOfAFollowedProject::LivePerformanceAskedFor(
                    project.clone(),
                ))
                .await
                .is_err()
            {
                tracing::debug!("a control connection ended as it subscribed");
                return;
            }
        }
    }

    /// Have the connection sent the pictures `node` of the project `project_id` finishes, in place of
    /// those of any other node of it.
    pub(crate) async fn send_the_pictures_finished_by(&self, project_id: String, node: Uuid) {
        if self
            .heard_of_the_followed_projects
            .send(HeardOfAFollowedProject::PicturesAskedFor { project_id, node })
            .await
            .is_err()
        {
            tracing::debug!("a control connection ended as it subscribed");
        }
    }

    /// Whether the connection is sent `change`, a change of the live graph of a comp it
    /// follows.
    pub(crate) fn is_sent_the_graph_change(&self, change: &GraphChangedNotificationParams) -> bool {
        self.followed_projects
            .lock()
            .get(&change.project_id)
            .is_some_and(|followed| followed.is_sent_the_graph_change(change.change))
    }

    /// Whether the connection follows `what` of the project `project_id`.
    pub(crate) fn follows(&self, project_id: &str, what: WhatAConnectionFollowsOfAProject) -> bool {
        self.followed_projects
            .lock()
            .get(project_id)
            .is_some_and(|followed| followed.follows(what))
    }

    /// Move each followed project's subscription to the load it has now, answering each project
    /// whose graph the connection follows and whose load changed: loaded again, unloaded, or
    /// loaded once more after it was unloaded.
    pub(crate) fn follow_each_comp_graph_to_its_current_load(
        &self,
        operations_on_the_loaded_projects: &dyn OperationsOnTheProjectsLoadedInThisRuntime,
    ) -> Vec<String> {
        let mut followed_projects = self.followed_projects.lock();
        let mut projects_whose_load_changed = Vec::new();
        for (project_id, followed) in followed_projects.iter_mut() {
            let loaded_now = operations_on_the_loaded_projects
                .loaded_project_identity_of_the_project_a_call_names(project_id)
                .ok();
            if followed.load.as_ref().map(|load| &load.loaded_project) == loaded_now.as_ref() {
                continue;
            }
            followed.load = match loaded_now.map(|loaded_now| self.follow_one_load(loaded_now)) {
                Some(Ok(followed_on_the_new_load)) => Some(followed_on_the_new_load),
                Some(Err(not_subscribed)) => {
                    tracing::warn!(
                        %not_subscribed,
                        project_id,
                        "a control connection could not follow a project to its new load"
                    );
                    None
                }
                None => None,
            };
            if followed.is_sent_the_graph_change(GraphChangeKindOnTheWire::Missed) {
                projects_whose_load_changed.push(project_id.clone());
            }
        }
        projects_whose_load_changed
    }

    /// Subscribe the connection to every project action's changes.
    pub(crate) fn subscribe_to_project_actions(&self) {
        self.subscribed_to_project_actions
            .store(true, Ordering::Relaxed);
    }

    /// Whether the connection subscribed to the project actions' changes.
    pub(crate) fn is_subscribed_to_project_actions(&self) -> bool {
        self.subscribed_to_project_actions.load(Ordering::Relaxed)
    }

    /// Subscribe to the performance recordings' changes.
    pub(crate) fn subscribe_to_recordings(&self) {
        self.subscribed_to_recordings.store(true, Ordering::Relaxed);
    }

    /// Whether the connection subscribed to the performance recordings' changes.
    pub(crate) fn is_subscribed_to_recordings(&self) -> bool {
        self.subscribed_to_recordings.load(Ordering::Relaxed)
    }

    fn follow_one_load(
        &self,
        loaded_project: LoadedProjectIdentity,
    ) -> StreamlibResult<ProjectFollowedOnOneLoad> {
        let listener: Arc<Mutex<dyn EventListener>> =
            Arc::new(Mutex::new(ProjectChangesForwardedToOneConnection {
                project_id: loaded_project.project_id.clone(),
                heard_of_the_followed_projects: self.heard_of_the_followed_projects.clone(),
            }));
        PUBSUB.subscribe(
            &topics::loaded_project(&loaded_project),
            Arc::clone(&listener),
        )?;
        Ok(ProjectFollowedOnOneLoad {
            loaded_project,
            _listener_kept_subscribed: listener,
        })
    }
}

/// Forwards each change of one loaded comp's graph and input values heard on its topic to one
/// connection, waiting while the connection's queue is full, so a connection that falls behind
/// loses events at `PUBSUB` and is told `missed`.
struct ProjectChangesForwardedToOneConnection {
    project_id: String,
    heard_of_the_followed_projects: mpsc::Sender<HeardOfAFollowedProject>,
}

impl ProjectChangesForwardedToOneConnection {
    fn forward(
        &self,
        change: GraphChangeKindOnTheWire,
        node_state: Option<(String, NodeStateOnTheWire)>,
    ) {
        let (node, node_state) = node_state.unzip();
        self.send(HeardOfAFollowedProject::GraphChanged(
            GraphChangedNotificationParams {
                project_id: self.project_id.clone(),
                change,
                node,
                node_state,
            },
        ));
    }

    fn send(&self, heard: HeardOfAFollowedProject) {
        if self
            .heard_of_the_followed_projects
            .blocking_send(heard)
            .is_err()
        {
            tracing::debug!(
                project_id = self.project_id,
                "a project change was heard after its control connection ended"
            );
        }
    }
}

impl EventListener for ProjectChangesForwardedToOneConnection {
    fn on_event(&mut self, event: &Event) -> StreamlibResult<()> {
        let Event::OfALoadedProject { event, .. } = event else {
            return Ok(());
        };
        match event {
            RuntimeEvent::GraphDidChange => {
                self.forward(GraphChangeKindOnTheWire::Edited, None);
            }
            RuntimeEvent::InputValueDidChange {
                node,
                input,
                member,
                value_read,
            } => {
                let (value, value_comes_from) = value_read
                    .as_ref()
                    .map(|read| (read.value.as_ref(), read.value_comes_from))
                    .unwrap_or_default();
                self.send(HeardOfAFollowedProject::InputValueChanged(
                    InputValueChangedNotificationParams {
                        project_id: self.project_id.clone(),
                        node: node.to_string(),
                        input: input.clone(),
                        member: member.clone(),
                        value: value.filter(|value| !value.is_null()).cloned(),
                        value_comes_from,
                    },
                ));
            }
            RuntimeEvent::NodeReportsOrLinkStatesDidChange => {
                self.forward(
                    GraphChangeKindOnTheWire::DropsRaisesOrLinkStatesChanged,
                    None,
                );
            }
            RuntimeEvent::LivePerformanceDidGetMeasured => {
                self.send(HeardOfAFollowedProject::LivePerformanceMeasured(
                    self.project_id.clone(),
                ));
            }
            RuntimeEvent::NodeStateDidChange {
                node_run_id,
                new_state,
                ..
            } => self.forward(
                GraphChangeKindOnTheWire::NodeStateChanged,
                Some((
                    node_run_id.to_string(),
                    NodeStateOnTheWire::from(*new_state),
                )),
            ),
            RuntimeEvent::RuntimeStarted
            | RuntimeEvent::RuntimeStartFailed { .. }
            | RuntimeEvent::RuntimeStopped
            | RuntimeEvent::RuntimeStopFailed { .. } => {
                self.forward(GraphChangeKindOnTheWire::StartedOrEnded, None);
            }
            _ => {}
        }
        Ok(())
    }

    fn on_events_lost(&mut self, _lost_event_count: u64) -> StreamlibResult<()> {
        self.forward(GraphChangeKindOnTheWire::Missed, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
